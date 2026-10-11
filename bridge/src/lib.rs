//! Rust <-> Dart FFI boundary. `api.rs` is the surface flutter_rust_bridge_codegen
//! reads (per flutter_rust_bridge.yaml) to generate app/lib/src/rust/.

mod api;
// Generated output isn't stable under rustfmt.
#[rustfmt::skip]
mod frb_generated; /* AUTO INJECTED BY flutter_rust_bridge. This line may not be accurate, and you can change it according to your needs. */

pub use api::*;
