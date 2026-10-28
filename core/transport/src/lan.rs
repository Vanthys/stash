//! LAN presence over mDNS (technical.md section 6). A device advertises only
//! an opaque token next to its port; telling which member it belongs to is
//! the caller's job, since that takes the epoch secret.

use std::net::{IpAddr, SocketAddr};

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};
use stash_schema::hex;

pub const SERVICE_TYPE: &str = "_stash._tcp.local.";

const TOKEN_KEY: &str = "t";

#[derive(Debug)]
pub struct LanError(mdns_sd::Error);

impl std::fmt::Display for LanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LAN discovery error: {}", self.0)
    }
}

impl std::error::Error for LanError {}

impl From<mdns_sd::Error> for LanError {
    fn from(e: mdns_sd::Error) -> Self {
        LanError(e)
    }
}

/// Something another device on the LAN said about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    Seen {
        /// The advert's mDNS name, to match a later `Gone`.
        name: String,
        addrs: Vec<SocketAddr>,
        token: Vec<u8>,
    },
    Gone {
        name: String,
    },
}

/// This device's advert and its view of the others. Dropping it withdraws
/// the advert and stops the mDNS daemon.
pub struct LanPresence {
    daemon: ServiceDaemon,
    /// Random per run, so the name links nothing across runs.
    instance: String,
    port: u16,
    advertised: Option<String>,
}

impl LanPresence {
    pub fn start(port: u16) -> Result<Self, LanError> {
        let instance = format!("stash-{}", hex::encode(&stash_crypto::random_secret()[..8]));
        Ok(Self {
            daemon: ServiceDaemon::new()?,
            instance,
            port,
            advertised: None,
        })
    }

    /// Advertises `token`, replacing the previous advert.
    pub fn advertise(&mut self, token: &[u8; 32]) -> Result<(), LanError> {
        let properties = [(TOKEN_KEY, hex::encode(token))];
        let info = ServiceInfo::new(
            SERVICE_TYPE,
            &self.instance,
            &format!("{}.local.", self.instance),
            (),
            self.port,
            &properties[..],
        )?
        .enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        self.daemon.register(info)?;
        self.advertised = Some(fullname);
        Ok(())
    }

    /// Stops advertising, e.g. while this device has no epoch.
    pub fn withdraw(&mut self) {
        if let Some(fullname) = self.advertised.take() {
            let _ = self.daemon.unregister(&fullname);
        }
    }

    pub fn browse(&self) -> Result<Browser, LanError> {
        Ok(Browser {
            events: self.daemon.browse(SERVICE_TYPE)?,
            own: format!("{}.{SERVICE_TYPE}", self.instance),
        })
    }
}

impl Drop for LanPresence {
    fn drop(&mut self) {
        self.withdraw();
        let _ = self.daemon.shutdown();
    }
}

pub struct Browser {
    events: Receiver<ServiceEvent>,
    own: String,
}

impl Browser {
    /// The next advert or withdrawal by another device. `None` once the
    /// daemon stopped.
    pub async fn next(&self) -> Option<Presence> {
        loop {
            let presence = match self.events.recv_async().await.ok()? {
                ServiceEvent::ServiceResolved(service) => {
                    let Some(token) = service.get_property_val_str(TOKEN_KEY).and_then(hex::decode) else {
                        continue;
                    };
                    let addrs = service
                        .addresses
                        .iter()
                        .map(|ip| SocketAddr::new(ip.to_ip_addr(), service.port))
                        // Link-local IPv6 needs a scope id this can't carry.
                        .filter(|addr| !matches!(addr.ip(), IpAddr::V6(v6) if v6.is_unicast_link_local()))
                        .collect();
                    Presence::Seen {
                        name: service.fullname.clone(),
                        addrs,
                        token,
                    }
                }
                ServiceEvent::ServiceRemoved(_, name) => Presence::Gone { name },
                _ => continue,
            };
            let name = match &presence {
                Presence::Seen { name, .. } | Presence::Gone { name } => name,
            };
            if *name != self.own {
                return Some(presence);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Real multicast, which CI runners don't reliably allow: `--ignored`.
    #[tokio::test]
    #[ignore]
    async fn an_advert_is_seen_by_another_device() {
        let mut a = LanPresence::start(4242).unwrap();
        let b = LanPresence::start(4243).unwrap();
        let browser = b.browse().unwrap();
        a.advertise(&[9u8; 32]).unwrap();

        let seen = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(Presence::Seen { token, addrs, .. }) = browser.next().await
                    && token == [9u8; 32]
                {
                    return addrs;
                }
            }
        })
        .await
        .expect("the advert should arrive");
        assert!(seen.iter().all(|addr| addr.port() == 4242));
    }
}
