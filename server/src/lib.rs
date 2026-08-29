//! Standalone Cloud Mailbox / Relay daemon. Untrusted, ephemeral transport
//! only — see technical.md section 2 and readme.md's trust model. Exposed as
//! a library so it can be driven from a real bound socket (`main.rs`) or
//! exercised directly by a test client without needing a running process.

pub mod blobs;
pub mod mailbox;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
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
}

impl AppState {
    pub fn open(blob_dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        Ok(Self {
            mailbox: Arc::new(Mutex::new(MailboxStore::new())),
            blobs: Arc::new(Mutex::new(BlobRelay::open(blob_dir)?)),
        })
    }

    /// Runs both TTL sweeps once. Call this periodically (`main.rs` does so
    /// on a timer) — nothing else triggers expiry.
    pub fn sweep_all(&self) -> std::io::Result<()> {
        self.mailbox.lock().unwrap().sweep_expired(MAILBOX_TTL);
        self.blobs.lock().unwrap().sweep_expired(BLOB_TTL)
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
