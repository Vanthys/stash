stash/
├── Cargo.toml                       # Single workspace manifest: members = ["core/*", "bridge", "server"]
├── Cargo.lock
├── flutter_rust_bridge.yaml         # Config for codegen between engine & app
├── justfile                         # Task runner (build, test, codegen, run)
│
├── core/                            # Plain grouping folder (no manifest) — pure domain logic & protocols
│   ├── crypto/                      # stash-crypto (ChaCha20, Ed25519, HMAC tokens)
│   ├── schema/                      # stash-schema (Protobuf/Wire frames)
│   ├── crdt/                        # stash-crdt (OR-Set, Vector clocks, LWW)
│   ├── storage/                     # stash-storage (SQLite metadata + local blob disk store)
│   ├── transport/                   # stash-transport (mDNS, rustls, WS client)
│   └── engine/                      # stash-engine (Actor event loop, sync coordinator)
│
├── bridge/                          # Rust <-> Dart FFI boundary
│   ├── Cargo.toml                   # Depends on stash-engine & flutter_rust_bridge
│   └── src/
│       ├── api.rs                   # Exposed Rust functions & Dart Stream sinks
│       └── lib.rs
│
├── server/                          # Standalone Cloud Mailbox / Relay daemon
│   ├── Cargo.toml                   # Binary crate (Axum / Tokio)
│   ├── Dockerfile                   # Deployment container for blind relay
│   └── src/
│       ├── mailbox.rs               # Ephemeral ring-buffer queue
│       ├── blobs.rs                 # 7-day TTL blob store & ACK handler
│       └── main.rs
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
        │   ├── rust/                # Auto-generated Dart bindings (from FRB)
        │   │   ├── api.dart
        │   │   └── frb_generated.dart
        │   ├── core/                # App services, themes, router
        │   │   └── services/
        │   │       └── stash_service.dart  # Wraps the FRB Rust runtime & streams
        │   └── features/            # Feature-first UI
        │       ├── inbox/           # Atomic items list & detail views
        │       ├── compose/         # Text / Link / File drop composer
        │       ├── pairing/         # QR code scanning & key exchange UI
        │       └── devices/         # Connected LAN peers & sync status
        └── test/