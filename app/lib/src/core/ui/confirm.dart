import 'package:material_ui/material_ui.dart';

/// Asks whether to go ahead, with Cancel and [confirmLabel]. False if
/// cancelled or dismissed. [destructive] makes the confirm button red.
/// [enterConfirms] puts the focus on it.
Future<bool> confirm(
  BuildContext context, {
  required String title,
  String? content,
  required String confirmLabel,
  IconData? icon,
  bool destructive = false,
  bool enterConfirms = false,
}) async {
  final confirmed = await showDialog<bool>(
    context: context,
    builder: (context) {
      final scheme = Theme.of(context).colorScheme;
      void close(bool result) => Navigator.pop(context, result);
      return AlertDialog(
        icon: icon == null ? null : Icon(icon),
        title: Text(title),
        content: content == null ? null : Text(content),
        actions: [
          TextButton(
            onPressed: () => close(false),
            child: const Text('Cancel'),
          ),
          if (destructive)
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: scheme.error,
                foregroundColor: scheme.onError,
              ),
              autofocus: enterConfirms,
              onPressed: () => close(true),
              child: Text(confirmLabel),
            )
          else
            TextButton(
              autofocus: enterConfirms,
              onPressed: () => close(true),
              child: Text(confirmLabel),
            ),
        ],
      );
    },
  );
  return confirmed ?? false;
}
