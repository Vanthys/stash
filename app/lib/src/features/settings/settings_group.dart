import 'package:material_ui/material_ui.dart';

import '../../core/services/tray_service.dart';
import '../../core/widgets/title_bar.dart';
import '../devices/nodes.dart';
import 'about_section.dart';
import 'appearance_section.dart';
import 'debug_section.dart';
import 'desktop_section.dart';
import 'logs_section.dart';
import 'sync_section.dart';

/// A part of the settings, with a page of its own.
enum SettingsGroup {
  appearance('Appearance', Icons.palette_outlined),
  sync('Sync & relay', Icons.sync),
  devices('Devices', Icons.devices_other),
  desktop('Desktop', Icons.desktop_windows_outlined),
  troubleshooting('Troubleshooting', Icons.bug_report_outlined),
  about('About', Icons.info_outline);

  final String title;
  final IconData icon;
  const SettingsGroup(this.title, this.icon);

  bool get startsSection => this == troubleshooting;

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
    desktop => const DesktopBody(),
    troubleshooting => const Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [DebugBody(), Divider(height: 1), LogsBody()],
    ),
    about => const AboutBody(),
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
