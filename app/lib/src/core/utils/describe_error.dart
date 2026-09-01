import '../../rust/api.dart';

/// The human-readable message for any error this app might catch. FRB's
/// generated `ApiError` Dart class has no `toString()` override (it's
/// generated code — see `lib/src/rust/api.dart` — not something to hand-edit,
/// since `flutter_rust_bridge_codegen generate` overwrites it), so an
/// unguarded `'$error'`/`error.toString()` on one renders as the useless
/// `Instance of 'ApiError'` instead of the actual message. Every place in
/// this app that shows a caught error to a user (or even just to the debug
/// console) should route through this rather than interpolating the error
/// directly.
String describeError(Object error) => error is ApiError ? error.message : error.toString();
