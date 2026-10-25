import '../../rust_api.dart';

/// Use instead of interpolating errors: the generated `ApiError` has no
/// `toString()` override.
String describeError(Object error) =>
    error is ApiError ? error.message : error.toString();
