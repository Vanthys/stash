import 'package:material_ui/material_ui.dart';

import '../../core/ui/snack.dart';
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
          messenger.showMessage('$name joined the stash.');
        },
      ),
    );
  }
}
