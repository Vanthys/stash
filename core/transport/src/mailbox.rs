//! Client for the blind mailbox relay's HTTP surface (technical.md section 7:
//! `BLOB_PUT`/`GET`/`ACK`, `LOG_PUSH`/`PULL`). Works over plain HTTP or TLS —
//! `reqwest`'s `rustls-tls-webpki-roots` feature is enabled (see
//! `Cargo.toml`) so an `https://` `base_url` (the expected case: the relay
//! sits behind a reverse proxy terminating TLS) actually works, not just
//! parses. Deliberately *not* `reqwest`'s plain `rustls` feature (pulls in
//! `rustls-platform-verifier`, which needs a Kotlin component + JNI init call
//! wired up on Android before any request can succeed) nor `default-tls`
//! (same, as of reqwest 0.13) — `webpki-roots` bundles a static Mozilla root
//! store at compile time instead, so it works identically on every target
//! this crate builds for (including the Flutter app's Android/iOS builds)
//! with zero OS-specific setup. The relay only ever sees opaque bytes here;
//! encrypting/decrypting them is the caller's job (`stash-crypto` +
//! `stash-crdt`/`stash-engine`), not this client's.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;

use stash_schema::{framing, hex, MailboxToken};

/// Chunk size for progress-reporting uploads — small enough that progress
/// callbacks land often enough to feel live on a slow connection, large
/// enough not to dominate overhead on a fast one.
const PROGRESS_CHUNK_BYTES: usize = 64 * 1024;

/// How long a blob transfer can go with *zero* bytes moving before it's
/// treated as dead rather than just slow. There's no per-request timeout on
/// these calls otherwise (see `MailboxClient::new`'s doc comment) precisely
/// so a large, slow-but-still-moving transfer isn't cut off — this catches
/// the other failure mode: a connection that stops moving any bytes at all
/// and never errors out on its own (a dead peer with no TCP reset, or the
/// OS suspending the app's network I/O while backgrounded) would otherwise
/// hang the calling `.await` forever with no way to retry.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum TransportError {
    Http(reqwest::Error),
    /// The relay responded with a non-success status we don't otherwise
    /// special-case (e.g. a 500).
    Server(u16),
    /// A response body couldn't be parsed into the shape we expected
    /// (wrong-length blob id, malformed frame encoding).
    Malformed,
    /// A blob transfer went `STALL_TIMEOUT` with no bytes moving at all —
    /// distinct from a slow-but-progressing one, which this never fires
    /// for. See `STALL_TIMEOUT`'s doc comment for why this exists.
    Stalled,
    /// This `MailboxClient` was built `disabled` (a device set up for
    /// purely local use, with no relay chosen — see docs/roadmap.md's
    /// "Relay choice" item) — every method fails immediately with this
    /// rather than attempting network I/O against an absent URL. Callers
    /// throughout `stash-engine`/`stash-bridge` already treat sync failures
    /// as best-effort (logged and swallowed, or surfaced as a plain error
    /// message), so this needs no special-casing at any call site — a
    /// disabled client just always "fails" the same way an unreachable one
    /// would, immediately and without a network round-trip.
    NoRelayConfigured,
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // `reqwest::Error`'s own `Display` only prints its outermost
            // message (e.g. "error sending request for url (...)") and
            // drops the actual cause (DNS failure, TLS handshake error,
            // connection refused, ...), which lives in the `source()` chain
            // instead — walk it so that reason isn't silently lost.
            TransportError::Http(e) => {
                write!(f, "HTTP error: {e}")?;
                let mut source = std::error::Error::source(e as &dyn std::error::Error);
                while let Some(s) = source {
                    write!(f, ": {s}")?;
                    source = s.source();
                }
                Ok(())
            }
            TransportError::Server(401) => write!(
                f,
                "relay rejected this device's credentials (401): the relay passphrase is missing or doesn't match the relay's"
            ),
            TransportError::Server(404) => write!(
                f,
                "relay endpoint not found (404): check the relay URL points at a Stash relay (no extra path)"
            ),
            TransportError::Server(status) => write!(f, "relay returned status {status}"),
            TransportError::Malformed => write!(f, "malformed response body"),
            TransportError::Stalled => {
                write!(f, "transfer stalled: no data moved for {}s", STALL_TIMEOUT.as_secs())
            }
            TransportError::NoRelayConfigured => {
                write!(f, "no relay is configured for this device")
            }
        }
    }
}

impl std::error::Error for TransportError {}

impl From<reqwest::Error> for TransportError {
    fn from(e: reqwest::Error) -> Self {
        TransportError::Http(e)
    }
}

/// Cheap to clone — `reqwest::Client` is internally `Arc`-based, so sharing
/// one `MailboxClient` across tasks (e.g. a background sync loop alongside
/// on-demand broadcasts) doesn't duplicate any connection pool.
#[derive(Clone)]
pub struct MailboxClient {
    /// `None` for a device set up with no relay at all (purely local use —
    /// see `disabled`). Every method that would otherwise build a URL from
    /// this bails out via `base_url_or_disabled` instead.
    base_url: Option<String>,
    http: reqwest::Client,
    /// `Some` for a private relay — sent as `Authorization: Bearer
    /// <hex>` on every request. See `with_auth`.
    auth_token: Option<[u8; 32]>,
}

impl MailboxClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self::with_auth(base_url, None)
    }

    /// Same as `new`, but every request carries `Authorization: Bearer
    /// <hex(auth_token)>` — for a relay whose operator configured
    /// `STASH_RELAY_ACCESS_TOKENS` (see `stash-server`). `auth_token` is
    /// typically `stash_crypto::derive_relay_token(passphrase)`'s output,
    /// computed once by the caller and passed in already-derived — this
    /// client has no opinion on where it came from, only that it's sent.
    /// `None` behaves exactly like `new` (no header sent — today's open,
    /// public-relay behavior).
    pub fn with_auth(base_url: impl Into<String>, auth_token: Option<[u8; 32]>) -> Self {
        Self::build(Some(base_url.into()), auth_token)
    }

    /// A client for a device with no relay configured at all — every
    /// method fails immediately with `TransportError::NoRelayConfigured`,
    /// no network attempted. For purely local, single-device use, or a
    /// group that hasn't (yet) chosen a relay — see docs/roadmap.md's
    /// "Relay choice" item. Still cheap to construct/clone like any other
    /// `MailboxClient`, so callers never need to special-case "do I even
    /// have a client" — they always have one, it's just inert.
    pub fn disabled() -> Self {
        Self::build(None, None)
    }

    fn build(base_url: Option<String>, auth_token: Option<[u8; 32]>) -> Self {
        // Every endpoint is built as `format!("{base_url}/...")`, so a
        // trailing slash (easy to paste in) would yield `//mailbox/...`,
        // which matches no relay route and fails every call with a 404.
        let base_url = base_url.map(|u| u.trim().trim_end_matches('/').to_string());
        Self {
            base_url,
            http: reqwest::Client::builder()
                // Bounds only the connect/TLS-handshake phase, not a whole
                // request's duration — a relay that's genuinely unreachable
                // (wrong URL, DNS/network dead) fails fast instead of
                // hanging forever with no feedback, but a large, slow-but-
                // still-progressing upload/download over a bad connection
                // isn't artificially cut off partway through.
                .connect_timeout(Duration::from_secs(15))
                .build()
                .expect("reqwest client builder with only a connect timeout never fails"),
            auth_token,
        }
    }

    /// `Ok(&base_url)` normally; `Err(NoRelayConfigured)` for a `disabled`
    /// client — every method below starts with this instead of touching
    /// `self.base_url` directly, so there's exactly one place a "no relay"
    /// device can slip through and accidentally attempt real network I/O.
    fn base_url_or_disabled(&self) -> Result<&str, TransportError> {
        self.base_url.as_deref().ok_or(TransportError::NoRelayConfigured)
    }

    /// Attaches `Authorization: Bearer <hex(auth_token)>` if this client was
    /// built `with_auth`; a plain pass-through otherwise. Every request
    /// builder below routes through this instead of calling `.send()`
    /// directly, so there's exactly one place that can forget it.
    fn authorize(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth_token {
            Some(token) => builder.bearer_auth(hex::encode(token)),
            None => builder,
        }
    }

    /// `BLOB_PUT`: uploads an encrypted attachment, returning its content
    /// address (`BLAKE3(ciphertext)`, same as `stash_storage::BlobStore::put`).
    pub async fn put_blob(&self, ciphertext: Vec<u8>) -> Result<[u8; 32], TransportError> {
        self.put_blob_with_progress(ciphertext, |_sent, _total| {}).await
    }

    /// Same as `put_blob`, but calls `on_progress(bytes_sent, total_bytes)`
    /// as each chunk is handed off to the connection — the only visibility
    /// a caller otherwise has into a large upload is "it's still not done".
    /// `bytes_sent` counts what's left this client, not what the relay has
    /// actually received/acked; good enough for a progress bar, not a
    /// delivery guarantee (the relay's final response status is still
    /// what determines success/failure).
    pub async fn put_blob_with_progress(
        &self,
        ciphertext: Vec<u8>,
        on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<[u8; 32], TransportError> {
        let base_url = self.base_url_or_disabled()?;
        let total = ciphertext.len() as u64;
        let sent = Arc::new(AtomicU64::new(0));
        // Ticks every time a chunk actually goes out — `stall_watchdog`
        // races this against the request below so a connection that stops
        // moving bytes entirely (rather than erroring out on its own) still
        // eventually fails instead of hanging the caller forever. Note this
        // keeps counting during the final "all bytes sent, waiting on the
        // relay's response" moment too, not just the send phase — fine in
        // practice (writing a blob to disk is fast), just not a perfectly
        // pure "upload" stall signal.
        let last_activity = Arc::new(StdMutex::new(Instant::now()));
        let watchdog_activity = last_activity.clone();
        let chunks: Vec<Result<Bytes, std::io::Error>> = ciphertext
            .chunks(PROGRESS_CHUNK_BYTES)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect();
        let stream = futures_util::stream::iter(chunks).inspect(move |chunk| {
            if let Ok(chunk) = chunk {
                let now = sent.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64;
                *watchdog_activity.lock().unwrap() = Instant::now();
                on_progress(now, total);
            }
        });
        let request = self
            .authorize(self.http.post(format!("{base_url}/blob")))
            .body(reqwest::Body::wrap_stream(stream))
            .send();
        let resp = tokio::select! {
            result = request => result?,
            _ = stall_watchdog(last_activity) => return Err(TransportError::Stalled),
        };
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        resp.bytes()
            .await?
            .as_ref()
            .try_into()
            .map_err(|_| TransportError::Malformed)
    }

    /// `BLOB_GET`. `Ok(None)` means not found — never uploaded, already
    /// ACKed, or TTL-expired; all indistinguishable to a client by design.
    pub async fn get_blob(&self, blob_id: &[u8; 32]) -> Result<Option<Vec<u8>>, TransportError> {
        self.get_blob_with_progress(blob_id, |_received, _total| {}).await
    }

    /// Same as `get_blob`, but calls `on_progress(bytes_received, total_bytes)`
    /// as each chunk of the response arrives. `total_bytes` is `0` if the
    /// relay didn't send a `Content-Length` (shouldn't happen against
    /// `stash-server`, but a caller's progress UI should treat `0` as
    /// "unknown" rather than "already done").
    pub async fn get_blob_with_progress(
        &self,
        blob_id: &[u8; 32],
        on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<Option<Vec<u8>>, TransportError> {
        let url = format!("{}/blob/{}", self.base_url_or_disabled()?, hex::encode(blob_id));
        let resp = self.authorize(self.http.get(url)).send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        let total = resp.content_length().unwrap_or(0);
        let mut received = 0u64;
        let mut buf = Vec::with_capacity(total as usize);
        let mut stream = resp.bytes_stream();
        // Each iteration re-arms its own timeout, so this only fires on a
        // genuine stall (no chunk at all for `STALL_TIMEOUT`) — a slow but
        // steady trickle of chunks keeps resetting it indefinitely.
        while let Some(chunk) = tokio::time::timeout(STALL_TIMEOUT, stream.next())
            .await
            .map_err(|_| TransportError::Stalled)?
        {
            let chunk = chunk?;
            received += chunk.len() as u64;
            on_progress(received, total);
            buf.extend_from_slice(&chunk);
        }
        Ok(Some(buf))
    }

    /// `BLOB_ACK`: confirms delivery, letting the relay purge the payload
    /// immediately instead of waiting for TTL expiry.
    pub async fn ack_blob(&self, blob_id: &[u8; 32]) -> Result<(), TransportError> {
        let url = format!("{}/blob/{}/ack", self.base_url_or_disabled()?, hex::encode(blob_id));
        let resp = self.authorize(self.http.post(url)).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(())
    }

    /// `LOG_PUSH`: enqueues one opaque payload (in the real protocol, a
    /// serialized+encrypted `WireEnvelope`) into `token`'s mailbox.
    pub async fn push(&self, token: &MailboxToken, payload: Vec<u8>) -> Result<(), TransportError> {
        let url = format!("{}/mailbox/{}", self.base_url_or_disabled()?, hex::encode(token));
        let resp = self.authorize(self.http.post(url)).body(payload).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(())
    }

    /// `LOG_PULL`: drains everything currently queued for `token`, oldest
    /// first. Draining is destructive server-side — there's no separate ack
    /// step for mailbox messages (unlike blobs).
    pub async fn pull(&self, token: &MailboxToken) -> Result<Vec<Vec<u8>>, TransportError> {
        let url = format!("{}/mailbox/{}", self.base_url_or_disabled()?, hex::encode(token));
        let resp = self.authorize(self.http.get(url)).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        let bytes = resp.bytes().await?;
        framing::decode_frames(&bytes).ok_or(TransportError::Malformed)
    }
}

/// Resolves once `last_activity` hasn't been touched for `STALL_TIMEOUT` —
/// meant to be raced via `tokio::select!` against an actual transfer
/// (`put_blob_with_progress`'s upload has no other point to interrupt, unlike
/// the download side's chunk-by-chunk loop, which times out directly
/// instead). Never resolves on its own while the transfer keeps moving.
async fn stall_watchdog(last_activity: Arc<StdMutex<Instant>>) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if last_activity.lock().unwrap().elapsed() >= STALL_TIMEOUT {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spins up a *real* `stash-server` router on a real loopback socket —
    /// no mocking — and returns its base URL. The tempdir must outlive the
    /// server, hence it's returned alongside.
    async fn spawn_test_relay() -> (String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open(dir.path()).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (format!("http://{addr}"), dir)
    }

    /// Same as `spawn_test_relay`, but only `accepted` authenticates. Uses a
    /// raw byte token rather than `stash_crypto::derive_relay_token` — this
    /// module only needs to prove `with_auth` sends *some* correctly-shaped
    /// `Authorization` header, not re-derive a real passphrase (that
    /// end-to-end proof lives in `bridge/src/api_tests.rs`, the one place
    /// that pays the real KDF's cost).
    async fn spawn_test_relay_private(accepted: [u8; 32]) -> (String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open_private(dir.path(), Some(std::collections::HashSet::from([accepted]))).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (format!("http://{addr}"), dir)
    }

    #[tokio::test]
    async fn blob_put_get_ack_roundtrip_over_a_real_socket() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);

        let blob_id = client.put_blob(b"ciphertext".to_vec()).await.unwrap();
        assert_eq!(client.get_blob(&blob_id).await.unwrap().unwrap(), b"ciphertext");

        client.ack_blob(&blob_id).await.unwrap();
        assert!(
            client.get_blob(&blob_id).await.unwrap().is_none(),
            "ack must purge the blob immediately"
        );
    }

    /// Axum caps request bodies at 2MB by default for any `Bytes`-extracting
    /// handler — `stash-server`'s `build_router` disables that explicitly
    /// (see its doc comment) since attachments are exactly what this relay
    /// exists to hold. Proves a body bigger than that default actually
    /// round-trips instead of getting silently rejected partway through.
    #[tokio::test]
    async fn a_blob_bigger_than_axums_default_body_limit_still_roundtrips() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);

        let big = vec![42u8; 3 * 1024 * 1024]; // 3MB, past the 2MB default
        let blob_id = client.put_blob(big.clone()).await.unwrap();
        assert_eq!(client.get_blob(&blob_id).await.unwrap().unwrap(), big);
    }

    #[tokio::test]
    async fn mailbox_push_pull_drains_in_order_over_a_real_socket() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        let token = [7u8; 32];

        client.push(&token, b"first".to_vec()).await.unwrap();
        client.push(&token, b"second".to_vec()).await.unwrap();

        let pulled = client.pull(&token).await.unwrap();
        assert_eq!(pulled, vec![b"first".to_vec(), b"second".to_vec()]);
        assert!(client.pull(&token).await.unwrap().is_empty(), "pull drains");
    }

    #[tokio::test]
    async fn separate_mailbox_tokens_stay_isolated() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        let a = [1u8; 32];
        let b = [2u8; 32];

        client.push(&a, b"for a".to_vec()).await.unwrap();
        assert!(client.pull(&b).await.unwrap().is_empty());
        assert_eq!(client.pull(&a).await.unwrap(), vec![b"for a".to_vec()]);
    }

    #[tokio::test]
    async fn trailing_slash_in_base_url_still_reaches_the_relay() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(format!(" {base_url}// "));
        let token = [3u8; 32];

        client.push(&token, b"hi".to_vec()).await.unwrap();
        assert_eq!(client.pull(&token).await.unwrap(), vec![b"hi".to_vec()]);
    }

    #[tokio::test]
    async fn missing_blob_is_none_not_an_error() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        assert!(client.get_blob(&[0u8; 32]).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn progress_callbacks_reach_the_full_size_on_both_ends() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        // Bigger than one progress chunk so there's more than a single
        // callback to observe.
        let payload = vec![7u8; PROGRESS_CHUNK_BYTES * 3 + 100];
        let total = payload.len() as u64;

        let upload_progress = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorder = upload_progress.clone();
        let blob_id = client
            .put_blob_with_progress(payload.clone(), move |sent, total| {
                recorder.lock().unwrap().push((sent, total));
            })
            .await
            .unwrap();
        let upload_progress = upload_progress.lock().unwrap().clone();
        assert!(upload_progress.len() > 1, "expected more than one progress callback");
        assert!(upload_progress.iter().all(|&(_, t)| t == total));
        assert_eq!(upload_progress.last().unwrap().0, total, "last callback should reach the full size");
        assert!(
            upload_progress.windows(2).all(|w| w[0].0 <= w[1].0),
            "bytes-sent should only ever increase"
        );

        let download_progress = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorder = download_progress.clone();
        let fetched = client
            .get_blob_with_progress(&blob_id, move |received, total| {
                recorder.lock().unwrap().push((received, total));
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fetched, payload);
        let download_progress = download_progress.lock().unwrap().clone();
        assert_eq!(download_progress.last().unwrap(), &(total, total));
    }

    #[tokio::test]
    async fn plain_new_sends_no_authorization_header_and_a_private_relay_rejects_it() {
        let (base_url, _dir) = spawn_test_relay_private([1u8; 32]).await;
        let client = MailboxClient::new(base_url); // no auth configured

        let result = client.push(&[7u8; 32], b"hello".to_vec()).await;
        assert!(matches!(result, Err(TransportError::Server(401))));
    }

    #[tokio::test]
    async fn with_auth_and_the_right_token_authenticates() {
        let (base_url, _dir) = spawn_test_relay_private([1u8; 32]).await;
        let client = MailboxClient::with_auth(base_url, Some([1u8; 32]));

        client.push(&[7u8; 32], b"hello".to_vec()).await.unwrap();
        assert_eq!(client.pull(&[7u8; 32]).await.unwrap(), vec![b"hello".to_vec()]);
    }

    #[tokio::test]
    async fn with_auth_and_the_wrong_token_is_rejected() {
        let (base_url, _dir) = spawn_test_relay_private([1u8; 32]).await;
        let client = MailboxClient::with_auth(base_url, Some([2u8; 32]));

        let result = client.push(&[7u8; 32], b"hello".to_vec()).await;
        assert!(matches!(result, Err(TransportError::Server(401))));
    }

    /// `with_auth(_, None)` must behave exactly like `new` — every other
    /// test above already proves `new` works against a public relay; this
    /// pins down that the two constructors aren't secretly different.
    #[tokio::test]
    async fn with_auth_none_behaves_like_new_against_a_public_relay() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::with_auth(base_url, None);

        client.push(&[7u8; 32], b"hello".to_vec()).await.unwrap();
        assert_eq!(client.pull(&[7u8; 32]).await.unwrap(), vec![b"hello".to_vec()]);
    }

    /// `disabled` must fail every method immediately with
    /// `NoRelayConfigured` — no network attempt at all (nothing is bound
    /// or spawned in this test, so there's nothing for a real request to
    /// even reach; a hang here would mean it tried anyway).
    #[tokio::test]
    async fn disabled_fails_every_method_with_no_relay_configured() {
        let client = MailboxClient::disabled();

        assert!(matches!(client.push(&[7u8; 32], b"hello".to_vec()).await, Err(TransportError::NoRelayConfigured)));
        assert!(matches!(client.pull(&[7u8; 32]).await, Err(TransportError::NoRelayConfigured)));
        assert!(matches!(client.put_blob(b"ciphertext".to_vec()).await, Err(TransportError::NoRelayConfigured)));
        assert!(matches!(client.get_blob(&[0u8; 32]).await, Err(TransportError::NoRelayConfigured)));
        assert!(matches!(client.ack_blob(&[0u8; 32]).await, Err(TransportError::NoRelayConfigured)));
    }
}
