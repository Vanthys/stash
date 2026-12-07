// Pairing bytes plus what the other device needs before it can read them,
// as shown in a QR code or pasted. A request carries its device's relay URL
// and suggested name. A response carries the inviter's relay inside the
// bytes, sealed, so `relay` and `pass` are left out.
import 'dart:convert';
import 'dart:typed_data';

enum PairEnvelopeKind { request, response }

class PairEnvelope {
  static const _scheme = 'stash-pair';

  final PairEnvelopeKind? kind;
  final Uint8List bytes;
  final String? relayUrl;
  final String? relayPassphrase;
  final String? deviceName;

  const PairEnvelope({
    required this.kind,
    required this.bytes,
    this.relayUrl,
    this.relayPassphrase,
    this.deviceName,
  });

  /// False for legacy bare base64, where a missing `relayUrl` means unknown, not none.
  bool get carriesRelayInfo => kind != null;

  /// Legacy codes encode back to bare base64, as they were parsed.
  String encode() {
    if (kind == null) return base64Encode(bytes);
    final params = <String, String>{
      'd': base64UrlEncode(bytes),
      'relay': ?relayUrl,
      'pass': ?relayPassphrase,
      'n': ?deviceName,
    };
    return Uri(
      scheme: _scheme,
      host: kind!.name,
      queryParameters: params,
    ).toString();
  }

  static PairEnvelope? tryParse(String text) {
    final trimmed = text.trim();
    if (trimmed.startsWith('$_scheme:')) {
      final uri = Uri.tryParse(trimmed);
      final data = uri?.queryParameters['d'];
      if (uri == null || data == null) return null;
      final kind = PairEnvelopeKind.values
          .where((k) => k.name == uri.host)
          .firstOrNull;
      if (kind == null) return null;
      try {
        return PairEnvelope(
          kind: kind,
          bytes: base64Url.decode(base64Url.normalize(data)),
          relayUrl: uri.queryParameters['relay'],
          relayPassphrase: uri.queryParameters['pass'],
          deviceName: uri.queryParameters['n'],
        );
      } on FormatException {
        return null;
      }
    }
    try {
      return PairEnvelope(kind: null, bytes: base64Decode(trimmed));
    } on FormatException {
      return null;
    }
  }
}
