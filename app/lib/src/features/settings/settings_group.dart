import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/link_preview.dart';
import '../../core/services/tray_service.dart';
import '../../core/widgets/title_bar.dart';
import '../devices/nodes.dart';
import 'about_section.dart';
import 'appearance_section.dart';
import 'debug_section.dart';
import 'desktop_section.dart';
import 'leave_section.dart';
import 'logs_section.dart';
import 'sync_section.dart';
import 'updates_section.dart';

/// A part of the settings, with a page of its own.
enum SettingsGroup {
  appearance('Appearance', Icons.palette_outlined),
  sync('Sync & relay', Icons.sync),
  devices('Devices', Icons.devices_other),
  links('Link previews', Icons.link),
  desktop('Desktop', Icons.desktop_windows_outlined),
  logs('Logs', Icons.receipt_long_outlined),
  debug('Debug', Icons.bug_report_outlined),
  updates('Updates', Icons.system_update_outlined),
  about('About', Icons.info_outline),
  leave('Leave stash', Icons.logout);

  final String title;
  final IconData icon;
  const SettingsGroup(this.title, this.icon);

  bool get startsSection => this == logs || this == updates || this == leave;

  /// Groups this platform has.
  static List<SettingsGroup> get shown => [
    for (final group in values)
      if (group != desktop || TrayService.platformHasTray) group,
  ];

  /// What it has to set, without a header. [DevicesPage] scrolls by itself.
  Widget get body => switch (this) {
    appearance => const AppearanceBody(),
    sync => const SyncRelayBody(),
    devices => const DevicesPage(embedded: true),
    links => const _LinkPreviewsSection(),
    desktop => const DesktopBody(),
    logs => const LogsBody(),
    debug => const DebugBody(),
    updates => const UpdatesBody(),
    about => const AboutBody(),
    leave => const LeaveSection(),
  };

  Widget get page => this == devices
      ? const DevicesPage()
      : _SubPage(title: title, child: body);
}

class _SubPage extends StatelessWidget {
  final String title;
  final Widget child;

  const _SubPage({required this.title, required this.child});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: StashAppBar(title: Text(title)),
      body: SingleChildScrollView(child: child),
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
