//! HTTP client for the blind mailbox relay (technical.md section 7).
//!
//! TLS uses `rustls-tls-webpki-roots`. The plain `rustls` and `default-tls`
//! features need JNI setup on Android before any request can succeed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;

use stash_schema::{MailboxToken, framing, hex};

const PROGRESS_CHUNK_BYTES: usize = 64 * 1024;

/// How long a blob transfer may move zero bytes before failing. There is no
/// whole-request timeout, so this is what stops a dead connection hanging forever.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Upper bound on what a blob download reserves up front
const MAX_PREALLOCATION: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum TransportError {
    Http(reqwest::Error),
    /// Non-success HTTP status.
    Server(u16),
    Malformed,
    Stalled,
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

    /// `BLOB_PUT`. Returns `BLAKE3(ciphertext)`.
    pub async fn put_blob(&self, ciphertext: Vec<u8>) -> Result<[u8; 32], TransportError> {
        self.put_blob_with_progress(ciphertext, |_sent, _total| {}).await
    }

    /// `on_progress(bytes_sent, total_bytes)` counts bytes handed to the
    /// connection, not bytes the relay has received.
    pub async fn put_blob_with_progress(
        &self,
        ciphertext: Vec<u8>,
        on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<[u8; 32], TransportError> {
        let base_url = self.base_url_or_disabled()?;
        let total = ciphertext.len() as u64;
        let sent = Arc::new(AtomicU64::new(0));
        // Updated per chunk sent. The watchdog also covers the wait for the response.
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

    /// `BLOB_GET`. `Ok(None)` if never uploaded, already acked, or expired.
    pub async fn get_blob(&self, blob_id: &[u8; 32]) -> Result<Option<Vec<u8>>, TransportError> {
        self.get_blob_with_progress(blob_id, |_received, _total| {}).await
    }

    /// `on_progress(bytes_received, total_bytes)`. `total_bytes` is 0 if unknown.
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
        // The relay isn't trusted, so its length is only a capped hint.
        let mut buf = Vec::with_capacity(total.min(MAX_PREALLOCATION) as usize);
        let mut stream = resp.bytes_stream();
        // Per-chunk timeout, so only a full stall fails.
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

    /// `BLOB_ACK`: lets the relay purge the blob before its TTL.
    pub async fn ack_blob(&self, blob_id: &[u8; 32]) -> Result<(), TransportError> {
        let url = format!("{}/blob/{}/ack", self.base_url_or_disabled()?, hex::encode(blob_id));
        let resp = self.authorize(self.http.post(url)).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(())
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
    async fn progress_callbacks_reach_the_full_size_on_both_ends() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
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
        assert!(matches!(
            client.ack_blob(&[0u8; 32]).await,
            Err(TransportError::NoRelayConfigured)
        ));
    }
}
