import 'dart:convert';

import 'package:http/http.dart' as http;

/// What a relay reports on its unauthenticated `/health` endpoint.
class RelayHealth {
  const RelayHealth({required this.version, required this.protocol});

  final String version;
  final int protocol;
}

/// Asks the relay for its versions. Null means it answers 404, so it predates
/// `/health`. Throws when it can't be reached or answers anything else.
Future<RelayHealth?> fetchRelayHealth(
  String relayUrl, {
  http.Client? client,
}) async {
  final c = client ?? http.Client();
  try {
    final resp = await c
        .get(Uri.parse('$relayUrl/health'))
        .timeout(const Duration(seconds: 5));
    if (resp.statusCode == 404) return null;
    if (resp.statusCode != 200) {
      throw http.ClientException('the relay answered ${resp.statusCode}');
    }
    final json = jsonDecode(resp.body) as Map<String, dynamic>;
    return RelayHealth(
      version: json['version'] as String,
      protocol: json['protocol'] as int,
    );
  } finally {
    if (client == null) c.close();
  }
}

/// The host and port, without the scheme or path, for showing on screen.
String relayDisplayName(String url) {
  final uri = Uri.tryParse(url);
  if (uri == null || uri.host.isEmpty) return url;
  return uri.hasPort ? '${uri.host}:${uri.port}' : uri.host;
}
