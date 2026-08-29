# Task runner for stash. Install via: cargo install just

# Regenerate Dart <-> Rust FFI bindings from bridge/src/api.rs, then the
# freezed sealed class for StashEvent (see app/lib/src/rust/README.md).
codegen:
    flutter_rust_bridge_codegen generate
    cd app && dart run build_runner build --delete-conflicting-outputs

# Build the full Rust workspace
build:
    cargo build --workspace

# Run all Rust tests
test:
    cargo test --workspace

# Run the Flutter app (desktop/mobile target auto-detected)
run:
    cd app && flutter run

# Run the standalone relay server
run-server:
    cargo run -p stash-server
