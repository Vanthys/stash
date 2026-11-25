import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/widgets/app_logo.dart';
import '../../core/widgets/title_bar.dart';
import '../pairing/invite_panel.dart';
import '../pairing/join_panel.dart';
import 'network_step.dart';

/// The steps before the lifecycle takes over: joining and adding a first
/// device show while the lifecycle is `joining`, or `ready` with
/// [StashService.addingFirstDevice].
enum _Step { purpose, startOrJoin, network }

/// Setting up this device, step by step. Shown for every onboarding
/// lifecycle state, so its state carries across them.
class OnboardingPage extends StatefulWidget {
  const OnboardingPage({super.key});

  @override
  State<OnboardingPage> createState() => _OnboardingPageState();
}

class _OnboardingPageState extends State<OnboardingPage> {
  _Step _step = _Step.purpose;
  bool _busy = false;

  /// Set while backing out of a join, so the join screen doesn't show again
  /// before the lifecycle moves on.
  bool _leavingJoin = false;

  bool _sameNetwork = true;
  bool _useRelay = false;
  final _relayUrlController = TextEditingController();
  final _relayPassphraseController = TextEditingController();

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

  void _goTo(_Step step) => setState(() => _step = step);

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    if (_busy) {
      return const _StepScaffold(
        child: Center(child: CircularProgressIndicator()),
      );
    }
    if (service.lifecycle == StashLifecycle.joining && !_leavingJoin) {
      return _StepScaffold(
        title: 'Join a stash',
        onBack: () => _leaveJoin(service),
        wide: true,
        child: const JoinPanel(),
      );
    }
    if (service.lifecycle == StashLifecycle.ready &&
        service.addingFirstDevice) {
      return _addDevice(service);
    }
    return switch (_step) {
      _Step.purpose => _purpose(service),
      _Step.startOrJoin => _startOrJoin(service),
      _Step.network => _StepScaffold(
        title: 'Connecting your devices',
        onBack: () => _goTo(_Step.startOrJoin),
        child: NetworkStep(
          sameNetwork: _sameNetwork,
          useRelay: _useRelay,
          relayUrlController: _relayUrlController,
          relayPassphraseController: _relayPassphraseController,
          onSameNetworkChanged: (on) => setState(() => _sameNetwork = on),
          onUseRelayChanged: (on) => setState(() => _useRelay = on),
          onContinue: (relayUrl, relayPassphrase) => _run(() async {
            await service.createNewStash(
              relayUrl: relayUrl,
              relayPassphrase: relayPassphrase,
              lanSync: _sameNetwork,
              addDevice: true,
            );
          }),
        ),
      ),
    };
  }

  Future<void> _leaveJoin(StashService service) async {
    setState(() {
      _leavingJoin = true;
      _step = _Step.startOrJoin;
    });
    await _run(service.cancelJoinAttempt);
    if (mounted) setState(() => _leavingJoin = false);
  }

  Widget _purpose(StashService service) {
    final theme = Theme.of(context);
    return _StepScaffold(
      exitOnBack: true,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          const AppLogo(size: 72),
          const SizedBox(height: 16),
          Text('Stash', style: theme.textTheme.headlineMedium),
          const SizedBox(height: 8),
          const Text(
            'A private, end-to-end encrypted stash synced across your own devices.',
            textAlign: TextAlign.center,
          ),
          if (service.bootstrapError != null) ...[
            const SizedBox(height: 16),
            _OpenError(service: service, onReset: _run),
          ],
          const SizedBox(height: 32),
          _ChoiceCard(
            icon: Icons.smartphone,
            title: 'Just this device',
            subtitle:
                'Keep a private stash here. You can add devices later in '
                'Settings.',
            onTap: () => _run(() => service.createNewStash(lanSync: false)),
          ),
          const SizedBox(height: 12),
          _ChoiceCard(
            icon: Icons.devices,
            title: 'Sync with my devices',
            subtitle: 'The same stash on your phone, your computer and more.',
            onTap: () => _goTo(_Step.startOrJoin),
          ),
        ],
      ),
    );
  }

  Widget _startOrJoin(StashService service) {
    return _StepScaffold(
      title: 'Sync with my devices',
      onBack: () => _goTo(_Step.purpose),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _ChoiceCard(
            icon: Icons.add_circle_outline,
            title: 'Start a new stash',
            subtitle: 'None of your devices has a stash yet.',
            onTap: () => _goTo(_Step.network),
          ),
          const SizedBox(height: 12),
          _ChoiceCard(
            icon: Icons.login,
            title: 'Join an existing stash',
            subtitle: 'Another of your devices already has one.',
            onTap: () => _run(service.startUnpairedStash),
          ),
        ],
      ),
    );
  }

  Widget _addDevice(StashService service) {
    void finish([String? joined]) {
      if (joined != null) service.pendingNotice = '$joined joined the stash.';
      service.finishOnboarding();
    }

    return _StepScaffold(
      title: 'Add a device',
      onBack: () {
        _goTo(_Step.network);
        _run(service.discardNewStash);
      },
      wide: true,
      bottom: Align(
        alignment: Alignment.centerRight,
        child: FilledButton.tonal(
          onPressed: finish,
          child: const Text('Later'),
        ),
      ),
      child: Column(
        children: [
          const Padding(
            padding: EdgeInsets.fromLTRB(24, 16, 24, 0),
            child: Text(
              'Your stash is ready. On your other device, open Stash and '
              'choose Sync with my devices, then Join an existing stash.',
              textAlign: TextAlign.center,
            ),
          ),
          Expanded(child: InvitePanel(onJoined: finish)),
        ],
      ),
    );
  }
}

/// A step's frame: the title bar with Back, and the content, centered and
/// narrow unless [wide].
class _StepScaffold extends StatelessWidget {
  final String? title;
  final VoidCallback? onBack;
  final Widget child;
  final Widget? bottom;
  final bool wide;

  /// The first step: the system back gesture leaves the app.
  final bool exitOnBack;

  const _StepScaffold({
    this.title,
    this.onBack,
    required this.child,
    this.bottom,
    this.wide = false,
    this.exitOnBack = false,
  });

  @override
  Widget build(BuildContext context) {
    final back = onBack;
    return PopScope(
      canPop: exitOnBack,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) back?.call();
      },
      child: Scaffold(
        appBar: title == null
            ? StashAppBar.windowOnly(context)
            : StashAppBar(
                title: Text(title!),
                leading: back == null
                    ? null
                    : IconButton(
                        icon: const Icon(Icons.arrow_back),
                        tooltip: 'Back',
                        onPressed: back,
                      ),
              ),
        body: SafeArea(
          child: Center(
            child: ConstrainedBox(
              constraints: BoxConstraints(maxWidth: wide ? 560 : 420),
              child: Column(
                children: [
                  Expanded(
                    child: wide
                        ? child
                        : SingleChildScrollView(
                            padding: const EdgeInsets.all(24),
                            child: child,
                          ),
                  ),
                  if (bottom != null)
                    Padding(padding: const EdgeInsets.all(16), child: bottom),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _ChoiceCard extends StatelessWidget {
  final IconData icon;
  final String title;
  final String subtitle;
  final VoidCallback onTap;

  const _ChoiceCard({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Card(
      margin: EdgeInsets.zero,
      clipBehavior: Clip.antiAlias,
      child: ListTile(
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
        leading: Icon(icon, size: 32),
        title: Text(title),
        subtitle: Text(subtitle),
        trailing: const Icon(Icons.chevron_right),
        onTap: onTap,
      ),
    );
  }
}

/// Why the stash this device had didn't open, with a way to clear it out.
class _OpenError extends StatelessWidget {
  final StashService service;
  final Future<void> Function(Future<void> Function() action) onReset;

  const _OpenError({required this.service, required this.onReset});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      children: [
        Container(
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
            color: scheme.errorContainer,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Text(
            "Couldn't open your existing stash on this device:\n"
            '${service.bootstrapError}\n\n'
            'Starting a new stash replaces it. Joining one replaces it once '
            'the join completes, and cancelling the join keeps it. Your '
            'other devices still have your synced items.',
            style: TextStyle(color: scheme.onErrorContainer, fontSize: 12),
          ),
        ),
        const SizedBox(height: 8),
        TextButton.icon(
          onPressed: () => onReset(service.resetLocalData),
          icon: const Icon(Icons.restart_alt),
          label: const Text('Reset local data'),
        ),
      ],
    );
  }
}
