import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/looks_like_url.dart';
import '../../core/widgets/title_bar.dart';

class OnboardingPage extends StatefulWidget {
  const OnboardingPage({super.key});

  @override
  State<OnboardingPage> createState() => _OnboardingPageState();
}

class _OnboardingPageState extends State<OnboardingPage> {
  // Dev-only test relay. Only prefilled on request; there is no default relay.
  static const _devDefaultRelayUrl = 'https://stash-relay.skumantz.dev';

  final _relayUrlController = TextEditingController();
  final _relayPassphraseController = TextEditingController();
  bool _obscurePassphrase = true;
  bool _devShortcutExpanded = false;
  bool _busy = false;

  void _useDevDefaultRelay() =>
      setState(() => _relayUrlController.text = _devDefaultRelayUrl);

  /// Blank means no relay.
  bool get _relayUrlIsValid {
    final url = normalizeRelayUrl(_relayUrlController.text);
    return url == null || looksLikeUrl(url);
  }

  @override
  void dispose() {
    _relayUrlController.dispose();
    _relayPassphraseController.dispose();
    super.dispose();
  }

  Future<void> _run(Future<void> Function() action) async {
    setState(() => _busy = true);
    try {
      await action();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(describeError(e))));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final relayUrl = normalizeRelayUrl(_relayUrlController.text);
    final relayPassphrase = normalizeRelayPassphrase(
      _relayPassphraseController.text,
    );

    return Scaffold(
      appBar: StashAppBar.windowOnly(context),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.inventory_2_outlined, size: 72),
                const SizedBox(height: 16),
                Text(
                  'Stash',
                  style: Theme.of(context).textTheme.headlineMedium,
                ),
                const SizedBox(height: 8),
                const Text(
                  'A private, end-to-end encrypted stash synced across your own devices.',
                  textAlign: TextAlign.center,
                ),
                if (service.bootstrapError != null) ...[
                  const SizedBox(height: 16),
                  Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Theme.of(context).colorScheme.errorContainer,
                      borderRadius: BorderRadius.circular(8),
                    ),
                    child: Text(
                      "Couldn't open your existing stash on this device:\n${service.bootstrapError}\n\n"
                      'Starting a new stash or joining one below replaces it; your other devices still have '
                      'your synced items. Or reset now to clear it out first.',
                      style: TextStyle(
                        color: Theme.of(context).colorScheme.onErrorContainer,
                        fontSize: 12,
                      ),
                    ),
                  ),
                  const SizedBox(height: 8),
                  TextButton.icon(
                    onPressed: _busy
                        ? null
                        : () => _run(service.resetLocalData),
                    icon: const Icon(Icons.restart_alt),
                    label: const Text('Reset local data'),
                  ),
                ],
                const SizedBox(height: 32),
                if (_busy)
                  const CircularProgressIndicator()
                else ...[
                  Align(
                    alignment: Alignment.centerLeft,
                    child: Text(
                      'Relay (optional)',
                      style: Theme.of(context).textTheme.titleSmall,
                    ),
                  ),
                  const SizedBox(height: 4),
                  const Align(
                    alignment: Alignment.centerLeft,
                    child: Text(
                      'Needed to sync between devices. Leave blank to use Stash on this device only — or, when '
                      "joining an existing stash, to take the relay from the other device's pairing code.",
                      style: TextStyle(fontSize: 12),
                    ),
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: _relayUrlController,
                    onChanged: (_) => setState(() {}),
                    decoration: const InputDecoration(
                      labelText: 'Relay URL',
                      hintText: 'https://relay.example.com',
                      border: OutlineInputBorder(),
                    ),
                    keyboardType: TextInputType.url,
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: _relayPassphraseController,
                    obscureText: _obscurePassphrase,
                    decoration: InputDecoration(
                      labelText: 'Passphrase (leave blank for a public relay)',
                      border: const OutlineInputBorder(),
                      suffixIcon: IconButton(
                        icon: Icon(
                          _obscurePassphrase
                              ? Icons.visibility_off
                              : Icons.visibility,
                        ),
                        onPressed: () => setState(
                          () => _obscurePassphrase = !_obscurePassphrase,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 24),
                  FilledButton.icon(
                    onPressed: !_relayUrlIsValid
                        ? null
                        : () => _run(
                            () => service.createNewStash(
                              relayUrl: relayUrl,
                              relayPassphrase: relayPassphrase,
                            ),
                          ),
                    icon: const Icon(Icons.add_circle_outline),
                    label: const Text('Start a new stash'),
                  ),
                  const SizedBox(height: 12),
                  OutlinedButton.icon(
                    onPressed: !_relayUrlIsValid
                        ? null
                        : () => _run(
                            () => service.startUnpairedStash(
                              relayUrl: relayUrl,
                              relayPassphrase: relayPassphrase,
                            ),
                          ),
                    icon: const Icon(Icons.qr_code_scanner),
                    label: const Text('Join an existing stash'),
                  ),
                  const SizedBox(height: 20),
                  Center(
                    child: TextButton(
                      style: TextButton.styleFrom(
                        minimumSize: Size.zero,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 4,
                          vertical: 4,
                        ),
                        visualDensity: VisualDensity.compact,
                        foregroundColor: Theme.of(context).colorScheme.outline,
                      ),
                      onPressed: () => setState(
                        () => _devShortcutExpanded = !_devShortcutExpanded,
                      ),
                      child: Text(
                        _devShortcutExpanded ? 'Hide' : 'Development shortcut',
                        style: const TextStyle(fontSize: 11),
                      ),
                    ),
                  ),
                  if (_devShortcutExpanded) ...[
                    const SizedBox(height: 4),
                    Text(
                      'For development use only. Prefills a shared test relay '
                      '($_devDefaultRelayUrl) run by the app developer — no uptime '
                      'guarantee, data may be reset without notice, and this is not a '
                      'substitute for self-hosting or using a relay you actually trust '
                      'for real use. Only end-to-end encrypted, opaque data ever reaches '
                      'it (see docs/technical.md), but by using it you agree not to abuse '
                      'it (no illegal content, no excessive load) and accept it is '
                      'provided as-is with no support.',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        fontSize: 10,
                        color: Theme.of(context).colorScheme.outline,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Center(
                      child: TextButton(
                        style: TextButton.styleFrom(
                          minimumSize: Size.zero,
                          padding: const EdgeInsets.symmetric(
                            horizontal: 4,
                            vertical: 4,
                          ),
                          visualDensity: VisualDensity.compact,
                        ),
                        onPressed: _useDevDefaultRelay,
                        child: const Text(
                          'Use default relay server',
                          style: TextStyle(fontSize: 11),
                        ),
                      ),
                    ),
                  ],
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
