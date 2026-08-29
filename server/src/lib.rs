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
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;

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

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/blob", post(put_blob))
        .route("/blob/:blob_id", get(get_blob))
        .route("/blob/:blob_id/ack", post(ack_blob))
        .route("/mailbox/:token", get(pull_mailbox).post(push_mailbox))
        .with_state(state)
}

fn decode_token(hex: &str) -> Option<[u8; 32]> {
    stash_schema::hex::decode(hex)?.try_into().ok()
}

async fn put_blob(State(state): State<AppState>, body: Bytes) -> Response {
    let mut blobs = state.blobs.lock().unwrap();
    match blobs.put(&body) {
        Ok(blob_id) => (StatusCode::OK, blob_id.to_vec()).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn get_blob(State(state): State<AppState>, Path(blob_id_hex): Path<String>) -> Response {
    let Some(blob_id) = decode_token(&blob_id_hex) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let blobs = state.blobs.lock().unwrap();
    match blobs.get(&blob_id) {
        Ok(Some(bytes)) => (StatusCode::OK, bytes).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn ack_blob(State(state): State<AppState>, Path(blob_id_hex): Path<String>) -> Response {
    let Some(blob_id) = decode_token(&blob_id_hex) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut blobs = state.blobs.lock().unwrap();
    match blobs.ack(&blob_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn push_mailbox(
    State(state): State<AppState>,
    Path(token_hex): Path<String>,
    body: Bytes,
) -> Response {
    let Some(token) = decode_token(&token_hex) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    state.mailbox.lock().unwrap().push(token, body.to_vec());
    StatusCode::ACCEPTED.into_response()
}

async fn pull_mailbox(State(state): State<AppState>, Path(token_hex): Path<String>) -> Response {
    let Some(token) = decode_token(&token_hex) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let payloads = state.mailbox.lock().unwrap().pull(&token);
    (StatusCode::OK, stash_schema::framing::encode_frames(&payloads)).into_response()
}
