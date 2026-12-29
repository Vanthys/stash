import 'package:material_ui/material_ui.dart';

import '../../core/services/app_log.dart';
import '../../core/ui/actions.dart';
import '../../core/ui/fonts.dart';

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
                      'Logs',
                      style: Theme.of(context).textTheme.labelLarge,
                    ),
                  ),
                  TextButton.icon(
                    onPressed: count == 0
                        ? null
                        : () async {
                            await copyText(
                              context,
                              log.text,
                              message: 'Logs copied',
                            );
                          },
                    icon: const Icon(Icons.copy),
                    label: const Text('Copy'),
                  ),
                  TextButton.icon(
                    onPressed: count == 0 ? null : log.clear,
                    icon: const Icon(Icons.delete_outline),
                    label: const Text('Clear'),
                  ),
                ],
              ),
              Text(
                count == 0
                    ? 'Nothing logged yet'
                    : '$count ${count == 1 ? 'entry' : 'entries'}, newest first',
              ),
              const SizedBox(height: 8),
              if (count > 0)
                SelectableText(
                  log.text,
                  style: const TextStyle(
                    fontFamily: monoFont,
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
