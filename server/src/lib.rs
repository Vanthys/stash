//! Blind mailbox relay. Untrusted, ephemeral transport only (technical.md section 2).

pub mod blobs;
pub mod config;
pub mod mailbox;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use std::io::Write;
use tokio::io::AsyncReadExt;
use tower_http::trace::TraceLayer;

use tracing::{error, warn};

use blobs::BlobRelay;
pub use config::RelayConfig;
use mailbox::MailboxStore;

/// How much of a blob is read from disk at a time when sending it.
const BLOB_CHUNK: usize = 64 * 1024;

/// Inside the data directory, next to the blob shards.
const MAILBOX_DIR: &str = "mailboxes";

/// Mailboxes one `/pull` may drain: a device pulls one per other member.
const MAX_PULL_TOKENS: usize = 1024;

#[derive(Clone)]
pub struct AppState {
    mailbox: Arc<Mutex<MailboxStore>>,
    blobs: Arc<Mutex<BlobRelay>>,
    /// `None` means a public relay. Otherwise requests need a matching bearer token.
    access_tokens: Option<Arc<HashSet<[u8; 32]>>>,
    config: Arc<RelayConfig>,
}

impl AppState {
    pub fn open(blob_dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::open_private(blob_dir, None)
    }

    pub fn open_private(
        blob_dir: impl Into<PathBuf>,
        access_tokens: Option<HashSet<[u8; 32]>>,
    ) -> std::io::Result<Self> {
        Self::open_with(blob_dir, access_tokens, RelayConfig::default())
    }

    pub fn open_with(
        data_dir: impl Into<PathBuf>,
        access_tokens: Option<HashSet<[u8; 32]>>,
        config: RelayConfig,
    ) -> std::io::Result<Self> {
        let data_dir = data_dir.into();
        let mailbox = if config.persist_mailboxes {
            MailboxStore::persistent(data_dir.join(MAILBOX_DIR), config.max_mailbox_messages)?
        } else {
            MailboxStore::in_memory(config.max_mailbox_messages)
        };
        Ok(Self {
            mailbox: Arc::new(Mutex::new(mailbox)),
            blobs: Arc::new(Mutex::new(BlobRelay::open(data_dir)?)),
            access_tokens: access_tokens.map(Arc::new),
            config: Arc::new(config),
        })
    }

    /// Must be called periodically. Nothing else triggers expiry.
    pub fn sweep_all(&self) -> std::io::Result<()> {
        self.mailbox
            .lock()
            .unwrap()
            .sweep_expired(self.config.mailbox_retention);
        self.blobs.lock().unwrap().sweep_expired(self.config.blob_retention)
    }
}

/// Constant time so token checks don't leak a timing side channel.
fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The bearer token a request presents, if it's well-formed.
fn presented_token(headers: &HeaderMap) -> Option<[u8; 32]> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(stash_schema::hex::decode)
        .and_then(|bytes| bytes.try_into().ok())
}

/// Whether this relay takes `presented`: any request on a public relay, a
/// matching token on a private one.
fn accepts(state: &AppState, presented: Option<[u8; 32]>) -> bool {
    match &state.access_tokens {
        None => true,
        Some(tokens) => presented.is_some_and(|token| tokens.iter().any(|accepted| constant_time_eq(accepted, &token))),
    }
}

async fn require_access_token(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if accepts(&state, presented_token(req.headers())) {
        next.run(req).await
    } else {
        warn!("rejected request with missing/invalid access token");
        StatusCode::UNAUTHORIZED.into_response()
    }
}

fn fail(context: &str, err: impl std::fmt::Display, status: StatusCode) -> Response {
    error!(error = %err, "{context}");
    status.into_response()
}

/// Reports the relay and protocol versions, the relay's settings and whether it
/// needs a passphrase. Given a token, also whether the relay takes it, so the
/// app can check a passphrase before using it. Routed after the auth and trace
/// layers, so it needs no token and probes don't flood the log.
async fn health(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let access = match headers.contains_key(header::AUTHORIZATION) {
        true => format!(r#","access":{}"#, accepts(&state, presented_token(&headers))),
        false => String::new(),
    };
    let body = format!(
        r#"{{"status":"ok","version":"{}","protocol":{},"private":{}{access},{}}}"#,
        env!("CARGO_PKG_VERSION"),
        stash_schema::PROTOCOL_VERSION,
        state.access_tokens.is_some(),
        state.config.json_members()
    );
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        // Larger bodies are refused with 413.
        // Streamed, so `put_blob` enforces the limit itself.
        .route("/blob", post(put_blob).layer(DefaultBodyLimit::disable()))
        .route("/blob/{blob_id}", get(get_blob).head(has_blob))
        .route(
            "/pull",
            post(pull_mailboxes).layer(DefaultBodyLimit::max(MAX_PULL_TOKENS * 32)),
        )
        .route(
            "/mailbox/{token}",
            get(pull_mailbox)
                .post(push_mailbox)
                .layer(DefaultBodyLimit::max(state.config.max_message_bytes)),
        )
        .layer(middleware::from_fn_with_state(state.clone(), require_access_token))
        .layer(TraceLayer::new_for_http())
        .route("/health", get(health))
        .with_state(state)
}

fn decode_token(hex: &str) -> Option<[u8; 32]> {
    stash_schema::hex::decode(hex)?.try_into().ok()
}

fn decode_token_or_bad_request(context: &str, hex: &str) -> Result<[u8; 32], StatusCode> {
    decode_token(hex).ok_or_else(|| {
        warn!(hex, "{context}: malformed hex path segment");
        StatusCode::BAD_REQUEST
    })
}

/// Streams the upload to disk, so a large blob isn't held in memory. Over
/// `max_blob_bytes` it's refused with 413: up front if the request says its
/// length, else once it gets there.
async fn put_blob(State(state): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    let limit = state.config.max_blob_bytes as u64;
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|len| len > limit) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let writer = state.blobs.lock().unwrap().writer();
    let mut writer = match writer {
        Ok(writer) => writer,
        Err(e) => return fail("put_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    };
    let mut received = 0u64;
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(e) => {
                warn!(error = %e, "put_blob: the upload broke off");
                return StatusCode::BAD_REQUEST.into_response();
            }
        };
        received += chunk.len() as u64;
        if received > limit {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        if let Err(e) = writer.write_all(&chunk) {
            return fail("put_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
    match writer.finish() {
        Ok(blob_id) => {
            state.blobs.lock().unwrap().uploaded(blob_id);
            (StatusCode::OK, blob_id.to_vec()).into_response()
        }
        Err(e) => fail("put_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Streams the blob from disk.
async fn get_blob(State(state): State<AppState>, Path(blob_id_hex): Path<String>) -> Response {
    let blob_id = match decode_token_or_bad_request("get_blob", &blob_id_hex) {
        Ok(id) => id,
        Err(status) => return status.into_response(),
    };
    let found = state.blobs.lock().unwrap().reader(&blob_id);
    let (file, len) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(e) => return fail("get_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    };
    let chunks = futures_util::stream::unfold(Some(tokio::fs::File::from_std(file)), |file| async move {
        let mut file = file?;
        let mut buf = vec![0u8; BLOB_CHUNK];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(Bytes::from(buf)), Some(file)))
            }
            Err(e) => Some((Err(e), None)),
        }
    });
    (
        StatusCode::OK,
        [(header::CONTENT_LENGTH, len.to_string())],
        Body::from_stream(chunks),
    )
        .into_response()
}

/// Whether the blob is here, without sending it.
async fn has_blob(State(state): State<AppState>, Path(blob_id_hex): Path<String>) -> Response {
    let blob_id = match decode_token_or_bad_request("has_blob", &blob_id_hex) {
        Ok(id) => id,
        Err(status) => return status.into_response(),
    };
    if state.blobs.lock().unwrap().contains(&blob_id) {
        StatusCode::OK.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn push_mailbox(State(state): State<AppState>, Path(token_hex): Path<String>, body: Bytes) -> Response {
    let token = match decode_token_or_bad_request("push_mailbox", &token_hex) {
        Ok(token) => token,
        Err(status) => return status.into_response(),
    };
    match state.mailbox.lock().unwrap().push(token, body.to_vec()) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => fail("push_mailbox failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn pull_mailbox(State(state): State<AppState>, Path(token_hex): Path<String>) -> Response {
    let token = match decode_token_or_bad_request("pull_mailbox", &token_hex) {
        Ok(token) => token,
        Err(status) => return status.into_response(),
    };
    let payloads = state.mailbox.lock().unwrap().pull(&token);
    (StatusCode::OK, stash_schema::framing::encode_frames(&payloads)).into_response()
}

/// Drains several mailboxes at once. The body is their tokens, 32 bytes each;
/// the answer is one frame per token, in order, each the framed payloads.
async fn pull_mailboxes(State(state): State<AppState>, body: Bytes) -> Response {
    if !body.len().is_multiple_of(32) || body.len() / 32 > MAX_PULL_TOKENS {
        warn!(len = body.len(), "pull_mailboxes: malformed token list");
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut mailbox = state.mailbox.lock().unwrap();
    let per_token: Vec<Vec<u8>> = body
        .as_chunks::<32>()
        .0
        .iter()
        .map(|token| stash_schema::framing::encode_frames(&mailbox.pull(token)))
        .collect();
    (StatusCode::OK, stash_schema::framing::encode_frames(&per_token)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, header};
    use std::time::Duration;
    use tower::ServiceExt;

    fn state_open() -> AppState {
        AppState::open(tempfile::tempdir().unwrap().keep()).unwrap()
    }

    fn state_private(accepted: [u8; 32]) -> AppState {
        AppState::open_private(tempfile::tempdir().unwrap().keep(), Some(HashSet::from([accepted]))).unwrap()
    }

    fn mailbox_path() -> String {
        format!("/mailbox/{}", stash_schema::hex::encode(&[0u8; 32]))
    }

    async fn get(router: Router, path: &str, bearer: Option<[u8; 32]>) -> StatusCode {
        let mut req = Request::builder().uri(path);
        if let Some(token) = bearer {
            req = req.header(
                header::AUTHORIZATION,
                format!("Bearer {}", stash_schema::hex::encode(&token)),
            );
        }
        let resp = router.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        resp.status()
    }

    #[tokio::test]
    async fn a_public_relay_serves_requests_with_no_authorization_header_at_all() {
        let router = build_router(state_open());
        assert_eq!(get(router, &mailbox_path(), None).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_private_relay_rejects_a_request_with_no_authorization_header() {
        let router = build_router(state_private([1u8; 32]));
        assert_eq!(get(router, &mailbox_path(), None).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_private_relay_rejects_the_wrong_token() {
        let router = build_router(state_private([1u8; 32]));
        let status = get(router, &mailbox_path(), Some([2u8; 32])).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_private_relay_accepts_the_configured_token() {
        let router = build_router(state_private([1u8; 32]));
        let status = get(router, &mailbox_path(), Some([1u8; 32])).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn health_reports_both_versions_without_a_token_on_a_private_relay() {
        let router = build_router(state_private([1u8; 32]));
        let resp = router
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            body.contains(&format!("\"version\":\"{}\"", env!("CARGO_PKG_VERSION"))),
            "{body}"
        );
        assert!(
            body.contains(&format!("\"protocol\":{}", stash_schema::PROTOCOL_VERSION)),
            "{body}"
        );
    }

    fn state_with(dir: &std::path::Path, config: RelayConfig) -> AppState {
        AppState::open_with(dir, None, config).unwrap()
    }

    async fn post(router: &Router, path: &str, body: Vec<u8>) -> StatusCode {
        let req = Request::builder().method("POST").uri(path);
        let resp = router
            .clone()
            .oneshot(req.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        resp.status()
    }

    async fn body_of(router: &Router, path: &str) -> Vec<u8> {
        let resp = router
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }

    async fn pulled(router: &Router) -> Vec<Vec<u8>> {
        stash_schema::framing::decode_frames(&body_of(router, &mailbox_path()).await).unwrap()
    }

    #[tokio::test]
    async fn one_pull_drains_several_mailboxes_in_order() {
        let router = build_router(state_open());
        let (a, b, empty) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        for (token, payload) in [(a, b"a1"), (b, b"b1"), (a, b"a2")] {
            let path = format!("/mailbox/{}", stash_schema::hex::encode(&token));
            assert_eq!(post(&router, &path, payload.to_vec()).await, StatusCode::ACCEPTED);
        }

        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/pull")
                    .body(Body::from([a, empty, b].concat()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let per_token: Vec<Vec<Vec<u8>>> = stash_schema::framing::decode_frames(&body)
            .unwrap()
            .iter()
            .map(|frames| stash_schema::framing::decode_frames(frames).unwrap())
            .collect();
        assert_eq!(
            per_token,
            vec![vec![b"a1".to_vec(), b"a2".to_vec()], vec![], vec![b"b1".to_vec()]]
        );
        let again = body_of(&router, &format!("/mailbox/{}", stash_schema::hex::encode(&a))).await;
        assert!(
            stash_schema::framing::decode_frames(&again).unwrap().is_empty(),
            "drained"
        );
    }

    #[tokio::test]
    async fn a_pull_with_a_partial_token_is_refused() {
        let router = build_router(state_open());
        assert_eq!(post(&router, "/pull", vec![0u8; 33]).await, StatusCode::BAD_REQUEST);
    }

    async fn health_with(router: &Router, bearer: Option<&str>) -> String {
        let mut req = Request::builder().uri("/health");
        if let Some(value) = bearer {
            req = req.header(header::AUTHORIZATION, value);
        }
        let resp = router.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn health_says_whether_the_relay_is_private() {
        assert!(
            health_with(&build_router(state_open()), None)
                .await
                .contains(r#""private":false"#)
        );
        assert!(
            health_with(&build_router(state_private([1u8; 32])), None)
                .await
                .contains(r#""private":true"#)
        );
    }

    #[tokio::test]
    async fn health_reports_access_only_when_a_token_is_presented() {
        let router = build_router(state_private([1u8; 32]));
        assert!(!health_with(&router, None).await.contains("access"));
        let right = format!("Bearer {}", stash_schema::hex::encode(&[1u8; 32]));
        let wrong = format!("Bearer {}", stash_schema::hex::encode(&[2u8; 32]));
        assert!(health_with(&router, Some(&right)).await.contains(r#""access":true"#));
        assert!(health_with(&router, Some(&wrong)).await.contains(r#""access":false"#));
        assert!(
            health_with(&router, Some("Bearer nothex"))
                .await
                .contains(r#""access":false"#)
        );
    }

    #[tokio::test]
    async fn a_public_relay_takes_any_token() {
        let router = build_router(state_open());
        let token = format!("Bearer {}", stash_schema::hex::encode(&[2u8; 32]));
        assert!(health_with(&router, Some(&token)).await.contains(r#""access":true"#));
    }

    #[tokio::test]
    async fn health_reports_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let config = RelayConfig {
            mailbox_retention: Duration::from_secs(3600),
            blob_retention: Duration::from_secs(7200),
            persist_mailboxes: true,
            max_blob_bytes: 5000,
            max_message_bytes: 400,
            max_mailbox_messages: 32,
        };
        let router = build_router(state_with(dir.path(), config));
        let body = String::from_utf8(body_of(&router, "/health").await).unwrap();
        for member in [
            r#""mailbox_retention_secs":3600"#,
            r#""blob_retention_secs":7200"#,
            r#""mailbox_persistent":true"#,
            r#""max_blob_bytes":5000"#,
            r#""max_message_bytes":400"#,
            r#""max_mailbox_messages":32"#,
        ] {
            assert!(body.contains(member), "{member} missing from {body}");
        }
    }

    #[tokio::test]
    async fn oversized_blobs_and_messages_are_refused_with_413() {
        let dir = tempfile::tempdir().unwrap();
        let config = RelayConfig {
            max_blob_bytes: 2000,
            max_message_bytes: 100,
            ..RelayConfig::default()
        };
        let router = build_router(state_with(dir.path(), config));

        assert_eq!(post(&router, "/blob", vec![0; 2000]).await, StatusCode::OK);
        assert_eq!(
            post(&router, "/blob", vec![0; 2001]).await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        // Each route has its own limit: a message may not be as big as a blob.
        assert_eq!(post(&router, &mailbox_path(), vec![0; 100]).await, StatusCode::ACCEPTED);
        assert_eq!(
            post(&router, &mailbox_path(), vec![0; 101]).await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        // The refused message was not queued.
        assert_eq!(pulled(&router).await, vec![vec![0u8; 100]]);
    }

    #[tokio::test]
    async fn a_persisting_relay_keeps_its_mailboxes_across_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let config = RelayConfig {
            persist_mailboxes: true,
            ..RelayConfig::default()
        };
        let router = build_router(state_with(dir.path(), config.clone()));
        assert_eq!(post(&router, "/blob", b"ciphertext".to_vec()).await, StatusCode::OK);
        for message in [b"first".to_vec(), b"second".to_vec()] {
            assert_eq!(post(&router, &mailbox_path(), message).await, StatusCode::ACCEPTED);
        }
        drop(router);

        // The mailbox directory shares the data directory with the blob store.
        let restarted = state_with(dir.path(), config);
        restarted.sweep_all().unwrap();
        let router = build_router(restarted);
        assert_eq!(pulled(&router).await, vec![b"first".to_vec(), b"second".to_vec()]);
    }

    #[tokio::test]
    async fn a_relay_that_does_not_persist_starts_with_empty_mailboxes() {
        let dir = tempfile::tempdir().unwrap();
        let router = build_router(state_with(dir.path(), RelayConfig::default()));
        assert_eq!(
            post(&router, &mailbox_path(), b"gone".to_vec()).await,
            StatusCode::ACCEPTED
        );
        drop(router);

        let router = build_router(state_with(dir.path(), RelayConfig::default()));
        assert!(pulled(&router).await.is_empty());
    }

    #[tokio::test]
    async fn a_relay_configured_with_multiple_tokens_accepts_any_of_them() {
        let router = build_router(
            AppState::open_private(
                tempfile::tempdir().unwrap().keep(),
                Some(HashSet::from([[1u8; 32], [2u8; 32]])),
            )
            .unwrap(),
        );
        let status = get(router, &mailbox_path(), Some([2u8; 32])).await;
        assert_eq!(status, StatusCode::OK);
    }
}
