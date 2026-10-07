// The text that goes into a pairing QR code / copy-paste box. Wraps the raw
// pairing bytes (`StashHandle.pairingRequestBytes`/`pairingAccept`) together
// with the relay settings the other side needs, so two devices can't "pair"
// onto different relays (or none) and then silently never sync:
//
//  - a *request* (new device -> existing device) carries the new device's
//    relay URL — no passphrase — so the accepting side can warn up front
//    that automatic delivery won't reach it, and a suggested display name
//    for the new device (purely a convenience; the accepting side may edit
//    it, and it's never part of the signed pairing bytes);
//  - a *response* (existing device -> new device) carries the accepting
//    device's relay URL *and* passphrase, so the new device can adopt them
//    without anyone retyping. Only ever shown as a QR / paste text between
//    the user's own devices; the copy delivered through the relay itself is
//    still the bare response bytes, so the passphrase never transits it.
//
// Plain base64 (what older app versions show) still parses, as bytes with no
// relay info attached.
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

  /// `true` for an envelope produced by this format (as opposed to legacy
  /// bare base64) — only then does a missing `relayUrl` actually mean
  /// "the other device has no relay", rather than "unknown".
  bool get carriesRelayInfo => kind != null;

  String encode() {
    final params = <String, String>{'d': base64UrlEncode(bytes), 'relay': ?relayUrl, 'pass': ?relayPassphrase, 'n': ?deviceName};
    return Uri(scheme: _scheme, host: kind!.name, queryParameters: params).toString();
  }

  /// `null` if `text` is neither an envelope nor plain base64.
  static PairEnvelope? tryParse(String text) {
    final trimmed = text.trim();
    if (trimmed.startsWith('$_scheme:')) {
      final uri = Uri.tryParse(trimmed);
      final data = uri?.queryParameters['d'];
      if (uri == null || data == null) return null;
      final kind = PairEnvelopeKind.values.where((k) => k.name == uri.host).firstOrNull;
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
