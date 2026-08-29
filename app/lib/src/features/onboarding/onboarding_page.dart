import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../pairing/pairing_page.dart';

/// First-launch screen: either start a brand-new, single-device stash, or
/// start unpaired and join an existing one via [PairingPage].
class OnboardingPage extends StatefulWidget {
  const OnboardingPage({super.key});

  @override
  State<OnboardingPage> createState() => _OnboardingPageState();
}

class _OnboardingPageState extends State<OnboardingPage> {
  bool _busy = false;

  Future<void> _run(Future<void> Function() action) async {
    setState(() => _busy = true);
    try {
      await action();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return Scaffold(
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.inventory_2_outlined, size: 72),
                const SizedBox(height: 16),
                Text('Stash', style: Theme.of(context).textTheme.headlineMedium),
                const SizedBox(height: 8),
                const Text(
                  'A private, end-to-end encrypted stash synced across your own devices.',
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 32),
                if (_busy)
                  const CircularProgressIndicator()
                else ...[
                  FilledButton.icon(
                    onPressed: () => _run(service.createNewStash),
                    icon: const Icon(Icons.add_circle_outline),
                    label: const Text('Start a new stash'),
                  ),
                  const SizedBox(height: 12),
                  OutlinedButton.icon(
                    onPressed: () => _run(() async {
                      await service.startUnpairedStash();
                      if (!mounted) return;
                      Navigator.of(
                        context,
                      ).pushReplacement(MaterialPageRoute(builder: (_) => const PairingPage(joiningFresh: true)));
                    }),
                    icon: const Icon(Icons.qr_code_scanner),
                    label: const Text('Join an existing stash'),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
