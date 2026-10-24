//! Blind mailbox relay. Untrusted, ephemeral transport only (technical.md section 2).

pub mod blobs;
pub mod mailbox;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use tower_http::trace::TraceLayer;

use tracing::{error, warn};

use blobs::BlobRelay;
use mailbox::MailboxStore;

/// Unacked blobs are purged this long after upload.
pub const BLOB_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const MAILBOX_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone)]
pub struct AppState {
    mailbox: Arc<Mutex<MailboxStore>>,
    blobs: Arc<Mutex<BlobRelay>>,
    /// `None` means a public relay. Otherwise requests need a matching bearer token.
    access_tokens: Option<Arc<HashSet<[u8; 32]>>>,
}

impl AppState {
    pub fn open(blob_dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::open_private(blob_dir, None)
    }

    pub fn open_private(
        blob_dir: impl Into<PathBuf>,
        access_tokens: Option<HashSet<[u8; 32]>>,
    ) -> std::io::Result<Self> {
        Ok(Self {
            mailbox: Arc::new(Mutex::new(MailboxStore::new())),
            blobs: Arc::new(Mutex::new(BlobRelay::open(blob_dir)?)),
            access_tokens: access_tokens.map(Arc::new),
        })
    }

    /// Must be called periodically. Nothing else triggers expiry.
    pub fn sweep_all(&self) -> std::io::Result<()> {
        self.mailbox.lock().unwrap().sweep_expired(MAILBOX_TTL);
        self.blobs.lock().unwrap().sweep_expired(BLOB_TTL)
    }
}

/// Constant time so token checks don't leak a timing side channel.
fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn require_access_token(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let Some(tokens) = &state.access_tokens else {
        return next.run(req).await;
    };

    let presented = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(stash_schema::hex::decode)
        .and_then(|bytes| bytes.try_into().ok());

    match presented {
        Some(token) if tokens.iter().any(|accepted| constant_time_eq(accepted, &token)) => next.run(req).await,
        _ => {
            warn!("rejected request with missing/invalid access token");
            StatusCode::UNAUTHORIZED.into_response()
        }
    }
}

fn fail(context: &str, err: impl std::fmt::Display, status: StatusCode) -> Response {
    error!(error = %err, "{context}");
    status.into_response()
}

/// Reports the relay and protocol versions. Routed after the auth and trace layers,
/// so it needs no token and probes don't flood the log.
async fn health() -> Response {
    let body = format!(
        r#"{{"status":"ok","version":"{}","protocol":{}}}"#,
        env!("CARGO_PKG_VERSION"),
        stash_schema::PROTOCOL_VERSION
    );
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/blob", post(put_blob))
        .route("/blob/:blob_id", get(get_blob))
        .route("/blob/:blob_id/ack", post(ack_blob))
        .route("/mailbox/:token", get(pull_mailbox).post(push_mailbox))
        // Axum's default 2MB cap would reject most attachments.
        // Operators can enforce a limit at their reverse proxy.
        .layer(DefaultBodyLimit::disable())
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

async fn put_blob(State(state): State<AppState>, body: Bytes) -> Response {
    let mut blobs = state.blobs.lock().unwrap();
    match blobs.put(&body) {
        Ok(blob_id) => (StatusCode::OK, blob_id.to_vec()).into_response(),
        Err(e) => fail("put_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn get_blob(State(state): State<AppState>, Path(blob_id_hex): Path<String>) -> Response {
    let blob_id = match decode_token_or_bad_request("get_blob", &blob_id_hex) {
        Ok(id) => id,
        Err(status) => return status.into_response(),
    };
    let blobs = state.blobs.lock().unwrap();
    match blobs.get(&blob_id) {
        Ok(Some(bytes)) => (StatusCode::OK, bytes).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => fail("get_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn ack_blob(State(state): State<AppState>, Path(blob_id_hex): Path<String>) -> Response {
    let blob_id = match decode_token_or_bad_request("ack_blob", &blob_id_hex) {
        Ok(id) => id,
        Err(status) => return status.into_response(),
    };
    let mut blobs = state.blobs.lock().unwrap();
    match blobs.ack(&blob_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail("ack_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn push_mailbox(State(state): State<AppState>, Path(token_hex): Path<String>, body: Bytes) -> Response {
    let token = match decode_token_or_bad_request("push_mailbox", &token_hex) {
        Ok(token) => token,
        Err(status) => return status.into_response(),
    };
    state.mailbox.lock().unwrap().push(token, body.to_vec());
    StatusCode::ACCEPTED.into_response()
}

async fn pull_mailbox(State(state): State<AppState>, Path(token_hex): Path<String>) -> Response {
    let token = match decode_token_or_bad_request("pull_mailbox", &token_hex) {
        Ok(token) => token,
        Err(status) => return status.into_response(),
    };
    let payloads = state.mailbox.lock().unwrap().pull(&token);
    (StatusCode::OK, stash_schema::framing::encode_frames(&payloads)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, header};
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
