import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/link_preview.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../rust/api.dart';
import '../devices/nodes.dart';

class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Settings')),
      body: ListView(
        children: const [
          _AppearanceSection(),
          Divider(),
          _LinkPreviewsSection(),
          Divider(),
          _SyncSection(),
          Divider(),
          _DevicesSection(),
          Divider(),
          _RelaySection(),
        ],
      ),
    );
  }
}

class _AppearanceSection extends StatelessWidget {
  const _AppearanceSection();

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<ThemeSettings>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Appearance', style: TextStyle(fontWeight: FontWeight.bold)),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: SegmentedButton<AppThemeMode>(
            segments: [
              for (final mode in AppThemeMode.values)
                ButtonSegment(value: mode, label: Text(mode.label), icon: Icon(mode.icon)),
            ],
            selected: {settings.appThemeMode},
            onSelectionChanged: (selection) => settings.setAppThemeMode(selection.first),
          ),
        ),
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Accent color', style: TextStyle(fontSize: 13)),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Wrap(
            spacing: 12,
            runSpacing: 12,
            children: [
              for (final accent in AccentColor.values)
                _AccentSwatch(
                  accent: accent,
                  selected: accent == settings.accent,
                  onTap: () => settings.setAccent(accent),
                ),
            ],
          ),
        ),
        const SizedBox(height: 8),
      ],
    );
  }
}

class _AccentSwatch extends StatelessWidget {
  final AccentColor accent;
  final bool selected;
  final VoidCallback onTap;

  const _AccentSwatch({required this.accent, required this.selected, required this.onTap});

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: accent.label,
      child: InkWell(
        borderRadius: BorderRadius.circular(20),
        onTap: onTap,
        child: Container(
          width: 36,
          height: 36,
          decoration: BoxDecoration(
            color: accent.seed,
            shape: BoxShape.circle,
            border: selected ? Border.all(color: Theme.of(context).colorScheme.onSurface, width: 2) : null,
          ),
          child: selected
              ? Icon(Icons.check, color: ThemeData.estimateBrightnessForColor(accent.seed) == Brightness.dark
                  ? Colors.white
                  : Colors.black, size: 18)
              : null,
        ),
      ),
    );
  }
}

class _LinkPreviewsSection extends StatelessWidget {
  const _LinkPreviewsSection();

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<LinkPreviewService>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Links', style: TextStyle(fontWeight: FontWeight.bold)),
        ),
        SwitchListTile(
          title: const Text('Show link previews'),
          subtitle: const Text(
            'Fetches a title/image for link items directly from this device — '
            'the linked site sees a request from you as soon as the item is '
            'shown, whether or not you open it.',
          ),
          value: settings.enabled,
          onChanged: (on) => settings.setEnabled(on),
        ),
      ],
    );
  }
}

class _SyncSection extends StatelessWidget {
  const _SyncSection();

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    final lastSync = service.lastSyncAt;
    final summary = service.lastSyncSummary;
    final path = service.lastSyncPath;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Sync', style: TextStyle(fontWeight: FontWeight.bold)),
        ),
        SwitchListTile(
          title: const Text('Background sync'),
          subtitle: const Text('Poll the relay + control channel automatically while the app is open'),
          value: service.backgroundSyncOn,
          onChanged: (on) async {
            try {
              await service.setBackgroundSync(on);
            } catch (e) {
              if (context.mounted) {
                ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
              }
            }
          },
        ),
        ListTile(
          leading: const Icon(Icons.sync),
          title: const Text('Sync now'),
          subtitle: lastSync == null
              ? const Text('Never synced yet')
              : Text(
                  'Last: ${path == SyncPathView.direct ? 'direct' : 'relay'} · '
                  '${summary?.applied ?? 0} applied, ${summary?.rejected ?? 0} rejected · '
                  '${_relativeTime(lastSync)}',
                ),
          trailing: service.syncing ? const CircularProgressIndicator() : const Icon(Icons.chevron_right),
          onTap: service.syncing
              ? null
              : () async {
                  try {
                    await service.syncNow();
                  } on ApiError catch (e) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Sync failed: ${e.message}')));
                    }
                  }
                },
        ),
      ],
    );
  }
}

String _relativeTime(DateTime at) {
  final diff = DateTime.now().difference(at);
  if (diff.inSeconds < 60) return '${diff.inSeconds}s ago';
  if (diff.inMinutes < 60) return '${diff.inMinutes}m ago';
  return '${diff.inHours}h ago';
}

class _DevicesSection extends StatelessWidget {
  const _DevicesSection();

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Devices', style: TextStyle(fontWeight: FontWeight.bold)),
        ),
        ListTile(
          leading: const Icon(Icons.devices_other),
          title: const Text('Manage devices'),
          subtitle: Text('${service.members.length} device${service.members.length == 1 ? '' : 's'} in this group'),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => Navigator.of(context).push(MaterialPageRoute(builder: (_) => const DevicesPage())),
        ),
      ],
    );
  }
}

class _RelaySection extends StatefulWidget {
  const _RelaySection();

  @override
  State<_RelaySection> createState() => _RelaySectionState();
}

class _RelaySectionState extends State<_RelaySection> {
  final _urlController = TextEditingController();
  final _passphraseController = TextEditingController();
  bool _obscurePassphrase = true;
  bool _loaded = false;

  @override
  void initState() {
    super.initState();
    final service = context.read<StashService>();
    Future.wait([service.relayUrl(), service.relayPassphrase()]).then((results) {
      if (mounted) {
        setState(() {
          _urlController.text = results[0] ?? '';
          _passphraseController.text = results[1] ?? '';
          _loaded = true;
        });
      }
    });
  }

  @override
  void dispose() {
    _urlController.dispose();
    _passphraseController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Relay', style: TextStyle(fontWeight: FontWeight.bold)),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: TextField(
            controller: _urlController,
            enabled: _loaded,
            decoration: const InputDecoration(
              labelText: 'Relay URL (leave blank for purely local use)',
              border: OutlineInputBorder(),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
          child: TextField(
            controller: _passphraseController,
            enabled: _loaded,
            obscureText: _obscurePassphrase,
            decoration: InputDecoration(
              labelText: 'Passphrase (leave blank for a public relay)',
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                icon: Icon(_obscurePassphrase ? Icons.visibility_off : Icons.visibility),
                onPressed: () => setState(() => _obscurePassphrase = !_obscurePassphrase),
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
          child: Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: () async {
                await service.setRelayUrl(_urlController.text.trim());
                await service.setRelayPassphrase(_passphraseController.text);
                if (context.mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Saved — takes effect next time the app opens')),
                  );
                }
              },
              child: const Text('Save'),
            ),
          ),
        ),
      ],
    );
  }
}
