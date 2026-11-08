# Stash

End-to-end encrypted sync for notes, links and files across your own
devices. Devices sync through a relay that only ever sees ciphertext, and a
single device works without one.

**Status:** early and in active use by its author. Storage and wire formats
can still change between versions.

## Features

- Notes in Markdown (with math), links, images, videos, audio, PDFs and other files
- Search, filters and grouping on the dashboard
- Notes are edited in place, with a warning if another device changed them
- Pair a device by scanning a QR code; removing one rotates the group key
- Optional private relay, protected by a passphrase
- Local data is encrypted at rest on desktop

## Platforms

| Platform | Status |
|---|---|
| Linux | Supported |
| Windows | Supported |
| Android | Supported |
| macOS | Planned |
| iOS | Planned |
| Web | Not a target |

## How it works

Each device keeps its own log of items (a CRDT), so edits merge without a
server deciding. Devices exchange signed, encrypted envelopes through a
blind relay: a mailbox kept in memory plus a blob store that drops files
after 7 days. The relay can't read anything it stores. Details are in [docs/technical.md](docs/technical.md); what's missing
or deliberately left out is in [docs/roadmap.md](docs/roadmap.md).

## Run a relay

Every device in a stash uses the same relay. To run your own:

```sh
cd server
mkdir -p data && sudo chown 10001:10001 data
docker compose up -d
```

It listens on `127.0.0.1:7420`; put a reverse proxy with TLS in front of it.
[server/DEPLOY.md](server/DEPLOY.md) covers logging in to the image
registry, making the relay private, and troubleshooting. For local
development, `just run-server` runs it without Docker.

## Development

Prerequisites:

- Rust (stable, edition 2024) and [`just`](https://github.com/casey/just)
- Flutter (stable) with `flutter` and `dart` on your `PATH`
- `flutter_rust_bridge_codegen` **2.13.0**, matching the pinned runtime:
  `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked`
  (codegen also installs `cargo-expand` on first run)
- Linux only: libmpv for video and audio playback (`sudo apt install libmpv-dev`), also
  needed at runtime
- Android only: an Android NDK, `cargo install cargo-ndk`, and
  `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android`

Then:

```sh
just setup   # checks the tools above, flutter pub get, generates FFI bindings
just run     # build and launch the app
just test    # Rust tests (just test-app for Flutter tests, just lint for both linters)
```

The FFI bindings (`bridge/src/frb_generated.rs`, `app/lib/src/rust/`) are
generated and gitignored; `build`/`test`/`run` regenerate them automatically
when missing or when anything in `bridge/src/api/` changed. App code imports
them through `app/lib/src/rust_api.dart`.

Releases: release-please keeps a release PR open on `dev`. Merging it tags
the release and opens the `dev` $->$ `main` PR; see
[docs/technical.md](docs/technical.md) on versioning.

The Rust workspace (`core/*`, `bridge/`, `server/`) backs the Flutter app in
`app/`. See [docs/layout.md](docs/layout.md) for what lives where, and the
`justfile` for all tasks.

## License

[MIT](LICENSE)
