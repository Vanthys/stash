# Stash

A decentralized, end-to-end encrypted personal sync protocol for atomic
items — notes, links, and small files — across your own devices. LAN-direct
sync is an optimization; a blind relay is the always-available fallback.

- **Protocol & architecture**: [docs/technical.md](docs/technical.md)
- **Workspace layout**: [docs/layout.md](docs/layout.md)
- **App**: [app/](app/) (Flutter, via `flutter_rust_bridge`)
- **Relay deployment**: [server/DEPLOY.md](server/DEPLOY.md)
- **Roadmap & known limitations**: [docs/roadmap.md](docs/roadmap.md)

## Getting started

Prerequisites:

- Rust (stable, edition 2024) and [`just`](https://github.com/casey/just)
- Flutter (stable) with `flutter` and `dart` on your `PATH`
- `flutter_rust_bridge_codegen` **2.13.0**, matching the pinned runtime:
  `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked`
  (codegen also installs `cargo-expand` on first run)
- Android only: an Android NDK, `cargo install cargo-ndk`, and
  `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android`

Then:

```sh
just setup   # checks the tools above, flutter pub get, generates FFI bindings
just run     # build and launch the app
just test    # Rust tests (just test-app for Flutter tests, just lint for both linters)
```

The FFI bindings (`bridge/src/frb_generated.rs`, `app/lib/src/rust/*.dart`)
are generated and gitignored; `build`/`test`/`run` regenerate them
automatically when missing or when `bridge/src/api.rs` changed.

To sync between devices you need a relay: run your own (`just run-server`
locally, or see [server/DEPLOY.md](server/DEPLOY.md)). Every device in a
stash uses the same relay URL and passphrase; a joining device picks them up
from the pairing code.

## Workspace

A Cargo workspace (`core/*` — crypto, schema, CRDT, storage, transport,
engine — plus `bridge/` and `server/`) backing a Flutter app in `app/`.
See the `justfile` for the common tasks: build, test, codegen, run.
