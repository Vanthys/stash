import 'package:flutter/material.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/services/release_notes.dart';
import '../../core/services/update_checker.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import 'whats_new.dart';

/// One line for the settings list.
String updatesSummary(UpdateChecker updates) {
  if (!updates.enabled) return "This build doesn't check for updates";
  final channel = updates.channel.label;
  if (updates.available != null) {
    return '$channel · ${updates.available!.version} available';
  }
  if (updates.error != null) return '$channel · check failed';
  return updates.lastChecked == null
      ? '$channel · not checked yet'
      : '$channel · up to date';
}

class UpdatesBody extends StatelessWidget {
  const UpdatesBody({super.key});

  @override
  Widget build(BuildContext context) {
    final updates = context.watch<UpdateChecker>();
    final text = Theme.of(context).textTheme;
    if (!updates.enabled) {
      return const ListTile(
        leading: Icon(Icons.update_disabled_outlined),
        title: Text("This build doesn't check for updates"),
        subtitle: Text(
          'Only official release builds know where updates are published.',
        ),
      );
    }
    final available = updates.available;
    final error = updates.error;
    final last = updates.lastChecked;
    final status = available != null
        ? '${available.version} is available'
        : error != null
        ? 'Check failed: $error'
        : last == null
        ? 'Not checked yet'
        : 'Up to date · checked ${formatRelative(last)}';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
          child: Text('Channel', style: text.labelLarge),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: SegmentedButton<UpdateChannel>(
            segments: [
              for (final channel in UpdateChannel.values)
                ButtonSegment(value: channel, label: Text(channel.label)),
            ],
            selected: {updates.channel},
            onSelectionChanged: (selection) =>
                updates.setChannel(selection.first),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
          child: Text(
            updates.channel == UpdateChannel.dev
                ? 'Builds from ongoing work. They can stop syncing with '
                      'devices on stable until those update too.'
                : 'Tested releases.',
            style: text.bodySmall,
          ),
        ),
        const SizedBox(height: 8),
        SwitchListTile(
          title: const Text('Check for updates automatically'),
          subtitle: const Text(
            'At startup and once a day. The request carries no ids.',
          ),
          value: updates.autoCheck,
          onChanged: updates.setAutoCheck,
        ),
        ListTile(
          leading: Icon(
            available != null
                ? Icons.system_update_outlined
                : Icons.update_outlined,
          ),
          title: Text(available != null ? 'Show update' : 'Check now'),
          subtitle: Text(status),
          trailing: updates.checking
              ? const SizedBox(
                  width: 24,
                  height: 24,
                  child: CircularProgressIndicator(strokeWidth: 2.5),
                )
              : null,
          onTap: updates.checking
              ? null
              : available != null
              ? () => showUpdateDialog(context, available)
              : updates.check,
        ),
      ],
    );
  }
}

/// The update's notes, with a button that downloads it in the browser.
Future<void> showUpdateDialog(BuildContext context, UpdateInfo update) {
  final release = _release(update);
  return showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      title: Text('Stash ${update.version}'),
      content: SizedBox(
        width: 480,
        child: SingleChildScrollView(
          child: release == null
              ? const Text('No release notes.')
              : ReleaseNotes([release]),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Later'),
        ),
        FilledButton(
          onPressed: () {
            Navigator.of(context).pop();
            launchUrl(update.url, mode: LaunchMode.externalApplication);
          },
          child: Text('Download (${formatBytes(update.size)})'),
        ),
      ],
    ),
  );
}

/// The manifest carries release-please's section for the version, with or
/// without its `## version` heading.
Release? _release(UpdateInfo update) {
  if (update.notes.trim().isEmpty) return null;
  final parsed = parseChangelog(update.notes);
  if (parsed.isNotEmpty) return parsed.first;
  final wrapped = parseChangelog('## ${update.version}\n${update.notes}');
  return wrapped.isEmpty ? null : wrapped.first;
}
