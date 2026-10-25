import '../../rust_api.dart';

class TransferProgressInfo {
  final TransferDirection direction;
  final int sentBytes;
  final int totalBytes;

  const TransferProgressInfo({
    required this.direction,
    required this.sentBytes,
    required this.totalBytes,
  });

  /// Null when `totalBytes` is unknown.
  double? get fraction => totalBytes > 0 ? sentBytes / totalBytes : null;
}
