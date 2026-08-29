# Builds and runs the standalone relay (`stash-server`) — the always-on,
# blind mailbox/blob relay described in docs/technical.md. Build from the
# workspace root:
#   docker build -f server/Dockerfile -t stash-relay .

# --- Build stage ---
FROM rust:1.90-slim-bookworm AS build
WORKDIR /workspace

# Layer the dependency graph before the source so `docker build` only
# re-fetches/re-compiles crates.io deps when Cargo.toml/.lock change.
COPY Cargo.toml Cargo.lock ./
COPY core core
COPY server server
COPY bridge bridge

RUN cargo build --release -p stash-server

# --- Runtime stage ---
FROM debian:bookworm-slim AS runtime
RUN useradd --system --create-home --home-dir /var/lib/stash-relay stash-relay
COPY --from=build /workspace/target/release/stash-server /usr/local/bin/stash-server

USER stash-relay
WORKDIR /var/lib/stash-relay

# Blob storage (TTL-swept, see BLOB_TTL in server/src/lib.rs) — mount a
# volume here so uploads survive a container restart within their 7-day TTL.
ENV STASH_RELAY_DATA_DIR=/var/lib/stash-relay/data
ENV STASH_RELAY_BIND=0.0.0.0:7420
VOLUME ["/var/lib/stash-relay/data"]

EXPOSE 7420
ENTRYPOINT ["/usr/local/bin/stash-server"]
