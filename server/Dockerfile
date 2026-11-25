# Builds and runs the standalone relay (`stash-server`), the blind
# mailbox/blob relay described in docs/technical.md. Build from the
# workspace root:
#   docker build -f server/Dockerfile -t stash-relay .
#
# The binary is static (musl, bundled SQLite), so the image holds nothing
# else: no shell, no package manager.

FROM rust:1.90-alpine AS chef
RUN apk add --no-cache musl-dev && cargo install cargo-chef --locked
WORKDIR /workspace

FROM chef AS plan
COPY Cargo.toml Cargo.lock ./
COPY core core
COPY server server
COPY bridge bridge
COPY desktop/tray desktop/tray
COPY tools tools
RUN cargo chef prepare --recipe-path recipe.json

# Dependencies get their own layer, rebuilt only when Cargo.toml/.lock change.
FROM chef AS build
COPY --from=plan /workspace/recipe.json recipe.json
RUN cargo chef cook --release -p stash-server --recipe-path recipe.json
COPY Cargo.toml Cargo.lock ./
COPY core core
COPY server server
COPY bridge bridge
COPY desktop/tray desktop/tray
COPY tools tools
RUN cargo build --release -p stash-server
# Scratch has no mkdir. The fixed uid lets a host bind mount be chowned to a
# known id (`chown 10001:10001 server/data`), see compose.yml.
RUN mkdir -p /rootfs/var/lib/stash-relay/data && chown -R 10001:10001 /rootfs/var/lib/stash-relay

FROM scratch
COPY --from=build /rootfs /
COPY --from=build /workspace/target/release/stash-server /stash-server

USER 10001:10001
WORKDIR /var/lib/stash-relay

ENV STASH_RELAY_DATA_DIR=/var/lib/stash-relay/data
ENV STASH_RELAY_BIND=0.0.0.0:7420

EXPOSE 7420
ENTRYPOINT ["/stash-server"]
