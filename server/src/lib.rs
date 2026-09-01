//! Standalone Cloud Mailbox / Relay daemon. Untrusted, ephemeral transport
//! only — see technical.md section 2 and readme.md's trust model. Exposed as
//! a library so it can be driven from a real bound socket (`main.rs`) or
//! exercised directly by a test client without needing a running process.

pub mod blobs;
pub mod mailbox;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use tower_http::trace::TraceLayer;

use tracing::{error, warn};

use blobs::BlobRelay;
use mailbox::MailboxStore;

/// Blobs are purged this long after upload if never ACKed (technical.md
/// sections 4/7: "TTL: 7d").
pub const BLOB_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Mailbox entries are purged this long after being queued — "the relay only
/// holds recent sync queues" (technical.md section 8).
pub const MAILBOX_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone)]
pub struct AppState {
    mailbox: Arc<Mutex<MailboxStore>>,
    blobs: Arc<Mutex<BlobRelay>>,
    /// `None` (the default via `open`): a public, unauthenticated relay —
    /// today's behavior, unchanged. `Some`: only requests carrying
    /// `Authorization: Bearer <hex>` matching one of these tokens are
    /// served — everything else gets `401`. See `docs/roadmap.md`'s
    /// "Relay choice" item and `stash_crypto::derive_relay_token` for where
    /// a token comes from; this crate only ever compares opaque bytes, it
    /// has no notion of passphrases.
    access_tokens: Option<Arc<HashSet<[u8; 32]>>>,
}

impl AppState {
    pub fn open(blob_dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::open_private(blob_dir, None)
    }

    /// Like `open`, but requires every request to authenticate against one
    /// of `access_tokens` — `None` (same as `open`) leaves the relay public.
    pub fn open_private(blob_dir: impl Into<PathBuf>, access_tokens: Option<HashSet<[u8; 32]>>) -> std::io::Result<Self> {
        Ok(Self {
            mailbox: Arc::new(Mutex::new(MailboxStore::new())),
            blobs: Arc::new(Mutex::new(BlobRelay::open(blob_dir)?)),
            access_tokens: access_tokens.map(Arc::new),
        })
    }

    /// Runs both TTL sweeps once. Call this periodically (`main.rs` does so
    /// on a timer) — nothing else triggers expiry.
    pub fn sweep_all(&self) -> std::io::Result<()> {
        self.mailbox.lock().unwrap().sweep_expired(MAILBOX_TTL);
        self.blobs.lock().unwrap().sweep_expired(BLOB_TTL)
    }
}

/// Constant-time byte comparison — an `access_tokens` check must not let a
/// timing difference between "first byte already wrong" and "matched 31 of
/// 32 bytes" leak anything to a network attacker trying to guess a token.
fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Rejects any request that doesn't carry a matching `Authorization: Bearer
/// <hex>` header, when `state.access_tokens` is configured. A no-op (every
/// request passes straight through) when it isn't — a public relay pays
/// nothing extra for this layer existing.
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

/// Logs `err` at `error!` with `context`, then converts it into the given
/// status code — every fallible handler below funnels through this instead
/// of silently swallowing the underlying `io::Error`.
fn fail(context: &str, err: impl std::fmt::Display, status: StatusCode) -> Response {
    error!(error = %err, "{context}");
    status.into_response()
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/blob", post(put_blob))
        .route("/blob/:blob_id", get(get_blob))
        .route("/blob/:blob_id/ack", post(ack_blob))
        .route("/mailbox/:token", get(pull_mailbox).post(push_mailbox))
        // Axum applies a 2MB request body cap to every `Bytes`-extracting
        // handler by default — silently rejecting (413) anything bigger,
        // which is most attachments this relay exists to hold. This is a
        // blind relay by design (see the module doc); it has no business
        // enforcing a size policy of its own, so this is a deliberate
        // "no limit here", not an oversight. An operator who wants a hard
        // cap can add one at their reverse proxy instead.
        .layer(DefaultBodyLimit::disable())
        // Checked before anything else (outermost `.layer` runs first) —
        // an unauthenticated request against a private relay never reaches
        // a handler at all. No-op when `state.access_tokens` is `None`.
        .layer(middleware::from_fn_with_state(state.clone(), require_access_token))
        // Per-request access log (method, path, status, latency) at `info`/
        // `error` — independent of the handler-level error logging below,
        // which adds *why* a request failed.
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

fn decode_token(hex: &str) -> Option<[u8; 32]> {
    stash_schema::hex::decode(hex)?.try_into().ok()
}

/// Decodes a hex path segment or logs+responds `400` — every handler below
/// that takes a token/blob-id path param starts with this instead of
/// silently discarding *why* a malformed one was rejected.
fn decode_token_or_bad_request(context: &str, hex: &str) -> Result<[u8; 32], Response> {
    decode_token(hex).ok_or_else(|| {
        warn!(hex, "{context}: malformed hex path segment");
        StatusCode::BAD_REQUEST.into_response()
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
        Err(resp) => return resp,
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
        Err(resp) => return resp,
    };
    let mut blobs = state.blobs.lock().unwrap();
    match blobs.ack(&blob_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail("ack_blob failed", e, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn push_mailbox(
    State(state): State<AppState>,
    Path(token_hex): Path<String>,
    body: Bytes,
) -> Response {
    let token = match decode_token_or_bad_request("push_mailbox", &token_hex) {
        Ok(token) => token,
        Err(resp) => return resp,
    };
    state.mailbox.lock().unwrap().push(token, body.to_vec());
    StatusCode::ACCEPTED.into_response()
}

async fn pull_mailbox(State(state): State<AppState>, Path(token_hex): Path<String>) -> Response {
    let token = match decode_token_or_bad_request("pull_mailbox", &token_hex) {
        Ok(token) => token,
        Err(resp) => return resp,
    };
    let payloads = state.mailbox.lock().unwrap().pull(&token);
    (StatusCode::OK, stash_schema::framing::encode_frames(&payloads)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request};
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
            req = req.header(header::AUTHORIZATION, format!("Bearer {}", stash_schema::hex::encode(&token)));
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
    async fn a_relay_configured_with_multiple_tokens_accepts_any_of_them() {
        let router = build_router(
            AppState::open_private(tempfile::tempdir().unwrap().keep(), Some(HashSet::from([[1u8; 32], [2u8; 32]])))
                .unwrap(),
        );
        let status = get(router, &mailbox_path(), Some([2u8; 32])).await;
        assert_eq!(status, StatusCode::OK);
    }

    // The real-passphrase, real-`derive_relay_token`, real-network proof
    // that this middleware composes correctly with the actual production
    // KDF lives in `bridge/src/api_tests.rs`
    // (`item_add_against_a_private_relay_syncs_with_the_right_passphrase`)
    // instead of here — that test goes through the full user-facing API,
    // making it the more complete version of the same proof, so it isn't
    // duplicated here at the extra ~hundred-ms-per-call `derive_relay_token`
    // cost. Everything above uses raw byte tokens instead, which is enough
    // to prove this middleware's own accept/reject logic.
}
