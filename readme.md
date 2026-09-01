# Stash

A decentralized, end-to-end encrypted personal sync protocol for atomic
items — notes, links, and small files — across your own devices. LAN-direct
sync is an optimization; a blind relay is the always-available fallback.

- **Protocol & architecture**: [docs/technical.md](docs/technical.md)
- **Workspace layout**: [docs/layout.md](docs/layout.md)
- **App**: [app/](app/) (Flutter, via `flutter_rust_bridge`)
- **Relay deployment**: [server/DEPLOY.md](server/DEPLOY.md)
- **Roadmap & known limitations**: [ROADMAP.md](ROADMAP.md)

## Workspace

A Cargo workspace (`core/*` — crypto, schema, CRDT, storage, transport,
engine — plus `bridge/` and `server/`) backing a Flutter app in `app/`.
See the `justfile` for the common tasks: build, test, codegen, run.
