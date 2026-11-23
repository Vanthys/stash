//! Nearby pairing between sessions on localhost. The inviter connects by
//! address, so these don't depend on multicast.

use std::net::SocketAddr;

use stash_engine::Engine;
use stash_schema::version;
use stash_schema::{MembershipOp, PairFrame};
use stash_transport::DirectConnection;

use super::*;

fn nearby_event(event: SessionEvent) -> Option<NearbyEvent> {
    match event {
        SessionEvent::Nearby(event) => Some(event),
        _ => None,
    }
}

async fn code(events: &mut mpsc::UnboundedReceiver<SessionEvent>) -> u32 {
    next_event(events, |e| match nearby_event(e)? {
        NearbyEvent::Code { code, .. } => Some(code),
        _ => None,
    })
    .await
}

/// The next event that ends the pairing.
async fn outcome(events: &mut mpsc::UnboundedReceiver<SessionEvent>) -> NearbyEvent {
    next_event(events, |e| match nearby_event(e)? {
        event @ (NearbyEvent::Joined { .. } | NearbyEvent::Admitted(_) | NearbyEvent::Failed(_)) => Some(event),
        _ => None,
    })
    .await
}

/// `joiner` listening, `inviter` connected to it, and both showing the code.
async fn showing_codes(
    inviter: &Arc<Session>,
    joiner: &Arc<Session>,
) -> (
    mpsc::UnboundedReceiver<SessionEvent>,
    mpsc::UnboundedReceiver<SessionEvent>,
) {
    let (mut inviter_events, mut joiner_events) = (inviter.subscribe(), joiner.subscribe());
    let addr = joiner.nearby_listen_with(None).await.unwrap();
    inviter
        .nearby_pair_at(vec![localhost(addr)], "Laptop".to_string())
        .unwrap();
    assert_eq!(code(&mut inviter_events).await, code(&mut joiner_events).await);
    (inviter_events, joiner_events)
}

fn localhost(addr: SocketAddr) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], addr.port()))
}

async fn has_epoch(session: &Session) -> bool {
    session.engine.lock().await.current_epoch().is_some()
}

#[tokio::test]
async fn confirming_on_both_sides_pairs_and_hands_over_the_relay() {
    let (relay_url, _relay_dir) = spawn_test_relay_private("secret").await;
    let (a, _a_dir) = open_session(Start::Genesis, Some(&relay_url), Some("secret")).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (mut a_events, mut b_events) = showing_codes(&a, &b).await;

    b.nearby_confirm();
    a.nearby_confirm();

    let b_id = b.device_id().await;
    assert_eq!(outcome(&mut a_events).await, NearbyEvent::Admitted(b_id));
    assert_eq!(
        outcome(&mut b_events).await,
        NearbyEvent::Joined {
            relay: Some(relay(&relay_url, Some("secret"))),
            by_code: false,
        }
    );
    assert!(a.members().await.contains(&b_id));
    // The passphrase arrived: B syncs through the private relay.
    let added = add_text(&a, "after pairing").await;
    b.sync_now().await.unwrap();
    assert_eq!(id(&b.items().await[0]), id(&added));
}

#[tokio::test]
async fn the_inviter_may_confirm_first() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (mut a_events, mut b_events) = showing_codes(&a, &b).await;

    a.nearby_confirm();
    next_event(&mut a_events, |e| {
        (nearby_event(e)? == NearbyEvent::WaitingForPeer).then_some(())
    })
    .await;
    b.nearby_confirm();

    assert!(matches!(outcome(&mut a_events).await, NearbyEvent::Admitted(_)));
    assert_eq!(
        outcome(&mut b_events).await,
        NearbyEvent::Joined {
            relay: None,
            by_code: false
        }
    );
    assert!(has_epoch(&b).await);
}

#[tokio::test]
async fn the_joiner_cancelling_admits_nothing() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (mut a_events, _b_events) = showing_codes(&a, &b).await;

    a.nearby_confirm();
    b.nearby_cancel();

    assert_eq!(
        outcome(&mut a_events).await,
        NearbyEvent::Failed(PairFailure::Cancelled)
    );
    assert_eq!(a.members().await, [a.device_id().await]);
    assert!(!has_epoch(&b).await);
}

#[tokio::test]
async fn the_inviter_cancelling_admits_nothing() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (_a_events, mut b_events) = showing_codes(&a, &b).await;

    b.nearby_confirm();
    a.nearby_cancel();

    assert_eq!(
        outcome(&mut b_events).await,
        NearbyEvent::Failed(PairFailure::Cancelled)
    );
    assert_eq!(a.members().await, [a.device_id().await]);
    assert!(!has_epoch(&b).await);
}

#[tokio::test]
async fn a_joiner_that_never_confirms_times_out() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (mut a_events, mut b_events) = showing_codes(&a, &b).await;

    a.nearby_confirm();

    assert_eq!(outcome(&mut b_events).await, NearbyEvent::Failed(PairFailure::TimedOut));
    assert!(matches!(outcome(&mut a_events).await, NearbyEvent::Failed(_)));
    assert_eq!(a.members().await, [a.device_id().await]);
}

#[tokio::test]
async fn a_second_inviter_is_told_the_device_is_busy() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (c, _c_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (mut b_events, mut c_events) = (b.subscribe(), c.subscribe());
    let addr = b.nearby_listen_with(None).await.unwrap();
    a.nearby_pair_at(vec![localhost(addr)], "B".to_string()).unwrap();
    code(&mut b_events).await;

    c.nearby_pair_at(vec![localhost(addr)], "B".to_string()).unwrap();

    assert_eq!(outcome(&mut c_events).await, NearbyEvent::Failed(PairFailure::Busy));
}

/// Plays the inviter by hand, to send what a real one wouldn't.
struct FakeInviter {
    conn: DirectConnection,
}

impl FakeInviter {
    async fn send(&mut self, frame: &PairFrame) {
        self.conn.send_frame(&version::encode(frame)).await.unwrap();
    }

    async fn recv(&mut self) -> PairFrame {
        let bytes = self.conn.recv_frame().await.unwrap().expect("a frame");
        match version::decode(&bytes) {
            version::Received::Message(frame) => frame,
            _ => panic!("not a pair frame"),
        }
    }

    /// Commits to `revealed_nonce`'s join, then reveals with `nonce`. Returns
    /// the joiner's join.
    async fn start(
        joiner_addr: SocketAddr,
        own: &Engine,
        committed: [u8; 32],
        revealed: [u8; 32],
    ) -> (Self, MembershipOp) {
        let mut fake = Self {
            conn: DirectConnection::connect(localhost(joiner_addr)).await.unwrap(),
        };
        let own_join = own.own_join_op();
        let device = stash_crdt::verified_join(&own_join).unwrap().clone();
        fake.send(&PairFrame::Commit(stash_crdt::pair_commitment(&device, &committed)))
            .await;
        let PairFrame::Hello { join, .. } = fake.recv().await else {
            panic!("expected Hello")
        };
        fake.send(&PairFrame::Reveal {
            join: own_join,
            nonce: revealed,
        })
        .await;
        (fake, join)
    }
}

#[tokio::test]
async fn a_reveal_that_does_not_match_the_commitment_is_refused() {
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let mut b_events = b.subscribe();
    let addr = b.nearby_listen_with(None).await.unwrap();
    let inviter = Engine::new_genesis(DeviceIdentity::generate());

    let _fake = FakeInviter::start(addr, &inviter, [1; 32], [2; 32]).await;

    assert!(matches!(
        outcome(&mut b_events).await,
        NearbyEvent::Failed(PairFailure::Error(_))
    ));
}

#[tokio::test]
async fn a_response_from_another_device_than_the_confirmed_one_is_rejected() {
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let mut b_events = b.subscribe();
    let addr = b.nearby_listen_with(None).await.unwrap();
    let inviter = Engine::new_genesis(DeviceIdentity::generate());
    let mut other = Engine::new_genesis(DeviceIdentity::generate());

    let (mut fake, b_join) = FakeInviter::start(addr, &inviter, [1; 32], [1; 32]).await;
    code(&mut b_events).await;
    b.nearby_confirm();
    assert_eq!(fake.recv().await, PairFrame::Confirm);
    // Valid for B, but not from the device whose code B's user confirmed.
    let response = other.accept_pair_request(&b_join).unwrap();
    fake.send(&PairFrame::Accept { response, relay: None }).await;

    assert!(matches!(
        outcome(&mut b_events).await,
        NearbyEvent::Failed(PairFailure::Error(_))
    ));
    assert!(!has_epoch(&b).await);
}
