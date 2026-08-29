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

use stash_schema::{framing, hex, MailboxToken};

#[derive(Debug)]
pub enum TransportError {
    Http(reqwest::Error),
    /// The relay responded with a non-success status we don't otherwise
    /// special-case (e.g. a 500).
    Server(u16),
    /// A response body couldn't be parsed into the shape we expected
    /// (wrong-length blob id, malformed frame encoding).
    Malformed,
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
            TransportError::Server(status) => write!(f, "relay returned status {status}"),
            TransportError::Malformed => write!(f, "malformed response body"),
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
    base_url: String,
    http: reqwest::Client,
}

impl MailboxClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            http: reqwest::Client::new(),
        }
    }

    /// `BLOB_PUT`: uploads an encrypted attachment, returning its content
    /// address (`BLAKE3(ciphertext)`, same as `stash_storage::BlobStore::put`).
    pub async fn put_blob(&self, ciphertext: Vec<u8>) -> Result<[u8; 32], TransportError> {
        let resp = self
            .http
            .post(format!("{}/blob", self.base_url))
            .body(ciphertext)
            .send()
            .await?;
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
        let url = format!("{}/blob/{}", self.base_url, hex::encode(blob_id));
        let resp = self.http.get(url).send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(Some(resp.bytes().await?.to_vec()))
    }

    /// `BLOB_ACK`: confirms delivery, letting the relay purge the payload
    /// immediately instead of waiting for TTL expiry.
    pub async fn ack_blob(&self, blob_id: &[u8; 32]) -> Result<(), TransportError> {
        let url = format!("{}/blob/{}/ack", self.base_url, hex::encode(blob_id));
        let resp = self.http.post(url).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(())
    }

    /// `LOG_PUSH`: enqueues one opaque payload (in the real protocol, a
    /// serialized+encrypted `WireEnvelope`) into `token`'s mailbox.
    pub async fn push(&self, token: &MailboxToken, payload: Vec<u8>) -> Result<(), TransportError> {
        let url = format!("{}/mailbox/{}", self.base_url, hex::encode(token));
        let resp = self.http.post(url).body(payload).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        Ok(())
    }

    /// `LOG_PULL`: drains everything currently queued for `token`, oldest
    /// first. Draining is destructive server-side — there's no separate ack
    /// step for mailbox messages (unlike blobs).
    pub async fn pull(&self, token: &MailboxToken) -> Result<Vec<Vec<u8>>, TransportError> {
        let url = format!("{}/mailbox/{}", self.base_url, hex::encode(token));
        let resp = self.http.get(url).send().await?;
        if !resp.status().is_success() {
            return Err(TransportError::Server(resp.status().as_u16()));
        }
        let bytes = resp.bytes().await?;
        framing::decode_frames(&bytes).ok_or(TransportError::Malformed)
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
    async fn missing_blob_is_none_not_an_error() {
        let (base_url, _dir) = spawn_test_relay().await;
        let client = MailboxClient::new(base_url);
        assert!(client.get_blob(&[0u8; 32]).await.unwrap().is_none());
    }
}
