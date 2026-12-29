stash/
├── Cargo.toml                       # Single workspace manifest: members = ["core/*", "desktop/*", "bridge", "server"]
├── Cargo.lock
├── flutter_rust_bridge.yaml         # Config for codegen between engine & app
├── justfile                         # Task runner (build, test, codegen, run)
│
├── core/                            # Plain grouping folder (no manifest) — pure domain logic & protocols
│   ├── crypto/                      # stash-crypto (ChaCha20, Ed25519, HMAC tokens)
│   ├── schema/                      # stash-schema (Protobuf/Wire frames)
│   ├── crdt/                        # stash-crdt (OR-Set item log, HLC, epoch rotation)
│   │   └── src/
│   │       ├── items.rs             # ItemLog: OR-Set + LWW field resolution, tombstones
│   │       ├── hlc.rs                # Hybrid Logical Clock — clock-skew-safe modified_at
│   │       ├── rotation.rs           # MembershipSet + epoch key rotation (technical.md §9)
│   │       ├── envelope.rs           # Seals/opens WireEnvelope frames using EpochState
│   │       ├── pairing.rs            # PAIR_REQUEST/PAIR_RESPONSE bootstrap (technical.md §7)
│   │       └── control.rs            # Stable control-channel (technical.md §9.6)
│   ├── search/                      # stash-search (in-memory inverted index, item kinds, filter/sort/group queries)
│   │   └── src/
│   │       ├── index.rs             # SearchIndex: prefix-matched postings + query evaluation
│   │       ├── query.rs             # Query/SortOrder/GroupBy, local-time date buckets
│   │       ├── kind.rs              # ItemKind + classify (the app reads ItemView.kind)
│   │       └── tokenize.rs          # Lowercase/diacritic-folding tokenizer
│   ├── storage/                     # stash-storage (SQLite metadata + local blob disk store)
│   ├── transport/                   # stash-transport (relay HTTP client via reqwest, direct TCP framing; no mDNS yet)
│   ├── engine/                      # stash-engine (state machine, sync functions, background loop)
│   │   └── src/
│   │       ├── lib.rs               # Engine struct; unit tests split out to lib_tests.rs
│   │       ├── lib_tests.rs
│   │       ├── sync.rs              # Seal/open over the relay and direct TCP; tests in sync_tests.rs
│   │       ├── sync_tests.rs
│   │       └── background.rs
│   └── session/                     # stash-session: a running stash (relay, background sync, events); the app's API
│       └── src/
│           ├── lib.rs               # Session, SessionEvent, ItemSnapshot, SessionError, relay switching
│           ├── actions.rs           # Whole app actions that leave work running (upload, resync, join)
│           ├── items.rs             # Add/edit/group/remove, upload then broadcast, resync
│           ├── attachments.rs       # Staging, fetch on demand, thumbnail cache
│           ├── pairing.rs           # Request and response codes, admitting a device
│           ├── nearby.rs            # Nearby pairing: discovery and the code-comparing exchange
│           ├── code_pairing.rs      # The same exchange through the relay, for a scanned code
│           ├── pair_link.rs         # The exchange's two transports: a connection or two relay mailboxes
│           ├── members.rs
│           ├── syncing.rs           # Background loop, sync now, peer changes as events
│           └── tests.rs             # Protocol tests over a real relay
│
├── desktop/
│   ├── tray/                        # stash-tray: desktop tray icon via tray-icon; knows nothing about stash
│   ├── launcher/                    # stash-launcher: the portable Windows build's stash.exe; starts the current version
│   └── update/                      # stash-update: installs updates: the portable Windows build's next to the running version, the macOS bundle's by swapping it (bundle.rs, stash-update-helper)
│
├── bridge/                          # Rust <-> Dart FFI boundary: type conversion over Session, nothing else
│   ├── Cargo.toml                   # Depends on stash-session, stash-tray, stash-update & flutter_rust_bridge
│   └── src/
│       ├── api/                     # Everything flutter_rust_bridge exposes to Dart
│       │   ├── mod.rs               # StashHandle, ApiError, identity & lifecycle
│       │   ├── types.rs             # Views, queries and the StashEvent stream type
│       │   ├── items.rs             # Item CRUD, queries, resync
│       │   ├── logging.rs           # Forwards the stash crates' `log` records to the app log
│       │   ├── attachments.rs
│       │   ├── pairing.rs
│       │   ├── members.rs
│       │   ├── syncing.rs
│       │   ├── audio.rs             # Audio duration and waveform via symphonia, for audio cards
│       │   ├── thumbnails.rs        # WebP and ThumbHash encoding, thumbnail cache
│       │   ├── tray.rs              # Tray icon wrappers, `#[frb(sync)]` for the main thread
│       │   ├── updates.rs           # Checks the signature on an update manifest
│       │   └── tests.rs             # Conversions and codecs
│       └── lib.rs
│
├── server/                          # Standalone Cloud Mailbox / Relay daemon
│   ├── Cargo.toml                   # Binary crate (Axum / Tokio)
│   ├── Dockerfile                   # Deployment container for blind relay
│   ├── compose.yml                  # docker compose deployment (see DEPLOY.md)
│   ├── DEPLOY.md
│   └── src/
│       ├── lib.rs                   # Router, access-token middleware
│       ├── mailbox.rs               # Ephemeral ring-buffer queue
│       ├── blobs.rs                 # 7-day TTL blob store & ACK handler
│       └── main.rs                  # Config from env, `derive-token` subcommand
│
├── tools/release/                   # `stash-release`: packages builds and signs the update manifests (CI)
│
└── app/                             # Flutter frontend
    ├── pubspec.yaml
    ├── android/
    ├── ios/
    ├── macos/
    ├── linux/
    ├── windows/
    └── lib/
        ├── main.dart
        ├── src/
        │   ├── rust/                # FRB-generated Dart bindings (gitignored; `just codegen`)
        │   ├── core/                # App services, themes, router
        │   │   └── services/
        │   │       ├── stash_service.dart  # Session: Rust handle, lifecycle, relay, routes events to the models
        │   │       ├── items_model.dart    # Items, query, attachments, transfer progress
        │   │       ├── sync_model.dart     # Sync status and the background loop
        │   │       ├── desktop_layout.dart # Wide windows: sidebar, where items open
        │   │       ├── tray_service.dart   # Tray icon, keep running when closed, icon colour
        │   │       └── devices_model.dart  # Members, pending devices, nicknames
        │   └── features/            # Feature-first UI
        │       ├── home/            # Item grid, cards & viewer; sidebar and keyboard in wide windows
        │       ├── compose/         # Text / Link / File composer
        │       ├── onboarding/      # First launch, step by step: create or join, network and relay, first device
        │       ├── pairing/         # Pairing codes (QR), scanning, envelopes
        │       ├── devices/         # Group members & re-announce
        │       └── settings/        # Appearance, sync, relay, reset
    └── test/

## Test placement convention

Rust unit tests default to an inline `#[cfg(test)] mod tests { ... }` at the
bottom of the file they cover — the idiomatic default, and fine for anything
under ~300 lines total. Once a file's own logic is already large enough that
an inline test module buries it (roughly: source body over ~600 lines, or the
test module rivaling the source in size), split the tests out with Rust's
out-of-line module form instead of leaving them inline or moving them to
`tests/` (which would make them integration tests with no access to private
items):

```rust
// at the bottom of foo.rs
#[cfg(test)]
#[path = "foo_tests.rs"]
mod tests;
```

`foo_tests.rs` still compiles as `foo::tests` with full access to `foo`'s
private items — nothing about visibility or `use super::*;` changes, only
where the bytes live. Current examples: `core/engine/src/lib.rs` /
`lib_tests.rs` and `core/engine/src/sync.rs` / `sync_tests.rs`. A module
that is already a folder just uses `tests.rs`, like `bridge/src/api/`.