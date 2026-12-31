import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/services/release_notes.dart';
import '../../core/services/update_checker.dart';
import '../../core/services/window_chrome.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import 'whats_new.dart';

/// One line for the settings list.
String updatesSummary(UpdateChecker updates) {
  if (!updates.enabled) return 'Version, source and licenses';
  final available = updates.available;
  final status = available != null
      ? '${available.version} available'
      : updates.error != null
      ? 'Check failed'
      : updates.lastChecked == null
      ? 'Not checked yet'
      : 'Up to date';
  return updates.channel == UpdateChannel.dev ? 'Dev builds: $status' : status;
}

class UpdatesBody extends StatelessWidget {
  const UpdatesBody({super.key});

  @override
  Widget build(BuildContext context) {
    final updates = context.watch<UpdateChecker>();
    if (updates.packaged) {
      return const ListTile(
        leading: Icon(Icons.update_outlined),
        title: Text('Updates come from your package manager'),
      );
    }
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
        : 'Up to date, checked ${formatRelative(last)}';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          title: const Text('Check for updates automatically'),
          subtitle: const Text(
            'At startup and once a day. The request carries no ids.',
          ),
          value: updates.autoCheck,
          onChanged: updates.setAutoCheck,
        ),
        SwitchListTile(
          title: const Text('Get dev builds'),
          subtitle: const Text(
            'Builds from ongoing work. They can stop syncing with devices '
            'on stable until those update too.',
          ),
          value: updates.channel == UpdateChannel.dev,
          onChanged: (on) =>
              updates.setChannel(on ? UpdateChannel.dev : UpdateChannel.stable),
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
                  child: CircularProgressIndicator(strokeWidth: 2),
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

/// The update's notes, with a button that installs it where the app can
/// update itself, and downloads it in the browser elsewhere.
Future<void> showUpdateDialog(BuildContext context, UpdateInfo update) {
  final release = _release(update);
  return showDialog<void>(
    context: context,
    builder: (context) {
      final updates = context.watch<UpdateChecker>();
      final installing = updates.installing;
      final error = updates.installError;
      return AlertDialog(
        title: Text('Stash ${update.version}'),
        content: SizedBox(
          width: 480,
          // The notes scroll; the progress stays in view above the buttons.
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Flexible(
                child: SingleChildScrollView(
                  child: release == null
                      ? const Text('No release notes.')
                      : _CollapsibleNotes(release, collapsed: installing),
                ),
              ),
              if (!updates.canInstall &&
                  defaultTargetPlatform == TargetPlatform.macOS) ...[
                const SizedBox(height: 16),
                const Text(
                  'To install updates from here, move Stash to Applications '
                  'and open it from there.',
                ),
              ],
              if (installing) ...[
                const SizedBox(height: 16),
                LinearProgressIndicator(value: updates.installProgress),
                const SizedBox(height: 8),
                Text(_installStatus(updates.installProgress, update.size)),
              ] else if (error != null) ...[
                const SizedBox(height: 16),
                Text(
                  "Couldn't install: $error",
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ],
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: installing ? null : () => Navigator.of(context).pop(),
            child: const Text('Later'),
          ),
          if (updates.canInstall)
            FilledButton(
              onPressed: installing
                  ? null
                  : () => _installAndRestart(context, updates),
              child: Text('Install and restart (${formatBytes(update.size)})'),
            )
          else
            FilledButton(
              onPressed: () {
                Navigator.of(context).pop();
                launchUrl(update.url, mode: LaunchMode.externalApplication);
              },
              child: Text('Download (${formatBytes(update.size)})'),
            ),
        ],
      );
    },
  );
}

/// "What's new", open until the install starts. A breaking change stays in
/// view while it's closed.
class _CollapsibleNotes extends StatelessWidget {
  final Release release;
  final bool collapsed;

  const _CollapsibleNotes(this.release, {required this.collapsed});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final changes = release.sections.fold(0, (n, s) => n + s.entries.length);
    return ExpansionTile(
      // A new key when the install starts, so the tile starts over closed.
      key: ValueKey(collapsed),
      initiallyExpanded: !collapsed,
      tilePadding: EdgeInsets.zero,
      childrenPadding: EdgeInsets.zero,
      expandedCrossAxisAlignment: CrossAxisAlignment.start,
      shape: const Border(),
      collapsedShape: const Border(),
      title: const Text("What's new"),
      subtitle: release.breaking
          ? Text(
              'Devices on older versions stop syncing with this one.',
              style: TextStyle(color: theme.colorScheme.error),
            )
          : Text(changes == 1 ? '1 change' : '$changes changes'),
      children: [
        ReleaseNotes([release]),
      ],
    );
  }
}

/// "Downloading… 12.0 MB of 30.0 MB", or "Installing…" once downloaded.
String _installStatus(double? progress, int size) => progress == null
    ? 'Installing…'
    : 'Downloading… ${formatBytes((progress * size).round())} of ${formatBytes(size)}';

/// Starts what the install returned and quits this build: on Windows the
/// launcher, which counts the new version's start, elsewhere the helper,
/// which waits for this process to exit. Both roll back a version that
/// never starts.
Future<void> _installAndRestart(
  BuildContext context,
  UpdateChecker updates,
) async {
  final window = context.read<WindowChrome>();
  final command = await updates.install();
  if (command == null || command.isEmpty) return;
  await Process.start(
    command.first,
    command.sublist(1),
    mode: ProcessStartMode.detached,
  );
  await window.quit();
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
