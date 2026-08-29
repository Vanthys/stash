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
# Fixed uid/gid (rather than whatever `useradd --system` happens to pick)
# so a host-side bind mount can be chowned to a stable, known id — see
# compose.yml, which bind-mounts ./data here instead of using a named
# volume. The container never runs as root; the host directory just needs
# to be pre-owned by this same uid/gid (`chown 10001:10001 server/data`).
RUN groupadd --system --gid 10001 stash-relay \
    && useradd --system --uid 10001 --gid 10001 --create-home --home-dir /var/lib/stash-relay stash-relay
COPY --from=build /workspace/target/release/stash-server /usr/local/bin/stash-server

USER stash-relay
WORKDIR /var/lib/stash-relay

ENV STASH_RELAY_DATA_DIR=/var/lib/stash-relay/data
ENV STASH_RELAY_BIND=0.0.0.0:7420

EXPOSE 7420
ENTRYPOINT ["/usr/local/bin/stash-server"]
