//! Standalone Cloud Mailbox / Relay daemon binary — see `lib.rs` for the
//! actual router/state; this just wires it to a real socket.

use std::time::Duration;

use stash_server::AppState;

#[tokio::main]
async fn main() {
    let bind_addr = std::env::var("STASH_RELAY_BIND").unwrap_or_else(|_| "127.0.0.1:7420".to_string());
    let blob_dir = std::env::var("STASH_RELAY_DATA_DIR").unwrap_or_else(|_| "./relay-data".to_string());

    let state = AppState::open(blob_dir).expect("failed to open blob relay data directory");

    // Periodic TTL sweep — nothing else expires blobs/mailbox entries.
    let sweep_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            if let Err(e) = sweep_state.sweep_all() {
                eprintln!("stash-server: TTL sweep failed: {e}");
            }
        }
    });

    let router = stash_server::build_router(state);
    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {bind_addr}: {e}"));
    println!("stash-server: listening on {bind_addr}");
    axum::serve(listener, router).await.expect("server error");
}
