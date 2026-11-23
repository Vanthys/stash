//! Pairing by code between sessions on one test relay.

use stash_crdt::{open_pair_frame, pair_channel_token};
use stash_schema::version::{self, Received};
use stash_schema::{PairFrame, PairRequest, SealedBytes};

use super::*;
use crate::pair_link::Link;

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

async fn outcome(events: &mut mpsc::UnboundedReceiver<SessionEvent>) -> NearbyEvent {
    next_event(events, |e| match nearby_event(e)? {
        event @ (NearbyEvent::Joined { .. } | NearbyEvent::Admitted(_) | NearbyEvent::Failed(_)) => Some(event),
        _ => None,
    })
    .await
}

async fn has_epoch(session: &Session) -> bool {
    session.engine.lock().await.current_epoch().is_some()
}

/// `b` waiting for its code to be scanned, `a` scanning it, and both showing the code.
async fn showing_codes(
    a: &Arc<Session>,
    b: &Arc<Session>,
) -> (
    mpsc::UnboundedReceiver<SessionEvent>,
    mpsc::UnboundedReceiver<SessionEvent>,
) {
    let (mut a_events, mut b_events) = (a.subscribe(), b.subscribe());
    b.code_listen();
    a.code_pair(&b.pairing_request().await, "Phone".to_string()).unwrap();
    assert_eq!(code(&mut a_events).await, code(&mut b_events).await);
    (a_events, b_events)
}

#[tokio::test]
async fn confirming_on_both_sides_pairs_and_hands_over_the_relay() {
    let (relay_url, _relay_dir) = spawn_test_relay_private("secret").await;
    let (a, _a_dir) = open_session(Start::Genesis, Some(&relay_url), Some("secret")).await;
    let (b, _b_dir) = open_session(Start::Unpaired, Some(&relay_url), Some("secret")).await;
    let (mut a_events, mut b_events) = showing_codes(&a, &b).await;
    assert!(
        !a.members().await.contains(&b.device_id().await),
        "nothing admitted yet"
    );

    b.nearby_confirm();
    a.nearby_confirm();

    let b_id = b.device_id().await;
    assert_eq!(outcome(&mut a_events).await, NearbyEvent::Admitted(b_id));
    assert_eq!(
        outcome(&mut b_events).await,
        NearbyEvent::Joined {
            relay: Some(relay(&relay_url, Some("secret"))),
            by_code: true,
        }
    );
    let added = add_text(&a, "after pairing by code").await;
    b.sync_now().await.unwrap();
    assert_eq!(b.items().await, vec![added]);
}

#[tokio::test]
async fn the_inviter_cancelling_admits_nothing_and_tells_the_joiner() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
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
async fn the_joiner_cancelling_admits_nothing() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let (mut a_events, _b_events) = showing_codes(&a, &b).await;

    a.nearby_confirm();
    b.code_listen_stop();

    assert_eq!(
        outcome(&mut a_events).await,
        NearbyEvent::Failed(PairFailure::Cancelled)
    );
    assert_eq!(a.members().await, [a.device_id().await]);
}

/// Someone who saw B's code answers before B does.
#[tokio::test]
async fn only_the_device_in_the_scanned_code_may_answer() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    let mut a_events = a.subscribe();

    let request_bytes = b.pairing_request().await;
    let Received::Message(request) = version::decode::<PairRequest>(&request_bytes) else {
        unreachable!()
    };
    a.code_pair(&request_bytes, "Phone".to_string()).unwrap();

    let client = c.relay();
    let commit = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frames = client.pull(&pair_channel_token(&request.secret, true)).await.unwrap();
            if let Some(sealed) = frames
                .iter()
                .find_map(|bytes| match version::decode::<SealedBytes>(bytes) {
                    Received::Message(sealed) => open_pair_frame(&request.secret, true, &sealed),
                    _ => None,
                })
            {
                return sealed;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(commit.frame, PairFrame::Commit(_)));
    let joining = Arc::clone(&c);
    c.start_active(move |id, answer| async move {
        let link = Link::relay(client, request.secret, true, commit.attempt, Some(commit.frame));
        let result = joining.join_exchange(id, link, answer).await;
        joining.end_active(id, result);
    })
    .unwrap();

    assert!(matches!(
        outcome(&mut a_events).await,
        NearbyEvent::Failed(PairFailure::Error(_))
    ));
    assert_eq!(a.members().await, [a.device_id().await]);
}

#[tokio::test]
async fn frames_left_from_an_earlier_try_do_not_disturb_the_next() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let request = b.pairing_request().await;

    // B isn't listening yet, so this try's commit and cancel stay on the relay.
    a.code_pair(&request, "Phone".to_string()).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    a.nearby_cancel();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let (mut a_events, mut b_events) = showing_codes(&a, &b).await;
    a.nearby_confirm();
    b.nearby_confirm();
    assert!(matches!(outcome(&mut a_events).await, NearbyEvent::Admitted(_)));
    assert!(matches!(outcome(&mut b_events).await, NearbyEvent::Joined { .. }));
}
