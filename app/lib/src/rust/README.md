# Generated — do not hand-edit

`api.dart` and `frb_generated*.dart` land here from `just codegen`
(flutter_rust_bridge_codegen, reading `bridge/src/api.rs` per
`flutter_rust_bridge.yaml`), and are gitignored — this README is the only
tracked file in this directory. `StashEvent` (a Rust enum with per-variant
data) generates as a freezed sealed class, so after codegen also run
`dart run build_runner build --delete-conflicting-outputs` (from `app/`)
to produce `api.freezed.dart`. Do both before building the app.
