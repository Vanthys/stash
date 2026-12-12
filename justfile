# First time: `just setup`, then `just run`.

set windows-shell := ["pwsh", "-NoLogo", "-Command"]

frb_version := "2.13.0"

# The update URL and key, see .env.example.
set dotenv-load

# Official builds get the update server's URL and public key from .env.
# Builds without them never check for updates.
update_defines := "--dart-define=STASH_UPDATE_URL=" + env("STASH_UPDATE_URL", "") + " --dart-define=STASH_UPDATE_KEY=" + env("STASH_UPDATE_KEY", "")

# Check prerequisites, fetch Dart packages, and generate the FFI bindings
setup: _check-tools
    cd app && flutter pub get
    just codegen

# Fail early, with the fix, instead of deep inside a build
[unix]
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
    # Flutter builds the plugins' native code for macOS with CocoaPods.
    if [ "$(uname)" = Darwin ] && ! command -v pod >/dev/null 2>&1; then
        echo "error: CocoaPods is required to build for macOS." >&2
        echo "  brew install cocoapods" >&2
        missing=1
    fi
    exit $missing

[windows]
_check-tools:
    #!pwsh
    $missing = $false
    foreach ($tool in 'cargo', 'flutter', 'dart') {
        if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
            [Console]::Error.WriteLine("error: '$tool' is not on PATH.")
            $missing = $true
        }
    }
    $have = ''
    if (Get-Command flutter_rust_bridge_codegen -ErrorAction SilentlyContinue) {
        $have = (flutter_rust_bridge_codegen --version) -split ' ' | Select-Object -Last 1
    }
    if ($have -ne '{{frb_version}}') {
        [Console]::Error.WriteLine("error: flutter_rust_bridge_codegen {{frb_version}} required (found: $(if ($have) { $have } else { 'none' })).")
        [Console]::Error.WriteLine('  cargo install flutter_rust_bridge_codegen --version {{frb_version}} --locked')
        $missing = $true
    }
    if ($missing) { exit 1 }

# Regenerate the Dart <-> Rust FFI bindings
codegen:
    cd app && flutter pub get
    flutter_rust_bridge_codegen generate
    cd app && dart run build_runner build --delete-conflicting-outputs

# Bindings are gitignored: generate if missing or older than anything in bridge/src/api/
[unix]
_ensure-codegen:
    #!/usr/bin/env sh
    if [ ! -f bridge/src/frb_generated.rs ] || [ ! -f app/lib/src/rust/api.dart ] \
        || [ -n "$(find bridge/src/api -newer bridge/src/frb_generated.rs)" ]; then
        just codegen
    fi

[windows]
_ensure-codegen:
    #!pwsh
    $gen = 'bridge/src/frb_generated.rs'
    if (-not (Test-Path $gen) -or -not (Test-Path app/lib/src/rust/api.dart) -or
        (Get-ChildItem bridge/src/api -Recurse -File | Where-Object { $_.LastWriteTime -gt (Get-Item $gen).LastWriteTime })) {
        just codegen
    }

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
    cd app && dart format lib test tool

# Remove Rust and Flutter build output (generated bindings are kept)
clean:
    cargo clean
    cd app && flutter clean

# Run the Flutter app: `just run [device] [debug|profile|release]`, e.g. `just run windows release`
# Debug builds never check for updates, so they don't get the defines.
# `@` keeps just from printing the URL and key; the echo shows the rest.
run device="" mode="debug": _ensure-codegen
    @echo "flutter run {{ if device == "" { "" } else { "-d " + device } }} --{{mode}}"
    @cd app && flutter run {{ if device == "" { "" } else { "-d " + device } }} --{{mode}} {{ if mode == "debug" { "" } else { update_defines } }}

# Release build numbered by commit count: `just build-app apk`, `just build-app windows`.
# Needs the full history; in CI, check out with fetch-depth: 0.
build-app target: _ensure-codegen
    @echo "flutter build {{target}} --release"
    @cd app && flutter build {{target}} --release --build-number $(git rev-list --count HEAD) {{update_defines}}

# Build and package one platform as CI does, into app/build/packages: `just package windows`.
# Needs the update URL and key in .env. CI publishes the builds (.github/workflows/app-builds.yml).
package platform: _ensure-codegen
    cargo run -q --release -p stash-release -- package {{platform}} --build $(git rev-list --count HEAD)

# Run the standalone relay server
run-server:
    cargo run -p stash-server

# Regenerate the Rust license notices shown on the app's license page (needs cargo-about)
licenses:
    cargo about generate -m bridge/Cargo.toml -c about.toml --fail about.hbs -o app/assets/licenses/rust.txt

# Regenerate the app icon for every platform from app/tool/icons/generate.dart
gen-icons:
    cd app && dart run tool/icons/generate.dart
