//! The two sides of a pairing exchange (`nearby.rs`): one direct connection
//! for nearby pairing, or two relay mailboxes for pairing by code, whose
//! address and key come from the request's secret.

use std::net::SocketAddr;
use std::time::Duration;

use stash_crdt::{open_pair_frame, pair_channel_token, seal_pair_frame};
use stash_schema::version::{self, Received};
use stash_schema::{PairFrame, RelayPairFrame, SealedBytes};
use stash_transport::{DirectConnection, FrameWriter, MailboxClient};
use tokio::sync::{mpsc, oneshot};

use super::nearby::{CONFIRM_TIMEOUT, PairFailure, STEP_TIMEOUT, Stop, Tasks, error};

/// How often a pairing by code checks the relay for the other side's next frame.
const RELAY_POLL_EVERY: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 500 });

/// One side of the exchange. A task reads the other side's frames, so waiting
/// on the user can watch for the other side giving up at the same time.
pub(crate) struct Link {
    incoming: mpsc::UnboundedReceiver<Result<PairFrame, PairFailure>>,
    writer: Writer,
    _reader: Tasks,
}

enum Writer {
    Lan(FrameWriter),
    Relay {
        client: MailboxClient,
        secret: [u8; 32],
        to_joiner: bool,
        attempt: [u8; 16],
        /// Sent its last frame, so dropping it tells the other side nothing.
        finished: bool,
    },
}

/// A cancel or busy from the other side ends the exchange.
fn incoming_frame(frame: PairFrame) -> Result<PairFrame, PairFailure> {
    match frame {
        PairFrame::Cancel => Err(PairFailure::Cancelled),
        PairFrame::Busy => Err(PairFailure::Busy),
        frame => Ok(frame),
    }
}

/// A connection that closes tells the other side; a relay mailbox doesn't,
/// so a pairing by code that stops early leaves a cancel there.
impl Drop for Link {
    fn drop(&mut self) {
        if let Writer::Relay {
            client,
            secret,
            to_joiner,
            attempt,
            finished: false,
        } = &self.writer
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let relayed = RelayPairFrame {
                attempt: *attempt,
                frame: PairFrame::Cancel,
            };
            if let Ok(sealed) = seal_pair_frame(secret, *to_joiner, &relayed) {
                let (client, token) = (client.clone(), pair_channel_token(secret, *to_joiner));
                runtime.spawn(async move {
                    let push = client.push(&token, version::encode(&sealed));
                    let _ = tokio::time::timeout(STEP_TIMEOUT, push).await;
                });
            }
        }
    }
}

impl Link {
    pub(crate) async fn connect(addrs: &[SocketAddr]) -> Result<Self, Stop> {
        for addr in addrs {
            match tokio::time::timeout(STEP_TIMEOUT, DirectConnection::connect(addr)).await {
                Ok(Ok(conn)) => return Ok(Self::new(conn)),
                Ok(Err(e)) => log::info!("can't reach a nearby device at {addr}: {e}"),
                Err(_) => log::info!("can't reach a nearby device at {addr}: timed out"),
            }
        }
        Err(error("can't reach that device"))
    }

    pub(crate) fn new(conn: DirectConnection) -> Self {
        let (mut reader, writer) = conn.split();
        let (sender, incoming) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            loop {
                let frame = match reader.recv_frame().await {
                    Ok(Some(bytes)) => match version::decode::<PairFrame>(&bytes) {
                        Received::Message(frame) => incoming_frame(frame),
                        Received::Incompatible(e) => Err(PairFailure::Error(e.to_string())),
                        Received::Malformed => Err(PairFailure::Error("not a pairing message".to_string())),
                    },
                    Ok(None) | Err(_) => Err(PairFailure::Cancelled),
                };
                let last = frame.is_err();
                if sender.send(frame).is_err() || last {
                    return;
                }
            }
        });
        Self {
            incoming,
            writer: Writer::Lan(writer),
            _reader: Tasks(vec![task]),
        }
    }

    /// One side of a pairing by code, through the relay: the joiner if
    /// `joiner`. `first` is a frame the caller already read for `attempt`.
    pub(crate) fn relay(
        client: MailboxClient,
        secret: [u8; 32],
        joiner: bool,
        attempt: [u8; 16],
        first: Option<PairFrame>,
    ) -> Self {
        let (sender, incoming) = mpsc::unbounded_channel();
        if let Some(frame) = first {
            let _ = sender.send(incoming_frame(frame));
        }
        let reader_client = client.clone();
        let task = tokio::spawn(async move {
            let token = pair_channel_token(&secret, joiner);
            loop {
                match tokio::time::timeout(STEP_TIMEOUT, reader_client.pull(&token)).await {
                    Ok(Ok(frames)) => {
                        for bytes in frames {
                            let frame = match version::decode::<SealedBytes>(&bytes) {
                                Received::Message(sealed) => match open_pair_frame(&secret, joiner, &sealed) {
                                    Some(relayed) if relayed.attempt == attempt => incoming_frame(relayed.frame),
                                    // From an earlier try.
                                    _ => continue,
                                },
                                Received::Incompatible(e) => Err(PairFailure::Error(e.to_string())),
                                Received::Malformed => continue,
                            };
                            let last = frame.is_err();
                            if sender.send(frame).is_err() || last {
                                return;
                            }
                        }
                    }
                    // The steps time out if this keeps failing.
                    Ok(Err(e)) => log::info!("pairing by code can't reach the relay: {e}"),
                    Err(_) => log::info!("pairing by code can't reach the relay: timed out"),
                }
                tokio::time::sleep(RELAY_POLL_EVERY).await;
            }
        });
        Self {
            incoming,
            writer: Writer::Relay {
                client,
                secret,
                to_joiner: !joiner,
                attempt,
                finished: false,
            },
            _reader: Tasks(vec![task]),
        }
    }

    /// A pairing by code, through the relay.
    pub(crate) fn is_relay(&self) -> bool {
        matches!(self.writer, Writer::Relay { .. })
    }

    /// Gives up after `STEP_TIMEOUT`, so a stalled relay or peer can't hold
    /// an exchange, even a settled one, forever.
    pub(crate) async fn send(&mut self, frame: &PairFrame) -> Result<(), Stop> {
        tokio::time::timeout(STEP_TIMEOUT, self.send_now(frame))
            .await
            .unwrap_or(Err(Stop::Failed(PairFailure::TimedOut)))
    }

    async fn send_now(&mut self, frame: &PairFrame) -> Result<(), Stop> {
        match &mut self.writer {
            Writer::Lan(writer) => writer
                .send_frame(&version::encode(frame))
                .await
                .map_err(|_| Stop::Failed(PairFailure::Cancelled)),
            Writer::Relay {
                client,
                secret,
                to_joiner,
                attempt,
                finished,
            } => {
                let relayed = RelayPairFrame {
                    attempt: *attempt,
                    frame: frame.clone(),
                };
                let sealed = seal_pair_frame(secret, *to_joiner, &relayed).map_err(error)?;
                client
                    .push(&pair_channel_token(secret, *to_joiner), version::encode(&sealed))
                    .await
                    .map_err(error)?;
                // Nothing is left to cancel.
                *finished |= matches!(frame, PairFrame::Cancel | PairFrame::Done | PairFrame::Busy);
                Ok(())
            }
        }
    }

    pub(crate) async fn cancel(&mut self) {
        let _ = self.send(&PairFrame::Cancel).await;
    }

    pub(crate) async fn next(&mut self, timeout: Duration) -> Result<PairFrame, Stop> {
        match tokio::time::timeout(timeout, self.incoming.recv()).await {
            Ok(Some(frame)) => Ok(frame?),
            Ok(None) => Err(Stop::Failed(PairFailure::Cancelled)),
            Err(_) => {
                self.cancel().await;
                Err(Stop::Failed(PairFailure::TimedOut))
            }
        }
    }

    /// The joining side: waits for its user, then says so. The inviter sends
    /// nothing meanwhile but a cancel.
    pub(crate) async fn confirm(&mut self, answer: oneshot::Receiver<bool>) -> Result<(), Stop> {
        tokio::select! {
            answered = tokio::time::timeout(CONFIRM_TIMEOUT, answer) => match answered {
                Ok(Ok(true)) => self.send(&PairFrame::Confirm).await,
                Ok(_) => {
                    self.cancel().await;
                    Err(Stop::Here)
                }
                Err(_) => {
                    self.cancel().await;
                    Err(Stop::Failed(PairFailure::TimedOut))
                }
            },
            frame = self.incoming.recv() => Err(match frame {
                Some(Err(failure)) => failure.into(),
                _ => error("the other device answered out of order"),
            }),
        }
    }

    /// The inviting side: waits for its own user and the joining side's
    /// `Confirm`, in either order. `waiting` runs when its user confirmed first.
    /// Waits a step longer than the joining side, whose clock starts later:
    /// its own timeout should end a pairing its user never confirmed.
    pub(crate) async fn both_confirm(
        &mut self,
        answer: oneshot::Receiver<bool>,
        waiting: impl Fn(),
    ) -> Result<(), Stop> {
        let deadline = tokio::time::Instant::now() + CONFIRM_TIMEOUT + STEP_TIMEOUT;
        let mut answer = Some(answer);
        let mut here = false;
        let mut there = false;
        while !(here && there) {
            tokio::select! {
                answered = async { answer.as_mut().expect("guarded").await }, if answer.is_some() => {
                    answer = None;
                    if answered != Ok(true) {
                        self.cancel().await;
                        return Err(Stop::Here);
                    }
                    here = true;
                    if !there {
                        waiting();
                    }
                }
                frame = self.incoming.recv(), if !there => match frame {
                    Some(Ok(PairFrame::Confirm)) => there = true,
                    Some(Err(failure)) => return Err(failure.into()),
                    _ => return Err(error("the other device answered out of order")),
                },
                _ = tokio::time::sleep_until(deadline) => {
                    self.cancel().await;
                    return Err(Stop::Failed(PairFailure::TimedOut));
                }
            }
        }
        Ok(())
    }
}
