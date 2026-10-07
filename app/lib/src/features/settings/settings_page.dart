import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/link_preview.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/looks_like_url.dart';
import '../../rust/api.dart';
import '../devices/nodes.dart';

class SettingsPage extends StatefulWidget {
  /// Scrolls straight to the Relay section — for Home's "No relay
  /// configured" banner.
  final bool focusRelay;

  const SettingsPage({super.key, this.focusRelay = false});

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  @override
  void initState() {
    super.initState();
    if (widget.focusRelay) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        final target = _RelaySection.anchor.currentContext;
        if (target != null) Scrollable.ensureVisible(target, duration: const Duration(milliseconds: 300));
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Settings')),
      // A plain scroll view rather than a lazy ListView, so the Relay
      // section is always built and `focusRelay` can scroll to it.
      body: SingleChildScrollView(
        child: Column(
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
            Divider(),
            _ResetSection(),
          ],
        ),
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
              ? Icon(
                  Icons.check,
                  color: ThemeData.estimateBrightnessForColor(accent.seed) == Brightness.dark
                      ? Colors.white
                      : Colors.black,
                  size: 18,
                )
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

  static final anchor = GlobalKey();

  @override
  State<_RelaySection> createState() => _RelaySectionState();
}

class _RelaySectionState extends State<_RelaySection> {
  final _urlController = TextEditingController();
  final _passphraseController = TextEditingController();
  bool _obscurePassphrase = true;
  bool _loaded = false;
  bool _saving = false;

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
      key: _RelaySection.anchor,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 16, 16, 4),
          child: Text('Relay', style: TextStyle(fontWeight: FontWeight.bold)),
        ),
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 0, 16, 8),
          child: Text(
            'All devices in a stash must use the same relay and passphrase. '
            'Devices joining later get these settings from the pairing code.',
            style: TextStyle(fontSize: 12),
          ),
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
              onPressed: !_loaded || _saving
                  ? null
                  : () async {
                      final url = normalizeRelayUrl(_urlController.text);
                      if (url != null && !looksLikeUrl(url)) {
                        ScaffoldMessenger.of(context).showSnackBar(
                          const SnackBar(content: Text('Enter a full http(s):// relay URL, or leave it blank')),
                        );
                        return;
                      }
                      setState(() => _saving = true);
                      final messenger = ScaffoldMessenger.of(context);
                      try {
                        await service.setRelay(
                          url: url,
                          passphrase: normalizeRelayPassphrase(_passphraseController.text),
                        );
                        _urlController.text = url ?? '';
                        messenger.showSnackBar(const SnackBar(content: Text('Relay settings saved and applied')));
                      } catch (e) {
                        messenger.showSnackBar(
                          SnackBar(content: Text('Could not apply relay settings: ${describeError(e)}')),
                        );
                      } finally {
                        if (mounted) setState(() => _saving = false);
                      }
                    },
              child: Text(_saving ? 'Saving...' : 'Save'),
            ),
          ),
        ),
      ],
    );
  }
}

/// "Reset local data" — the recovery path for a stash that's stuck (wrong
/// relay group, unopenable store, ...). Requires typing a word rather than
/// one tap, since it deletes this device's copy of everything.
class _ResetSection extends StatefulWidget {
  const _ResetSection();

  @override
  State<_ResetSection> createState() => _ResetSectionState();
}

class _ResetSectionState extends State<_ResetSection> {
  static const _confirmWord = 'reset';
  final _controller = TextEditingController();
  bool _expanded = false;
  bool _busy = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 16, 16, 24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text('Leave stash', style: TextStyle(fontWeight: FontWeight.bold)),
          const SizedBox(height: 4),
          const Text(
            'Removes this device from its stash and deletes its identity, keys, relay settings and local items. '
            'Items that exist only on this device are lost; your other devices keep theirs. '
            'Afterwards you can create a new stash or join a different one.',
            style: TextStyle(fontSize: 12),
          ),
          const SizedBox(height: 8),
          if (!_expanded)
            OutlinedButton(
              style: OutlinedButton.styleFrom(foregroundColor: scheme.error),
              onPressed: () => setState(() => _expanded = true),
              child: const Text('Leave stash and start over...'),
            )
          else ...[
            TextField(
              controller: _controller,
              onChanged: (_) => setState(() {}),
              decoration: const InputDecoration(
                labelText: 'Type "$_confirmWord" to leave this stash',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                TextButton(
                  onPressed: () => setState(() {
                    _expanded = false;
                    _controller.clear();
                  }),
                  child: const Text('Cancel'),
                ),
                const Spacer(),
                FilledButton(
                  style: FilledButton.styleFrom(backgroundColor: scheme.error, foregroundColor: scheme.onError),
                  onPressed: _busy || _controller.text.trim().toLowerCase() != _confirmWord
                      ? null
                      : () async {
                          setState(() => _busy = true);
                          final navigator = Navigator.of(context);
                          await context.read<StashService>().resetLocalData();
                          // The root now shows onboarding; drop this route
                          // (and anything else pushed above the root).
                          navigator.popUntil((route) => route.isFirst);
                        },
                  child: const Text('Leave and delete'),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
