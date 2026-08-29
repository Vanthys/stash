//! Standalone Cloud Mailbox / Relay daemon binary — see `lib.rs` for the
//! actual router/state; this just wires it to a real socket.

use std::time::Duration;

use stash_server::AppState;
use tracing::{error, info};

#[tokio::main]
async fn main() {
    // `RUST_LOG` controls verbosity (e.g. `RUST_LOG=debug`); defaults to
    // `info` so a plain `docker logs` shows requests/errors without any
    // extra config.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let bind_addr = std::env::var("STASH_RELAY_BIND").unwrap_or_else(|_| "127.0.0.1:7420".to_string());
    let blob_dir = std::env::var("STASH_RELAY_DATA_DIR").unwrap_or_else(|_| "./relay-data".to_string());

    let state = AppState::open(&blob_dir).unwrap_or_else(|e| {
        error!(blob_dir, error = %e, "failed to open blob relay data directory");
        panic!("failed to open blob relay data directory {blob_dir}: {e}");
    });

    // Periodic TTL sweep — nothing else expires blobs/mailbox entries.
    let sweep_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            if let Err(e) = sweep_state.sweep_all() {
                error!(error = %e, "TTL sweep failed");
            }
        }
    });

    let router = stash_server::build_router(state);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await.unwrap_or_else(|e| {
        error!(bind_addr, error = %e, "failed to bind");
        panic!("failed to bind {bind_addr}: {e}");
    });
    info!(bind_addr, "stash-server: listening");
    axum::serve(listener, router).await.expect("server error");
}
