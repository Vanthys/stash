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

fn secret_of(request_bytes: &[u8]) -> [u8; 32] {
    match version::decode::<PairRequest>(request_bytes) {
        Received::Message(request) => request.secret,
        _ => unreachable!(),
    }
}

/// Moves every code `session` showed back past its lifetime, as if shown long ago.
fn age_codes(session: &Session) {
    for (_, created_at) in session.pair_requests.lock().unwrap().iter_mut() {
        *created_at -= PAIR_REQUEST_TTL_MS + 60_000;
    }
}

#[tokio::test]
async fn each_code_has_its_own_secret_and_both_stay_answered_until_they_expire() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;

    let first = b.pairing_request().await;
    let second = b.pairing_request().await;
    assert_ne!(secret_of(&first), secret_of(&second));

    let accepted = a.accept_pairing(&first).await.unwrap();
    b.apply_pair_response(&accepted.response_bytes).await.unwrap();
}

/// The time in a code is the joiner's claim; the joiner itself stops
/// answering, whatever a copy of the code says.
#[tokio::test]
async fn the_joiner_refuses_a_response_to_a_code_it_retired() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let request = b.pairing_request().await;
    age_codes(&b);

    let accepted = a.accept_pairing(&request).await.unwrap();
    assert!(matches!(
        b.apply_pair_response(&accepted.response_bytes).await,
        Err(SessionError::WrongPairingCode)
    ));
    assert!(!has_epoch(&b).await);
}

#[tokio::test]
async fn the_joiner_ignores_a_scan_of_a_code_it_retired() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let mut b_events = b.subscribe();
    let request = b.pairing_request().await;
    age_codes(&b);

    b.code_listen();
    a.code_pair(&request, "Phone".to_string()).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), code(&mut b_events))
            .await
            .is_err(),
        "no exchange starts"
    );
}

/// A relay that takes connections and never answers.
async fn spawn_stalled_relay() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((conn, _)) = listener.accept().await {
            held.push(conn);
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn a_send_to_a_stalled_relay_gives_up() {
    let client = stash_transport::MailboxClient::new(spawn_stalled_relay().await);
    let mut link = Link::relay(client, [7u8; 32], false, [1u8; 16], None);
    let sent = tokio::time::timeout(
        crate::nearby::STEP_TIMEOUT + Duration::from_secs(2),
        link.send(&PairFrame::Confirm),
    )
    .await;
    assert!(matches!(
        sent,
        Ok(Err(crate::nearby::Stop::Failed(PairFailure::TimedOut)))
    ));
}

/// An unpaired session whose app can be restarted with `restart`.
async fn restartable_joiner(relay_url: Option<&str>) -> (Arc<Session>, tempfile::TempDir, ([u8; 32], [u8; 32])) {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let keys = identity.to_secret_bytes();
    let config = SessionConfig {
        identity,
        data_dir: dir.path().to_path_buf(),
        storage_key: TEST_STORAGE_KEY,
        relay: relay_url.map(|url| relay(url, None)),
    };
    (
        Arc::new(Session::open(config, Start::Unpaired).await.unwrap()),
        dir,
        keys,
    )
}

/// Closes `session` and opens its data again, as the app does on launch.
async fn restart(
    session: Arc<Session>,
    dir: &tempfile::TempDir,
    (ed25519_seed, x25519_secret): ([u8; 32], [u8; 32]),
) -> Arc<Session> {
    let relay = session.connection.read().unwrap().relay.clone();
    drop(session);
    let config = SessionConfig {
        identity: DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret),
        data_dir: dir.path().to_path_buf(),
        storage_key: TEST_STORAGE_KEY,
        relay,
    };
    Arc::new(Session::open(config, Start::Existing).await.unwrap())
}

#[tokio::test]
async fn a_joiner_that_restarted_after_its_code_was_scanned_still_pairs() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, b_dir, b_keys) = restartable_joiner(Some(&relay_url)).await;
    let request = b.pairing_request().await;
    let mut a_events = a.subscribe();
    a.code_pair(&request, "Phone".to_string()).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let b = restart(b, &b_dir, b_keys).await;
    let mut b_events = b.subscribe();
    b.code_listen();
    assert_eq!(code(&mut a_events).await, code(&mut b_events).await);
    a.nearby_confirm();
    b.nearby_confirm();
    assert!(matches!(outcome(&mut a_events).await, NearbyEvent::Admitted(_)));
    assert!(matches!(outcome(&mut b_events).await, NearbyEvent::Joined { .. }));
    assert!(b.pair_request_store.all().unwrap().is_empty());
}

#[tokio::test]
async fn a_joiner_that_restarted_still_opens_a_response_code() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, b_dir, b_keys) = restartable_joiner(None).await;
    let request = b.pairing_request().await;
    let b = restart(b, &b_dir, b_keys).await;

    let accepted = a.accept_pairing(&request).await.unwrap();
    b.apply_pair_response(&accepted.response_bytes).await.unwrap();
    assert!(has_epoch(&b).await);

    let b = restart(b, &b_dir, b_keys).await;
    assert!(b.live_pair_secrets(now_ms()).is_empty(), "dropped once joined");
}

#[tokio::test]
async fn a_restart_doesnt_bring_back_an_expired_code() {
    let (b, b_dir, b_keys) = restartable_joiner(None).await;
    b.pairing_request().await;
    let created_at = b.pair_requests.lock().unwrap()[0].1;

    let b = restart(b, &b_dir, b_keys).await;
    assert_eq!(b.live_pair_secrets(created_at).len(), 1);
    assert!(b.live_pair_secrets(created_at + PAIR_REQUEST_TTL_MS + 1).is_empty());
    assert!(b.pair_request_store.all().unwrap().is_empty());
}

#[tokio::test]
async fn an_unreadable_code_doesnt_keep_a_joiner_from_opening() {
    let (b, b_dir, b_keys) = restartable_joiner(None).await;
    b.pairing_request().await;
    stash_storage::PairRequestStore::open(b_dir.path().join("pair_requests.sqlite3"), [9u8; 32])
        .unwrap()
        .add(&[1u8; 32], now_ms())
        .unwrap();

    let b = restart(b, &b_dir, b_keys).await;
    assert!(b.live_pair_secrets(now_ms()).is_empty());
    assert!(b.pair_request_store.all().unwrap().is_empty());
}
