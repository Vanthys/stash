//! Relay daemon binary.

use std::time::Duration;

use stash_server::{AppState, RelayConfig};
use tracing::{error, info};

/// `stash-server derive-token [passphrase]`: prints the hex token for
/// `STASH_RELAY_ACCESS_TOKENS` and exits.
fn maybe_derive_token() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some("derive-token") {
        return;
    }
    // Reading from stdin keeps the passphrase out of shell history and the process list.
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
    // Must match the app's `normalizeRelayPassphrase` trimming.
    let token = stash_crypto::derive_relay_token(passphrase.trim().as_bytes());
    println!("{}", stash_schema::hex::encode(&token));
    std::process::exit(0);
}

fn print_banner() {
    let disabled = std::env::var("STASH_RELAY_BANNER")
        .is_ok_and(|v| matches!(v.trim().to_lowercase().as_str(), "0" | "false" | "no" | "off"));
    if disabled {
        return;
    }
    println!(
        r"
  ██▀██ ▀██▀ ██▀██ ██▀██ ██ ██
  ██▄▄▄  ██  ██▄██ ██▄▄▄ ██▄██
  ▄▄ █▓  █▓░ █▓░█▓ ▄▄ █▓ █▓░█▓
  ▀▀▀▀▀  ▀▀  ▀▀ ▀▀ ▀▀▀▀▀ ▀▀ ▀▀

  relay {} | protocol {}
",
        env!("CARGO_PKG_VERSION"),
        stash_schema::PROTOCOL_VERSION
    );
}

#[tokio::main]
async fn main() {
    maybe_derive_token();
    print_banner();

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    info!(
        version = env!("CARGO_PKG_VERSION"),
        protocol = stash_schema::PROTOCOL_VERSION,
        "stash-server: starting"
    );

    let bind_addr = std::env::var("STASH_RELAY_BIND").unwrap_or_else(|_| "127.0.0.1:7420".to_string());
    let blob_dir = std::env::var("STASH_RELAY_DATA_DIR").unwrap_or_else(|_| "./relay-data".to_string());

    // Comma-separated hex tokens. Unset or empty means a public relay.
    let access_tokens = match std::env::var("STASH_RELAY_ACCESS_TOKENS") {
        Ok(raw) if !raw.trim().is_empty() => {
            let tokens: Option<std::collections::HashSet<[u8; 32]>> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|hex_token| stash_schema::hex::decode(hex_token)?.try_into().ok())
                .collect();
            // Don't echo `raw`: the tokens are secrets and this lands in logs.
            Some(tokens.unwrap_or_else(|| {
                panic!("STASH_RELAY_ACCESS_TOKENS: every entry must be 64 hex characters (32 bytes)")
            }))
        }
        _ => None,
    };
    if access_tokens.is_some() {
        info!("stash-server: private relay - access token(s) configured");
    }

    let config = RelayConfig::from_env().unwrap_or_else(|e| panic!("{e}"));
    info!(
        mailbox_retention_secs = config.mailbox_retention.as_secs(),
        blob_retention_secs = config.blob_retention.as_secs(),
        persist_mailboxes = config.persist_mailboxes,
        max_blob_bytes = config.max_blob_bytes,
        max_message_bytes = config.max_message_bytes,
        max_mailbox_messages = config.max_mailbox_messages,
        "stash-server: settings"
    );

    let state = AppState::open_with(&blob_dir, access_tokens, config).unwrap_or_else(|e| {
        error!(blob_dir, error = %e, "failed to open the relay data directory");
        panic!("failed to open the relay data directory {blob_dir}: {e}");
    });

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
