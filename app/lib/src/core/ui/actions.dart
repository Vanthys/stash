import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../services/stash_service.dart';
import 'snack.dart';

/// Copies [text] and says so with [message].
Future<void> copyText(
  BuildContext context,
  String text, {
  String message = 'Copied',
}) async {
  await Clipboard.setData(ClipboardData(text: text));
  if (context.mounted) context.showSnack(message);
}

/// Opens [link] in the browser, or says it couldn't.
Future<void> openLink(BuildContext context, String link) async {
  final uri = Uri.tryParse(link.trim());
  if (uri == null ||
      !await launchUrl(uri, mode: LaunchMode.externalApplication)) {
    if (context.mounted) context.showSnack('Could not open link');
  }
}

/// Syncs now, and says so if it fails.
Future<void> syncNowAndReport(BuildContext context) async {
  final sync = context.read<SyncModel>();
  try {
    await sync.syncNow();
  } on ApiError catch (e) {
    if (context.mounted) context.showSnack('Sync failed: ${e.message}');
  }
}
