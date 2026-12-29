import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';

/// On the invite screen: devices on the same network waiting to join, and
/// the code to compare once one is picked.
class NearbyInviteSection extends StatefulWidget {
  /// Once a device is admitted, with the name it suggested.
  final void Function(String name) onAdmitted;

  const NearbyInviteSection({super.key, required this.onAdmitted});

  @override
  State<NearbyInviteSection> createState() => _NearbyInviteSectionState();
}

class _NearbyInviteSectionState extends State<NearbyInviteSection> {
  late final NearbyModel _nearby = context.read<NearbyModel>();

  /// With LAN sync off, only once asked: searching uses the local network.
  late bool _searching = context.read<SyncModel>().lanSyncOn;

  @override
  void initState() {
    super.initState();
    _nearby.addListener(_checkAdmitted);
    if (_searching) _nearby.browse();
  }

  void _search() {
    setState(() => _searching = true);
    _nearby.browse();
  }

  @override
  void dispose() {
    _nearby.removeListener(_checkAdmitted);
    _nearby.stopBrowsing();
    super.dispose();
  }

  void _checkAdmitted() {
    final name = _nearby.takeAdmitted();
    if (name == null || !mounted) return;
    widget.onAdmitted(name);
  }

  @override
  Widget build(BuildContext context) {
    final nearby = context.watch<NearbyModel>();
    final Widget body;
    if (!_searching) {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'Syncing on the same network is off. Finding a nearby device '
            'uses it once, just to pair.',
          ),
          const SizedBox(height: 8),
          OutlinedButton.icon(
            onPressed: _search,
            icon: const Icon(Icons.wifi_find_outlined),
            label: const Text('Find nearby devices'),
          ),
        ],
      );
    } else if (nearby.pairing && !nearby.byCode) {
      body = PairingCodeCard(
        nearby: nearby,
        title: nearby.peerName == null
            ? 'Connecting…'
            : 'Pairing with "${nearby.peerName}"',
      );
    } else if (nearby.pairables.isEmpty) {
      body = const _Searching(
        'Looking for devices on this network. On the new device, choose '
        'Sync with my devices, then Join an existing stash.',
      );
    } else {
      body = Column(
        children: [
          for (final device in nearby.pairables)
            ListTile(
              leading: const Icon(Icons.devices_other),
              title: Text(device.name),
              subtitle: const Text('Name suggested by the device'),
              trailing: const Icon(Icons.chevron_right),
              onTap: () => nearby.pair(device),
            ),
        ],
      );
    }
    return _Section(
      failure: nearby.failedByCode ? null : nearby.failure,
      child: body,
    );
  }
}

/// On the join screen: makes this device show up on invite screens nearby as
/// [name], and shows the code to compare once one picks it.
class NearbyJoinSection extends StatefulWidget {
  final String name;

  const NearbyJoinSection({super.key, required this.name});

  @override
  State<NearbyJoinSection> createState() => _NearbyJoinSectionState();
}

class _NearbyJoinSectionState extends State<NearbyJoinSection> {
  late final NearbyModel _nearby = context.read<NearbyModel>();

  @override
  void initState() {
    super.initState();
    _nearby.listen(widget.name);
  }

  @override
  void dispose() {
    _nearby.stopListening();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final nearby = context.watch<NearbyModel>();
    return _Section(
      failure: nearby.failedByCode ? null : nearby.failure,
      child: nearby.pairing && !nearby.byCode
          ? PairingCodeCard(
              nearby: nearby,
              title: 'A device wants to add this one',
            )
          : _Searching(
              'On a device already in the stash, open Invite a device. This '
              'one shows up there as "${widget.name}". While this screen is '
              'open, other devices on this network can see that name.',
            ),
    );
  }
}

class _Section extends StatelessWidget {
  final String? failure;
  final Widget child;

  const _Section({required this.failure, required this.child});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('Nearby', style: theme.textTheme.titleMedium),
        const SizedBox(height: 8),
        child,
        if (failure != null) ...[
          const SizedBox(height: 8),
          Text(failure!, style: TextStyle(color: theme.colorScheme.error)),
        ],
      ],
    );
  }
}

class _Searching extends StatelessWidget {
  final String text;

  const _Searching(this.text);

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        const SizedBox(
          width: 16,
          height: 16,
          child: CircularProgressIndicator(strokeWidth: 2),
        ),
        const SizedBox(width: 12),
        Expanded(child: Text(text)),
      ],
    );
  }
}

/// The code both devices show, with the buttons to confirm or cancel. For
/// nearby pairing and pairing by code alike.
class PairingCodeCard extends StatelessWidget {
  final NearbyModel nearby;
  final String title;

  const PairingCodeCard({super.key, required this.nearby, required this.title});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final code = nearby.code;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          children: [
            Text(title, textAlign: TextAlign.center),
            const SizedBox(height: 12),
            if (code == null)
              const CircularProgressIndicator()
            else ...[
              Text(
                formatPairingCode(code),
                style: theme.textTheme.displaySmall?.copyWith(
                  fontFeatures: const [FontFeature.tabularFigures()],
                ),
              ),
              const SizedBox(height: 8),
              const Text(
                'Check that the other device shows the same code.',
                textAlign: TextAlign.center,
              ),
            ],
            const SizedBox(height: 16),
            if (nearby.waiting)
              const _Searching('Waiting for the other device…')
            else if (code != null)
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: nearby.cancel,
                    child: const Text("Codes don't match"),
                  ),
                  const SizedBox(width: 8),
                  FilledButton(
                    onPressed: nearby.confirm,
                    child: const Text('Codes match'),
                  ),
                ],
              ),
            if (nearby.waiting || code == null)
              Align(
                alignment: Alignment.centerRight,
                child: TextButton(
                  onPressed: nearby.cancel,
                  child: const Text('Cancel'),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
