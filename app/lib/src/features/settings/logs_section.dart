import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/services/app_log.dart';

class LogsBody extends StatelessWidget {
  const LogsBody({super.key});

  @override
  Widget build(BuildContext context) {
    final log = AppLog.instance;
    return ListenableBuilder(
      listenable: log,
      builder: (context, _) {
        final count = log.entries.length;
        return Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      count == 0
                          ? 'No entries'
                          : '$count entries · newest first',
                    ),
                  ),
                  TextButton.icon(
                    onPressed: count == 0
                        ? null
                        : () async {
                            await Clipboard.setData(
                              ClipboardData(text: log.text),
                            );
                            if (context.mounted) {
                              ScaffoldMessenger.of(context).showSnackBar(
                                const SnackBar(content: Text('Logs copied')),
                              );
                            }
                          },
                    icon: const Icon(Icons.copy, size: 18),
                    label: const Text('Copy'),
                  ),
                  TextButton.icon(
                    onPressed: count == 0 ? null : log.clear,
                    icon: const Icon(Icons.delete_outline, size: 18),
                    label: const Text('Clear'),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              if (count == 0)
                const Text('Nothing has been logged yet.')
              else
                SelectableText(
                  log.text,
                  style: const TextStyle(
                    fontFamily: 'monospace',
                    fontSize: 12,
                    height: 1.4,
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}
