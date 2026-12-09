import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/relay_health.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/looks_like_url.dart';
import '../../core/widgets/relay_fields.dart';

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
  bool _testing = false;
  String? _testResult;
  bool _testFailed = false;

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
      final passphrase = normalizeRelayPassphrase(
        widget.relayPassphraseController.text,
      );
      final health = await checkRelay(url, passphrase: passphrase);
      if (!mounted) return;
      final problem = health?.passphraseProblem(
        hasPassphrase: passphrase != null,
      );
      setState(() {
        if (health == null) {
          _testFailed = false;
          _testResult =
              "Reachable. It runs an older relay that doesn't "
              'report its version.';
        } else if (ownProtocol != null && health.protocol != ownProtocol) {
          _testFailed = true;
          _testResult =
              'Reachable, but it speaks protocol ${health.protocol} and this '
              "app speaks $ownProtocol, so they can't sync.";
        } else if (problem != null) {
          _testFailed = true;
          _testResult = 'Reachable, but: $problem';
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
          RelayFields(
            urlController: widget.relayUrlController,
            passphraseController: widget.relayPassphraseController,
            urlHint: 'https://relay.example.com',
            onUrlChanged: (_) => setState(() => _testResult = null),
            onPassphraseChanged: (_) => setState(() => _testResult = null),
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
}
