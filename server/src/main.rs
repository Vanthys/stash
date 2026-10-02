//! Standalone Cloud Mailbox / Relay daemon binary — see `lib.rs` for the
//! actual router/state; this just wires it to a real socket.

use std::time::Duration;

use stash_server::AppState;
use tracing::{error, info};

/// `stash-server derive-token [passphrase]`: prints the hex token
/// `STASH_RELAY_ACCESS_TOKENS` expects for that passphrase, then exits —
/// doesn't start the relay. The relay itself never sees or handles a
/// passphrase, only this already-derived value (see `main`'s doc comment
/// on `STASH_RELAY_ACCESS_TOKENS`); this is the operator-facing way to get
/// one without writing Rust, since `stash_crypto::derive_relay_token` isn't
/// exposed anywhere else a non-Rust-toolchain operator could reach it.
fn maybe_derive_token() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some("derive-token") {
        return;
    }
    // Without an argument the passphrase is read from stdin, which keeps it
    // out of shell history and the process list.
    let passphrase = match args.get(2) {
        Some(p) => p.clone(),
        None => {
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).is_err() || line.trim().is_empty() {
                eprintln!("usage: stash-server derive-token [passphrase]   (or pipe the passphrase on stdin)");
                std::process::exit(2);
            }
            line
        }
    };
    // Trimmed exactly like the app trims what's typed into its relay fields
    // (`normalizeRelayPassphrase`), so a stray space or newline on either
    // side can't produce mismatched tokens.
    let token = stash_crypto::derive_relay_token(passphrase.trim().as_bytes());
    println!("{}", stash_schema::hex::encode(&token));
    std::process::exit(0);
}

#[tokio::main]
async fn main() {
    maybe_derive_token();

    // `RUST_LOG` controls verbosity (e.g. `RUST_LOG=debug`); defaults to
    // `info` so a plain `docker logs` shows requests/errors without any
    // extra config.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let bind_addr = std::env::var("STASH_RELAY_BIND").unwrap_or_else(|_| "127.0.0.1:7420".to_string());
    let blob_dir = std::env::var("STASH_RELAY_DATA_DIR").unwrap_or_else(|_| "./relay-data".to_string());

    // Comma-separated hex-encoded tokens this relay accepts (see
    // `AppState::open_private`) — unset/empty means public, no auth
    // enforced (today's default behavior). Each entry is typically
    // `stash_crypto::derive_relay_token(passphrase)`'s output; the relay
    // itself never sees or handles the passphrase, only this derived value.
    let access_tokens = match std::env::var("STASH_RELAY_ACCESS_TOKENS") {
        Ok(raw) if !raw.trim().is_empty() => {
            let tokens: Option<std::collections::HashSet<[u8; 32]>> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|hex_token| stash_schema::hex::decode(hex_token)?.try_into().ok())
                .collect();
            // Deliberately doesn't echo `raw`: these are secrets, and the
            // panic message lands in logs.
            Some(tokens.unwrap_or_else(|| {
                panic!("STASH_RELAY_ACCESS_TOKENS: every entry must be 64 hex characters (32 bytes)")
            }))
        }
        _ => None,
    };
    if access_tokens.is_some() {
        info!("stash-server: private relay - access token(s) configured");
    }

    let state = AppState::open_private(&blob_dir, access_tokens).unwrap_or_else(|e| {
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
