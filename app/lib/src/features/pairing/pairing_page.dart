import 'package:flutter/material.dart';

import '../../core/widgets/title_bar.dart';
import 'invite_panel.dart';

/// Invites a device into this stash. Joining happens in onboarding.
class PairingPage extends StatelessWidget {
  /// A pending device's request code, accepted again to show a fresh response.
  final String? retryRequest;

  const PairingPage({super.key, this.retryRequest});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: StashAppBar(title: const Text('Invite a device')),
      body: InvitePanel(
        retryRequest: retryRequest,
        onJoined: (name) {
          final messenger = ScaffoldMessenger.of(context);
          Navigator.of(context).pop();
          messenger.showSnackBar(
            SnackBar(content: Text('$name joined the stash.')),
          );
        },
      ),
    );
  }
}
