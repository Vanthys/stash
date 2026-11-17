import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/services/relay_health.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/looks_like_url.dart';
import '../../core/utils/relative_time.dart';

/// The relay's address, versions, what it keeps, and a fresh check. Edit opens [RelayEditPage].
class RelayPage extends StatefulWidget {
  const RelayPage({super.key});

  @override
  State<RelayPage> createState() => _RelayPageState();
}

class _RelayPageState extends State<RelayPage> {
  bool _loaded = false;
  String? _url;
  bool _private = false;
  bool _checking = false;
  DateTime? _checkedAt;
  RelayHealth? _health;
  bool _olderRelay = false; // reachable, but no `/health` endpoint
  String? _error;

  @override
  void initState() {
    super.initState();
    _check();
  }

  Future<void> _check() async {
    final service = context.read<StashService>();
    final url = service.relayUrl;
    final passphrase = await service.relayPassphrase();
    if (!mounted) return;
    if (url == null) {
      setState(() {
        _loaded = true;
        _url = null;
        _checkedAt = null;
        _health = null;
        _olderRelay = false;
        _error = null;
      });
      return;
    }
    setState(() {
      _loaded = true;
      _url = url;
      _private = passphrase != null;
      _checking = true;
      _error = null;
    });
    try {
      final health = await fetchRelayHealth(url);
      if (!mounted) return;
      setState(() {
        _health = health;
        _olderRelay = health == null;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _health = null;
        _olderRelay = false;
        _error = describeError(e);
      });
    } finally {
      if (mounted) {
        setState(() {
          _checking = false;
          _checkedAt = DateTime.now();
        });
      }
    }
  }

  Future<void> _edit() async {
    await Navigator.of(context)
        .push(MaterialPageRoute<void>(builder: (_) => const RelayEditPage()));
    if (mounted) await _check();
  }

  String get _versionLine {
    if (_health != null) return _health!.version;
    if (_olderRelay) {
      return "Not reported";
    }
    return _checking ? 'Checking...' : '—';
  }

  String get _protocolLine {
    final health = _health;
    if (health == null) return '—';
    final app = context.read<StashService>().protocolVersion;
    if (app == null) return '${health.protocol}';
    if (health.protocol == app) return '${health.protocol} — matches this app';
    return '${health.protocol} — this app uses $app';
  }

  String get _statusLine {
    if (_checking) return 'Checking...';
    if (_error != null) return _error!;
    if (_health != null || _olderRelay) return 'Reachable';
    return '—';
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final url = _url;
    return Scaffold(
      appBar: StashAppBar(
        title: const Text('Relay'),
        actions: [
          if (_loaded)
            IconButton(
              icon: const Icon(Icons.edit_outlined),
              tooltip: 'Edit relay',
              onPressed: _edit,
            ),
        ],
      ),
      body: !_loaded
          ? const Center(child: CircularProgressIndicator())
          : ListView(
              padding: const EdgeInsets.all(16),
              children: [
                if (url == null) ...[
                  const Icon(Icons.cloud_off_outlined, size: 48),
                  const SizedBox(height: 16),
                  Text(
                    'No relay configured',
                    style: Theme.of(context).textTheme.titleLarge,
                  ),
                  const SizedBox(height: 8),
                  const Text(
                    'Devices sync only when they share a network, if network '
                    'sync is on. A relay lets them sync from anywhere.',
                    textAlign: TextAlign.center,
                  ),
                  const SizedBox(height: 16),
                  FilledButton.icon(
                    onPressed: _edit,
                    icon: const Icon(Icons.add),
                    label: const Text('Add relay'),
                  ),
                ] else ...[
                  Row(
                    children: [
                      Icon(
                        Icons.cloud_outlined,
                        size: 48,
                        color: scheme.primary,
                      ),
                      const SizedBox(width: 16),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              relayDisplayName(url),
                              style: Theme.of(context).textTheme.titleLarge,
                            ),
                            Text(_private ? 'Private relay' : 'Public relay'),
                          ],
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 16),
                  _row('Status', _statusLine),
                  _row('Relay version', _versionLine),
                  _row('Protocol', _protocolLine),
                  if (_health?.settings case final settings?) ...[
                    _row(
                      'Keeps messages for',
                      '${formatRetention(settings.mailboxRetention)}, '
                          'up to ${settings.maxMailboxMessages} per device'
                          '${settings.mailboxPersistent ? '' : '. Lost if the relay restarts'}',
                    ),
                    _row(
                      'Keeps attachments for',
                      formatRetention(settings.blobRetention),
                    ),
                    _row(
                      'Largest attachment',
                      formatBytes(settings.maxBlobBytes),
                    ),
                  ],
                  _row(
                    'Last checked',
                    _checkedAt == null ? 'Never' : formatRelative(_checkedAt!),
                  ),
                  const SizedBox(height: 16),
                  FilledButton.icon(
                    onPressed: _checking ? null : _check,
                    icon: _checking
                        ? const SizedBox.square(
                            dimension: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.refresh),
                    label: Text(_checking ? 'Checking...' : 'Check now'),
                  ),
                ],
              ],
            ),
    );
  }

  Widget _row(String label, String value) => ListTile(
    dense: true,
    contentPadding: EdgeInsets.zero,
    title: Text(label),
    subtitle: Text(value),
  );
}

/// The relay URL and passphrase. Saving applies them to the stash.
class RelayEditPage extends StatefulWidget {
  const RelayEditPage({super.key});

  @override
  State<RelayEditPage> createState() => _RelayEditPageState();
}

class _RelayEditPageState extends State<RelayEditPage> {
  final _urlController = TextEditingController();
  final _passphraseController = TextEditingController();
  bool _obscurePassphrase = true;
  bool _loaded = false;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    final service = context.read<StashService>();
    _urlController.text = service.relayUrl ?? '';
    service.relayPassphrase().then((passphrase) {
      if (mounted) {
        setState(() {
          _passphraseController.text = passphrase ?? '';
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

  Future<void> _save() async {
    final service = context.read<StashService>();
    final url = normalizeRelayUrl(_urlController.text);
    if (url != null && !looksLikeUrl(url)) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('Enter a full http(s):// relay URL, or leave it blank'),
        ),
      );
      return;
    }
    setState(() => _saving = true);
    final messenger = ScaffoldMessenger.of(context);
    final navigator = Navigator.of(context);
    try {
      await service.setRelay(
        url: url,
        passphrase: normalizeRelayPassphrase(_passphraseController.text),
      );
      messenger.showSnackBar(
        const SnackBar(content: Text('Relay settings saved and applied')),
      );
      navigator.pop();
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(
          content: Text('Could not apply relay settings: ${describeError(e)}'),
        ),
      );
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: StashAppBar(
        title: const Text('Edit relay'),
        actions: [
          TextButton(
            onPressed: !_loaded || _saving ? null : _save,
            child: Text(_saving ? 'Saving...' : 'Save'),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          const Text(
            'All devices in a stash must use the same relay and passphrase. '
            'Devices joining later get these settings from the pairing code.',
            style: TextStyle(fontSize: 12),
          ),
          const SizedBox(height: 16),
          TextField(
            controller: _urlController,
            enabled: _loaded,
            decoration: const InputDecoration(
              labelText: 'Relay URL (leave blank for purely local use)',
              border: OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _passphraseController,
            enabled: _loaded,
            obscureText: _obscurePassphrase,
            decoration: InputDecoration(
              labelText: 'Passphrase (leave blank for a public relay)',
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                icon: Icon(
                  _obscurePassphrase ? Icons.visibility_off : Icons.visibility,
                ),
                onPressed: () =>
                    setState(() => _obscurePassphrase = !_obscurePassphrase),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
