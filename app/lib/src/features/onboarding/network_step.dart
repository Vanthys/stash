import 'package:flutter/foundation.dart' show kDebugMode;
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/relay_health.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/looks_like_url.dart';

/// How a new stash's devices reach each other: the same network, a relay,
/// or both.
class NetworkStep extends StatefulWidget {
  final bool sameNetwork;
  final bool useRelay;
  final TextEditingController relayUrlController;
  final TextEditingController relayPassphraseController;
  final ValueChanged<bool> onSameNetworkChanged;
  final ValueChanged<bool> onUseRelayChanged;
  final void Function(String? relayUrl, String? relayPassphrase) onContinue;

  const NetworkStep({
    super.key,
    required this.sameNetwork,
    required this.useRelay,
    required this.relayUrlController,
    required this.relayPassphraseController,
    required this.onSameNetworkChanged,
    required this.onUseRelayChanged,
    required this.onContinue,
  });

  @override
  State<NetworkStep> createState() => _NetworkStepState();
}

class _NetworkStepState extends State<NetworkStep> {
  bool _obscurePassphrase = true;
  bool _testing = false;
  String? _testResult;
  bool _testFailed = false;
  bool _devShortcutExpanded = false;

  String? get _relayUrl => normalizeRelayUrl(widget.relayUrlController.text);

  bool get _canContinue {
    if (!widget.sameNetwork && !widget.useRelay) return false;
    if (!widget.useRelay) return true;
    final url = _relayUrl;
    return url != null && looksLikeUrl(url);
  }

  Future<void> _test() async {
    final url = _relayUrl;
    if (url == null || !looksLikeUrl(url)) return;
    final ownProtocol = context.read<StashService>().protocolVersion;
    setState(() {
      _testing = true;
      _testResult = null;
    });
    try {
      final health = await fetchRelayHealth(url);
      if (!mounted) return;
      setState(() {
        if (health == null) {
          _testFailed = false;
          _testResult =
              'Reachable. It runs an older relay that doesn\'t '
              'report its version.';
        } else if (ownProtocol != null && health.protocol != ownProtocol) {
          _testFailed = true;
          _testResult =
              'Reachable, but it speaks protocol ${health.protocol} and this '
              "app speaks $ownProtocol, so they can't sync.";
        } else {
          _testFailed = false;
          _testResult = 'Reachable. Relay ${health.version}.';
        }
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _testFailed = true;
        _testResult = "Can't reach it: ${describeError(e)}";
      });
    } finally {
      if (mounted) setState(() => _testing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final url = _relayUrl;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Text(
          'Pick how your devices find each other. You can change both later '
          'in Settings.',
        ),
        const SizedBox(height: 16),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('On the same network'),
          subtitle: const Text(
            'Devices on the same Wi-Fi sync directly. No server needed.',
          ),
          value: widget.sameNetwork,
          onChanged: widget.onSameNetworkChanged,
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Through a relay'),
          subtitle: const Text(
            'A server you run or trust passes encrypted data along, so '
            'devices sync from anywhere.',
          ),
          value: widget.useRelay,
          onChanged: widget.onUseRelayChanged,
        ),
        if (widget.useRelay) ...[
          const SizedBox(height: 8),
          TextField(
            controller: widget.relayUrlController,
            onChanged: (_) => setState(() => _testResult = null),
            decoration: const InputDecoration(
              labelText: 'Relay URL',
              hintText: 'https://relay.example.com',
              border: OutlineInputBorder(),
            ),
            keyboardType: TextInputType.url,
          ),
          const SizedBox(height: 12),
          TextField(
            controller: widget.relayPassphraseController,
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
          const SizedBox(height: 8),
          Row(
            children: [
              OutlinedButton(
                onPressed: _testing || url == null || !looksLikeUrl(url)
                    ? null
                    : _test,
                child: const Text('Test'),
              ),
              const SizedBox(width: 12),
              if (_testing)
                const SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              else if (_testResult != null)
                Expanded(
                  child: Text(
                    _testResult!,
                    style: TextStyle(
                      color: _testFailed ? theme.colorScheme.error : null,
                    ),
                  ),
                ),
            ],
          ),
          if (kDebugMode) _devShortcut(theme),
        ],
        if (!widget.sameNetwork && !widget.useRelay) ...[
          const SizedBox(height: 8),
          Text(
            "Pick at least one. With neither, this device can't sync with "
            'any other.',
            style: TextStyle(color: theme.colorScheme.error),
          ),
        ],
        const SizedBox(height: 24),
        FilledButton(
          onPressed: _canContinue
              ? () => widget.onContinue(
                  widget.useRelay ? url : null,
                  widget.useRelay
                      ? normalizeRelayPassphrase(
                          widget.relayPassphraseController.text,
                        )
                      : null,
                )
              : null,
          child: const Text('Create stash'),
        ),
      ],
    );
  }

  /// A shared test relay, in debug builds only, so release builds don't
  /// contain its address.
  Widget _devShortcut(ThemeData theme) {
    const devRelayUrl = 'https://stash-relay.skumantz.dev';
    final small = TextButton.styleFrom(
      minimumSize: Size.zero,
      padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
      visualDensity: VisualDensity.compact,
    );
    return Column(
      children: [
        const SizedBox(height: 8),
        TextButton(
          style: small.copyWith(
            foregroundColor: WidgetStatePropertyAll(theme.colorScheme.outline),
          ),
          onPressed: () =>
              setState(() => _devShortcutExpanded = !_devShortcutExpanded),
          child: Text(
            _devShortcutExpanded ? 'Hide' : 'Development shortcut',
            style: const TextStyle(fontSize: 11),
          ),
        ),
        if (_devShortcutExpanded) ...[
          Text(
            'For development only. Fills in a shared test relay '
            '($devRelayUrl) run by the app developer: no uptime guarantee, '
            'data may be reset without notice, and not a substitute for a '
            'relay you trust. Only end-to-end encrypted data reaches it, but '
            "by using it you agree not to abuse it, and it's provided as-is.",
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 10, color: theme.colorScheme.outline),
          ),
          TextButton(
            style: small,
            onPressed: () => setState(() {
              widget.relayUrlController.text = devRelayUrl;
              _testResult = null;
            }),
            child: const Text(
              'Use the test relay',
              style: TextStyle(fontSize: 11),
            ),
          ),
        ],
      ],
    );
  }
}
