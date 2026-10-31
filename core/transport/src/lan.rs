//! LAN presence over mDNS (technical.md section 6). A member
//! advertises only an opaque token next to its port; telling which member it
//! belongs to is the caller's job, since that takes the epoch secret. A device
//! waiting to join advertises a separate service with the name it suggests.

use std::net::{IpAddr, SocketAddr};

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};
use stash_schema::hex;

pub const SERVICE_TYPE: &str = "_stash._tcp.local.";
pub const PAIR_SERVICE_TYPE: &str = "_stash-pair._tcp.local.";

/// The TXT key of the presence token, hex.
const TOKEN_KEY: &str = "t";
/// The TXT key of a joining device's suggested name.
const NAME_KEY: &str = "n";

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
        /// The presence token, or the suggested name of a joining device.
        value: String,
    },
    Gone {
        name: String,
    },
}

/// This device's advert and its view of the others. Dropping it withdraws
/// the advert and stops the mDNS daemon.
pub struct LanPresence {
    daemon: ServiceDaemon,
    service_type: &'static str,
    key: &'static str,
    /// Random per run, so the name links nothing across runs.
    instance: String,
    port: u16,
    advertised: Option<String>,
}

impl LanPresence {
    /// Members, for sync.
    pub fn start(port: u16) -> Result<Self, LanError> {
        Self::start_service(SERVICE_TYPE, TOKEN_KEY, port)
    }

    /// Devices waiting to join, for nearby pairing.
    pub fn start_pairing(port: u16) -> Result<Self, LanError> {
        Self::start_service(PAIR_SERVICE_TYPE, NAME_KEY, port)
    }

    fn start_service(service_type: &'static str, key: &'static str, port: u16) -> Result<Self, LanError> {
        let instance = format!("stash-{}", hex::encode(&stash_crypto::random_secret()[..8]));
        Ok(Self {
            daemon: ServiceDaemon::new()?,
            service_type,
            key,
            instance,
            port,
            advertised: None,
        })
    }

    /// Advertises `token`, replacing the previous advert.
    pub fn advertise(&mut self, token: &[u8; 32]) -> Result<(), LanError> {
        self.advertise_value(&hex::encode(token))
    }

    /// Advertises the name a joining device suggests for itself.
    pub fn advertise_name(&mut self, name: &str) -> Result<(), LanError> {
        // A TXT entry holds 255 bytes, key included.
        let mut end = name.len().min(200);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        self.advertise_value(&name[..end])
    }

    fn advertise_value(&mut self, value: &str) -> Result<(), LanError> {
        let properties = [(self.key, value)];
        let info = ServiceInfo::new(
            self.service_type,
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
            events: self.daemon.browse(self.service_type)?,
            own: format!("{}.{}", self.instance, self.service_type),
            key: self.key,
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
    key: &'static str,
}

impl Browser {
    /// The next advert or withdrawal by another device. `None` once the
    /// daemon stopped.
    pub async fn next(&self) -> Option<Presence> {
        loop {
            let presence = match self.events.recv_async().await.ok()? {
                ServiceEvent::ServiceResolved(service) => {
                    let Some(value) = service.get_property_val_str(self.key).map(str::to_string) else {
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
                        value,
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
                if let Some(Presence::Seen { value, addrs, .. }) = browser.next().await
                    && value == hex::encode(&[9u8; 32])
                {
                    return addrs;
                }
            }
        })
        .await
        .expect("the advert should arrive");
        assert!(seen.iter().all(|addr| addr.port() == 4242));
    }

    #[tokio::test]
    #[ignore]
    async fn a_joining_device_is_seen_with_its_name() {
        let mut joiner = LanPresence::start_pairing(4244).unwrap();
        let inviter = LanPresence::start_pairing(4245).unwrap();
        // Members don't see it.
        let member = LanPresence::start(4246).unwrap();
        let members = member.browse().unwrap();
        let browser = inviter.browse().unwrap();
        joiner.advertise_name("Laptop").unwrap();

        let name = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(Presence::Seen { value, .. }) = browser.next().await {
                    return value;
                }
            }
        })
        .await
        .expect("the advert should arrive");
        assert_eq!(name, "Laptop");
        assert!(
            tokio::time::timeout(Duration::from_secs(2), members.next())
                .await
                .is_err()
        );
    }
}
