import 'dart:convert';

import 'package:http/http.dart' as http;

import '../../rust/api.dart' show relayToken;

/// What a relay reports on its unauthenticated `/health` endpoint.
class RelayHealth {
  const RelayHealth({
    required this.version,
    required this.protocol,
    this.settings,
    this.private,
    this.access,
  });

  final String version;
  final int protocol;

  /// Whether it needs a passphrase. Null for a relay too old to say.
  final bool? private;

  /// Whether it takes the passphrase the check sent. Null when none was sent,
  /// or the relay is too old to say.
  final bool? access;

  /// What's wrong with the passphrase, for showing. Null when nothing is, or
  /// the relay is too old to tell.
  String? passphraseProblem({required bool hasPassphrase}) {
    if (access == false) return "The relay doesn't accept this passphrase.";
    if (!hasPassphrase && private == true) {
      return 'This relay needs a passphrase.';
    }
    return null;
  }

  /// Null for a relay too old to report them.
  final RelaySettings? settings;
}

/// What a relay says it keeps and accepts. It may not keep its word, so this
/// is for showing, not for relying on.
class RelaySettings {
  const RelaySettings({
    required this.mailboxRetention,
    required this.blobRetention,
    required this.mailboxPersistent,
    required this.maxBlobBytes,
    required this.maxMessageBytes,
    required this.maxMailboxMessages,
  });

  final Duration mailboxRetention;
  final Duration blobRetention;

  /// Waiting messages survive a relay restart.
  final bool mailboxPersistent;
  final int maxBlobBytes;
  final int maxMessageBytes;
  final int maxMailboxMessages;

  static RelaySettings? fromJson(Map<String, dynamic> json) {
    final mailboxSecs = json['mailbox_retention_secs'];
    final blobSecs = json['blob_retention_secs'];
    final persistent = json['mailbox_persistent'];
    final maxBlob = json['max_blob_bytes'];
    final maxMessage = json['max_message_bytes'];
    final maxMessages = json['max_mailbox_messages'];
    if (mailboxSecs is! int ||
        blobSecs is! int ||
        persistent is! bool ||
        maxBlob is! int ||
        maxMessage is! int ||
        maxMessages is! int) {
      return null;
    }
    return RelaySettings(
      mailboxRetention: Duration(seconds: mailboxSecs),
      blobRetention: Duration(seconds: blobSecs),
      mailboxPersistent: persistent,
      maxBlobBytes: maxBlob,
      maxMessageBytes: maxMessage,
      maxMailboxMessages: maxMessages,
    );
  }
}

/// "7 days", "36 hours", "1 minute": the largest unit that divides it evenly.
String formatRetention(Duration d) {
  String count(int n, String unit) => n == 1 ? '1 $unit' : '$n ${unit}s';
  final secs = d.inSeconds;
  if (secs % 86400 == 0) return count(secs ~/ 86400, 'day');
  if (secs % 3600 == 0) return count(secs ~/ 3600, 'hour');
  if (secs % 60 == 0) return count(secs ~/ 60, 'minute');
  return count(secs, 'second');
}

/// Asks the relay for its versions and, with [passphrase], whether it takes
/// it. Null means it answers 404, so it predates `/health`. Throws when it
/// can't be reached or answers anything else.
Future<RelayHealth?> checkRelay(String relayUrl, {String? passphrase}) async {
  final token = passphrase == null
      ? null
      : await relayToken(passphrase: passphrase);
  return fetchRelayHealth(relayUrl, token: token);
}

/// [checkRelay] with the passphrase already turned into the relay's token.
Future<RelayHealth?> fetchRelayHealth(
  String relayUrl, {
  String? token,
  http.Client? client,
}) async {
  final c = client ?? http.Client();
  try {
    final resp = await c
        .get(
          Uri.parse('$relayUrl/health'),
          headers: token == null ? null : {'Authorization': 'Bearer $token'},
        )
        .timeout(const Duration(seconds: 5));
    if (resp.statusCode == 404) return null;
    if (resp.statusCode != 200) {
      throw http.ClientException('the relay answered ${resp.statusCode}');
    }
    final json = jsonDecode(resp.body) as Map<String, dynamic>;
    return RelayHealth(
      version: json['version'] as String,
      protocol: json['protocol'] as int,
      settings: RelaySettings.fromJson(json),
      private: json['private'] as bool?,
      access: json['access'] as bool?,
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
