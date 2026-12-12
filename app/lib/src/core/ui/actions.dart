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

/// Opens [link] in the browser, or says it couldn't. Only full addresses:
/// a link within a note (`#section`) or a relative path has nothing to open.
Future<void> openLink(BuildContext context, String link) async {
  final uri = Uri.tryParse(link.trim());
  var opened = false;
  if (uri != null && uri.hasScheme) {
    try {
      opened = await launchUrl(uri, mode: LaunchMode.externalApplication);
    } on PlatformException {
      // Windows throws where other platforms return false.
    }
  }
  if (!opened && context.mounted) context.showSnack('Could not open link');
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
