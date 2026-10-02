# Task runner for stash. Install via: cargo install just  (or your distro's package)
#
# First time on a fresh clone: `just setup`, then `just run`.

frb_version := "2.13.0"

# Check prerequisites, fetch Dart packages, and generate the FFI bindings
setup: _check-tools
    cd app && flutter pub get
    just codegen

# Fail early, with the fix, instead of deep inside a build
_check-tools:
    #!/usr/bin/env sh
    set -e
    missing=0
    for tool in cargo flutter dart; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            echo "error: '$tool' is not on PATH." >&2
            [ "$tool" != cargo ] && [ -x "$HOME/flutter/bin/flutter" ] && \
                echo "  Flutter is installed at ~/flutter but not on PATH; add ~/flutter/bin to PATH (fish: fish_add_path ~/flutter/bin)." >&2
            missing=1
        fi
    done
    have=$(flutter_rust_bridge_codegen --version 2>/dev/null | awk '{print $2}')
    if [ "$have" != "{{frb_version}}" ]; then
        echo "error: flutter_rust_bridge_codegen {{frb_version}} required (found: ${have:-none})." >&2
        echo "  cargo install flutter_rust_bridge_codegen --version {{frb_version}} --locked" >&2
        missing=1
    fi
    exit $missing

# Bindings come from bridge/src/api.rs; StashEvent's freezed class from
# build_runner (see app/lib/src/rust/README.md).
# Regenerate the Dart <-> Rust FFI bindings
codegen:
    cd app && flutter pub get
    flutter_rust_bridge_codegen generate
    cd app && dart run build_runner build --delete-conflicting-outputs

# Generated bindings are gitignored: create them if missing, refresh them if
# bridge/src/api.rs changed since they were last generated.
_ensure-codegen:
    #!/usr/bin/env sh
    if [ ! -f bridge/src/frb_generated.rs ] || [ ! -f app/lib/src/rust/api.dart ] \
        || [ bridge/src/api.rs -nt bridge/src/frb_generated.rs ]; then
        just codegen
    fi

# Build the full Rust workspace
build: _ensure-codegen
    cargo build --workspace

# Run all Rust tests
test: _ensure-codegen
    cargo test --workspace

# Run the Flutter widget/unit tests
test-app: _ensure-codegen
    cd app && flutter test

# Clippy + flutter analyze
lint: _ensure-codegen
    cargo clippy --workspace --all-targets
    cd app && flutter analyze

# Format Rust and Dart sources
fmt:
    cargo fmt --all
    cd app && dart format lib test

# Remove Rust and Flutter build output (generated bindings are kept)
clean:
    cargo clean
    cd app && flutter clean

# Run the Flutter app (desktop/mobile target auto-detected)
run: _ensure-codegen
    cd app && flutter run

# Run the standalone relay server
run-server:
    cargo run -p stash-server

# See app/tool/icons/README.md.
# Regenerate Windows/Linux/Android app icons from app/assets/favicon.svg
gen-icons:
    cd app/tool/icons && npm ci && npm run generate
