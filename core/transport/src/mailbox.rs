//! HTTP client for the blind mailbox relay (technical.md section 7).
//!
//! TLS uses `rustls-tls-webpki-roots`. The plain `rustls` and `default-tls`
//! features need JNI setup on Android before any request can succeed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;
use tokio::io::AsyncReadExt;

use stash_schema::{MailboxToken, framing, hex};

const PROGRESS_CHUNK_BYTES: usize = 64 * 1024;

/// How long a blob transfer may move zero bytes before failing. There is no
/// whole-request timeout, so this is what stops a dead connection hanging forever.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Uploads above this ask the relay for its limit first. A relay answers 413
/// while the body is still going out, which the sender sees as a dropped
/// connection, not as a status.
const LIMIT_CHECK_BYTES: u64 = 1024 * 1024;

const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);

/// What a relay says it keeps and accepts, from `/health`. A relay may not
/// keep its word, so this is for efficiency and for telling the user, never
/// for correctness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayLimits {
    pub mailbox_retention: Duration,
    pub blob_retention: Duration,
    /// Mailboxes survive a relay restart.
    pub mailbox_persistent: bool,
    pub max_blob_bytes: u64,
    pub max_message_bytes: u64,
    pub max_mailbox_messages: u64,
}

impl RelayLimits {
    fn parse(json: &str) -> Option<Self> {
        Some(Self {
            mailbox_retention: Duration::from_secs(json_member(json, "mailbox_retention_secs")?.parse().ok()?),
            blob_retention: Duration::from_secs(json_member(json, "blob_retention_secs")?.parse().ok()?),
            mailbox_persistent: json_member(json, "mailbox_persistent")?.parse().ok()?,
            max_blob_bytes: json_member(json, "max_blob_bytes")?.parse().ok()?,
            max_message_bytes: json_member(json, "max_message_bytes")?.parse().ok()?,
            max_mailbox_messages: json_member(json, "max_mailbox_messages")?.parse().ok()?,
        })
    }
}

/// The number or boolean at `"name":` in a flat JSON object.
fn json_member<'a>(json: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("\"{name}\":");
    let value = json[json.find(&key)? + key.len()..].trim_start();
    let end = value.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(value.len());
    Some(&value[..end])
}

#[derive(Debug)]
pub enum TransportError {
    Http(reqwest::Error),
    /// Non-success HTTP status.
    Server(u16),
    /// Over the limit the relay reports. Nothing was sent.
    TooLarge {
        size: u64,
        limit: u64,
    },
    Malformed,
    Stalled,
    /// Writing what arrived, or reading what's sent, failed on this device.
    Io(std::io::Error),
    /// Returned by every method of a `disabled` client.
    NoRelayConfigured,
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // reqwest's Display omits the underlying cause, so walk the source chain.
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
            TransportError::Server(413) => write!(
                f,
                "relay refused it as too large (413): it is over the size limit this relay accepts"
            ),
            TransportError::Server(status) => write!(f, "relay returned status {status}"),
            TransportError::Io(e) => write!(f, "{e}"),
            TransportError::TooLarge { size, limit } => write!(
                f,
                "too large for this relay: {size} bytes, and it accepts up to {limit}"
            ),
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

impl TransportError {
    /// The relay refused the blob or message for its size. Retrying can't help.
    pub fn is_too_large(&self) -> bool {
        matches!(self, TransportError::Server(413) | TransportError::TooLarge { .. })
    }

    /// The relay refused this device's passphrase, or wants one it didn't get.
    pub fn is_passphrase_rejected(&self) -> bool {
        matches!(self, TransportError::Server(401))
    }
}

impl From<reqwest::Error> for TransportError {
    fn from(e: reqwest::Error) -> Self {
        TransportError::Http(e)
    }
}

/// Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct MailboxClient {
    /// `None` when no relay is configured.
    base_url: Option<String>,
    http: reqwest::Client,
    auth_token: Option<[u8; 32]>,
}

impl MailboxClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self::with_auth(base_url, None)
    }

    /// Sends `auth_token` as a hex bearer token, for a private relay.
    pub fn with_auth(base_url: impl Into<String>, auth_token: Option<[u8; 32]>) -> Self {
        Self::build(Some(base_url.into()), auth_token)
    }

    /// Every method fails with `NoRelayConfigured` without touching the network.
    pub fn disabled() -> Self {
        Self::build(None, None)
    }

    fn build(base_url: Option<String>, auth_token: Option<[u8; 32]>) -> Self {
        // A trailing slash would produce `//mailbox/...` and 404.
        let base_url = base_url.map(|u| u.trim().trim_end_matches('/').to_string());
        Self {
            base_url,
            http: reqwest::Client::builder()
                // No whole-request timeout so slow large transfers aren't cut off.
                .connect_timeout(Duration::from_secs(15))
                .build()
                .expect("reqwest client builder with only a connect timeout never fails"),
            auth_token,
        }
    }

    fn base_url_or_disabled(&self) -> Result<&str, TransportError> {
        self.base_url.as_deref().ok_or(TransportError::NoRelayConfigured)
    }

    fn authorize(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth_token {
            Some(token) => builder.bearer_auth(hex::encode(token)),
            None => builder,
        }
    }

    /// What the relay reports in `/health`. `Ok(None)` for a relay too old to
    /// report its settings.
    pub async fn limits(&self) -> Result<Option<RelayLimits>, TransportError> {
        let url = format!("{}/health", self.base_url_or_disabled()?);
        let resp = self.http.get(url).timeout(HEALTH_TIMEOUT).send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(RelayLimits::parse(&resp.text().await?))
    }

    /// `BLOB_PUT`. Returns `BLAKE3(ciphertext)`. For a blob in memory; see
    /// `put_blob_file`.
    pub async fn put_blob(&self, ciphertext: Vec<u8>) -> Result<[u8; 32], TransportError> {
        let total = ciphertext.len() as u64;
        let chunks: Vec<Result<Bytes, std::io::Error>> = ciphertext
            .chunks(PROGRESS_CHUNK_BYTES)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect();
        self.put_blob_stream(futures_util::stream::iter(chunks), total, |_sent, _total| {})
            .await
    }

    /// `put_blob` reading `total` bytes from `file` as they're sent, so a
    /// large blob isn't held in memory. `on_progress(bytes_sent, total_bytes)`
    /// counts bytes handed to the connection, not bytes the relay has received.
    pub async fn put_blob_file(
        &self,
        file: std::fs::File,
        total: u64,
        on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<[u8; 32], TransportError> {
        let chunks = futures_util::stream::unfold(Some(tokio::fs::File::from_std(file)), |file| async move {
            let mut file = file?;
            let mut buf = vec![0u8; PROGRESS_CHUNK_BYTES];
            match file.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    Some((Ok(Bytes::from(buf)), Some(file)))
                }
                // Ends the stream after this, which fails the upload.
                Err(e) => Some((Err(e), None)),
            }
        });
        self.put_blob_stream(chunks, total, on_progress).await
    }

    async fn put_blob_stream(
        &self,
        chunks: impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + Sync + 'static,
        total: u64,
        on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<[u8; 32], TransportError> {
        let base_url = self.base_url_or_disabled()?;
        if total > LIMIT_CHECK_BYTES
            // If the relay can't say, the upload itself finds out.
            && let Ok(Some(limits)) = self.limits().await
            && total > limits.max_blob_bytes
        {
            return Err(TransportError::TooLarge {
                size: total,
                limit: limits.max_blob_bytes,
            });
        }
        let sent = Arc::new(AtomicU64::new(0));
        // Updated per chunk sent. The watchdog also covers the wait for the response.
        let last_activity = Arc::new(StdMutex::new(Instant::now()));
        let watchdog_activity = last_activity.clone();
        let stream = chunks.inspect(move |chunk| {
            if let Ok(chunk) = chunk {
                let now = sent.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64;
                *watchdog_activity.lock().unwrap() = Instant::now();
                on_progress(now, total);
            }
        });
        let request = self
            .authorize(self.http.post(format!("{base_url}/blob")))
            .header(reqwest::header::CONTENT_LENGTH, total)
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

    /// `BLOB_GET`. `Ok(None)` if never uploaded or expired. The whole blob in
    /// memory; see `get_blob_into`.
    pub async fn get_blob(&self, blob_id: &[u8; 32]) -> Result<Option<Vec<u8>>, TransportError> {
        let mut blob = Vec::new();
        let found = self
            .get_blob_into(
                blob_id,
                |chunk| {
                    blob.extend_from_slice(chunk);
                    Ok(())
                },
                |_received, _total| {},
            )
            .await?;
        Ok(found.then_some(blob))
    }

    /// `BLOB_GET`, handing each chunk to `sink` as it arrives, so a large blob
    /// isn't held in memory. `Ok(false)` if never uploaded or expired.
    /// `on_progress(bytes_received, total_bytes)`; `total_bytes` is 0 if unknown.
    pub async fn get_blob_into(
        &self,
        blob_id: &[u8; 32],
        mut sink: impl FnMut(&[u8]) -> std::io::Result<()>,
        on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<bool, TransportError> {
        let url = format!("{}/blob/{}", self.base_url_or_disabled()?, hex::encode(blob_id));
        let resp = self.authorize(self.http.get(url)).send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        // The relay isn't trusted, so its length is only for progress.
        let total = resp.content_length().unwrap_or(0);
        let mut received = 0u64;
        let mut stream = resp.bytes_stream();
        // Per-chunk timeout, so only a full stall fails.
        while let Some(chunk) = tokio::time::timeout(STALL_TIMEOUT, stream.next())
            .await
            .map_err(|_| TransportError::Stalled)?
        {
            let chunk = chunk?;
            received += chunk.len() as u64;
            sink(&chunk).map_err(TransportError::Io)?;
            on_progress(received, total);
        }
        Ok(true)
    }

    /// Whether the relay has the blob, without downloading it.
    pub async fn has_blob(&self, blob_id: &[u8; 32]) -> Result<bool, TransportError> {
        let url = format!("{}/blob/{}", self.base_url_or_disabled()?, hex::encode(blob_id));
        let resp = self
            .authorize(self.http.head(url))
            .timeout(HEALTH_TIMEOUT)
            .send()
            .await?;
        match resp.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(false),
            status if status.is_success() => Ok(true),
            status => Err(TransportError::Server(status.as_u16())),
        }
    }

    /// `LOG_PUSH`.
    pub async fn push(&self, token: &MailboxToken, payload: Vec<u8>) -> Result<(), TransportError> {
        let url = format!("{}/mailbox/{}", self.base_url_or_disabled()?, hex::encode(token));
        let resp = self.authorize(self.http.post(url)).body(payload).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(())
    }

    /// `LOG_PULL`: drains the mailbox, oldest first. Destructive, no ack step.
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

/// The most tokens the relay takes in one `POST /pull`.
pub const MAX_PULL_TOKENS: usize = 1024;

impl MailboxClient {
    /// `pull` for several mailboxes, answered in the same order. One request
    /// per `MAX_PULL_TOKENS`. A pull drains what it gets, so once one request
    /// went through, a later one that fails only leaves its tokens empty:
    /// their messages stay on the relay for the next pull.
    pub async fn pull_many(&self, tokens: &[MailboxToken]) -> Result<Vec<Vec<Vec<u8>>>, TransportError> {
        self.base_url_or_disabled()?;
        let mut pulled = Vec::with_capacity(tokens.len());
        for batch in tokens.chunks(MAX_PULL_TOKENS) {
            match self.pull_batch(batch).await {
                Ok(answers) => pulled.extend(answers),
                Err(e) if pulled.is_empty() => return Err(e),
                Err(e) => {
                    log::warn!("pulling {} mailboxes failed, left for the next pull: {e}", batch.len());
                    pulled.resize(pulled.len() + batch.len(), Vec::new());
                }
            }
        }
        Ok(pulled)
    }

    async fn pull_batch(&self, tokens: &[MailboxToken]) -> Result<Vec<Vec<Vec<u8>>>, TransportError> {
        let url = format!("{}/pull", self.base_url_or_disabled()?);
        let resp = self.authorize(self.http.post(url)).body(tokens.concat()).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        let bytes = resp.bytes().await?;
        let per_token = framing::decode_frames(&bytes).ok_or(TransportError::Malformed)?;
        if per_token.len() != tokens.len() {
            return Err(TransportError::Malformed);
        }
        per_token
            .iter()
            .map(|frames| framing::decode_frames(frames).ok_or(TransportError::Malformed))
            .collect()
    }
}

/// Resolves once `last_activity` is older than `STALL_TIMEOUT`.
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

    /// The returned tempdir must outlive the server.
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

    async fn spawn_test_relay_private(accepted: [u8; 32]) -> (String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open_private(dir.path(), Some(std::collections::HashSet::from([accepted])))
            .unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (format!("http://{addr}"), dir)
    }

    async fn spawn_test_relay_with(config: stash_server::RelayConfig) -> (String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open_with(dir.path(), None, config).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (format!("http://{addr}"), dir)
    }

    #[tokio::test]
    async fn limits_are_read_from_health_without_a_token() {
        let config = stash_server::RelayConfig {
            mailbox_retention: Duration::from_secs(3600),
            persist_mailboxes: true,
            max_mailbox_messages: 32,
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let tokens = Some(std::collections::HashSet::from([[1u8; 32]]));
        let state = stash_server::AppState::open_with(dir.path(), tokens, config.clone()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, stash_server::build_router(state)).await.unwrap();
        });

        let limits = MailboxClient::new(format!("http://{addr}"))
            .limits()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            limits,
            RelayLimits {
                mailbox_retention: config.mailbox_retention,
                blob_retention: config.blob_retention,
                mailbox_persistent: true,
                max_blob_bytes: config.max_blob_bytes as u64,
                max_message_bytes: config.max_message_bytes as u64,
                max_mailbox_messages: 32,
            }
        );
    }

    #[test]
    fn a_relay_that_reports_no_settings_has_no_limits() {
        assert_eq!(
            RelayLimits::parse(r#"{"status":"ok","version":"0.1.1","protocol":3}"#),
            None
        );
    }

    /// More tokens than the relay takes at once go out in several requests,
    /// answered in order.
    #[tokio::test]
    async fn a_pull_past_the_relays_limit_is_split() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        let tokens: Vec<MailboxToken> = (0..MAX_PULL_TOKENS as u32 + 2)
            .map(|i| {
                let mut token = [0u8; 32];
                token[..4].copy_from_slice(&i.to_be_bytes());
                token
            })
            .collect();
        let (first, last) = (tokens[0], tokens[tokens.len() - 1]);
        client.push(&first, b"first".to_vec()).await.unwrap();
        client.push(&last, b"last".to_vec()).await.unwrap();

        let pulled = client.pull_many(&tokens).await.unwrap();
        assert_eq!(pulled.len(), tokens.len());
        assert_eq!(pulled[0], vec![b"first".to_vec()]);
        assert_eq!(pulled[tokens.len() - 1], vec![b"last".to_vec()]);
        assert!(pulled[1..tokens.len() - 1].iter().all(Vec::is_empty));
    }

    /// What the first request drained isn't lost when a later one fails.
    #[tokio::test]
    async fn a_failed_later_batch_keeps_what_earlier_ones_drained() {
        let requests = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&requests);
        let router = axum::Router::new().route(
            "/pull",
            axum::routing::post(move |body: Bytes| {
                let counter = Arc::clone(&counter);
                async move {
                    if counter.fetch_add(1, Ordering::SeqCst) > 0 {
                        return Err(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
                    }
                    let mut answers = vec![framing::encode_frames(&[]); body.len() / 32];
                    answers[0] = framing::encode_frames(&[b"drained".to_vec()]);
                    Ok(framing::encode_frames(&answers))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = MailboxClient::new(format!("http://{addr}"));

        let tokens = vec![[0u8; 32]; MAX_PULL_TOKENS + 2];
        let pulled = client.pull_many(&tokens).await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert_eq!(pulled.len(), tokens.len());
        assert_eq!(pulled[0], vec![b"drained".to_vec()]);
        assert!(pulled[MAX_PULL_TOKENS..].iter().all(Vec::is_empty));
    }

    #[tokio::test]
    async fn blob_put_get_roundtrip_over_a_real_socket() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);

        assert!(!client.has_blob(&[9u8; 32]).await.unwrap());
        let blob_id = client.put_blob(b"ciphertext".to_vec()).await.unwrap();
        assert!(client.has_blob(&blob_id).await.unwrap());
        assert_eq!(client.get_blob(&blob_id).await.unwrap().unwrap(), b"ciphertext");
    }

    #[tokio::test]
    async fn a_blob_or_message_over_the_relays_limit_is_reported_as_too_large() {
        let (base_url, _dir) = spawn_test_relay_with(stash_server::RelayConfig {
            max_blob_bytes: 1024 * 1024,
            max_message_bytes: 1024,
            ..Default::default()
        })
        .await;
        let client = MailboxClient::new(base_url);

        // The second is far over the limit: the relay would drop the connection mid-upload.
        for size in [1024 * 1024 + 1, 24 * 1024 * 1024] {
            let err = client.put_blob(vec![7u8; size]).await.unwrap_err();
            assert!(
                matches!(err, TransportError::TooLarge { limit: 1_048_576, .. }),
                "{size} bytes: {err}"
            );
            assert!(err.to_string().contains("too large"), "{err}");
        }
        let err = client.push(&[7u8; 32], vec![7u8; 1025]).await.unwrap_err();
        assert!(err.is_too_large(), "{err}");

        // Within the limits it still works.
        client.put_blob(vec![7u8; 1024 * 1024]).await.unwrap();
        client.push(&[7u8; 32], vec![7u8; 1024]).await.unwrap();
        assert_eq!(client.pull(&[7u8; 32]).await.unwrap(), vec![vec![7u8; 1024]]);
    }

    #[tokio::test]
    async fn a_blob_bigger_than_axums_default_body_limit_still_roundtrips() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);

        let big = vec![42u8; 3 * 1024 * 1024]; // Axum's default limit is 2MB.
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
    async fn a_blob_streams_from_a_file_and_into_a_sink_with_progress() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        let payload = vec![7u8; PROGRESS_CHUNK_BYTES * 3 + 100];
        let total = payload.len() as u64;
        let file_dir = tempfile::tempdir().unwrap();
        let path = file_dir.path().join("blob");
        std::fs::write(&path, &payload).unwrap();

        let upload_progress = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorder = upload_progress.clone();
        let blob_id = client
            .put_blob_file(std::fs::File::open(&path).unwrap(), total, move |sent, total| {
                recorder.lock().unwrap().push((sent, total));
            })
            .await
            .unwrap();
        let upload_progress = upload_progress.lock().unwrap().clone();
        assert!(upload_progress.len() > 1, "expected more than one progress callback");
        assert!(upload_progress.iter().all(|&(_, t)| t == total));
        assert_eq!(
            upload_progress.last().unwrap().0,
            total,
            "last callback should reach the full size"
        );
        assert!(
            upload_progress.windows(2).all(|w| w[0].0 <= w[1].0),
            "bytes-sent should only ever increase"
        );

        let download_progress = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorder = download_progress.clone();
        let mut fetched = Vec::new();
        let mut chunks = 0;
        let found = client
            .get_blob_into(
                &blob_id,
                |chunk| {
                    chunks += 1;
                    fetched.extend_from_slice(chunk);
                    Ok(())
                },
                move |received, total| {
                    recorder.lock().unwrap().push((received, total));
                },
            )
            .await
            .unwrap();
        assert!(found);
        assert_eq!(fetched, payload);
        assert!(chunks > 1, "handed over as it arrived");
        let download_progress = download_progress.lock().unwrap().clone();
        assert_eq!(download_progress.last().unwrap(), &(total, total));
    }

    #[tokio::test]
    async fn plain_new_sends_no_authorization_header_and_a_private_relay_rejects_it() {
        let (base_url, _dir) = spawn_test_relay_private([1u8; 32]).await;
        let client = MailboxClient::new(base_url);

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

    #[tokio::test]
    async fn with_auth_none_behaves_like_new_against_a_public_relay() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::with_auth(base_url, None);

        client.push(&[7u8; 32], b"hello".to_vec()).await.unwrap();
        assert_eq!(client.pull(&[7u8; 32]).await.unwrap(), vec![b"hello".to_vec()]);
    }

    #[tokio::test]
    async fn disabled_fails_every_method_with_no_relay_configured() {
        let client = MailboxClient::disabled();

        assert!(matches!(
            client.push(&[7u8; 32], b"hello".to_vec()).await,
            Err(TransportError::NoRelayConfigured)
        ));
        assert!(matches!(
            client.pull(&[7u8; 32]).await,
            Err(TransportError::NoRelayConfigured)
        ));
        assert!(matches!(
            client.put_blob(b"ciphertext".to_vec()).await,
            Err(TransportError::NoRelayConfigured)
        ));
        assert!(matches!(
            client.get_blob(&[0u8; 32]).await,
            Err(TransportError::NoRelayConfigured)
        ));
    }
}
