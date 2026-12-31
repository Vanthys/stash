import 'package:material_ui/material_ui.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/services/stash_service.dart';
import '../../core/widgets/app_logo.dart';
import 'updates_section.dart';
import 'whats_new.dart';

const _sourceUrl = 'https://github.com/vanthys/stash';

class AboutBody extends StatefulWidget {
  const AboutBody({super.key});

  @override
  State<AboutBody> createState() => _AboutBodyState();
}

class _AboutBodyState extends State<AboutBody> {
  String? _version;

  @override
  void initState() {
    super.initState();
    PackageInfo.fromPlatform().then((info) {
      if (mounted) {
        setState(() => _version = '${info.version} (${info.buildNumber})');
      }
    }, onError: (_) {});
  }

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    final protocol = context.select<StashService, int?>(
      (s) => s.protocolVersion,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.all(16),
          child: Row(
            children: [
              const AppLogo(size: 48),
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('Stash', style: text.headlineSmall),
                    Text(
                      _version == null ? '' : 'Version $_version',
                      style: text.bodyMedium,
                    ),
                    if (protocol != null)
                      Text('Protocol $protocol', style: text.bodySmall),
                  ],
                ),
              ),
            ],
          ),
        ),
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 16),
          child: Text(
            'Notes, links and small files, end-to-end encrypted and synced between your own devices. '
            'A relay only ever sees ciphertext.',
          ),
        ),
        const SizedBox(height: 8),
        const UpdatesBody(),
        ListTile(
          leading: const Icon(Icons.new_releases_outlined),
          title: const Text("What's new"),
          subtitle: const Text('Changes in each release'),
          onTap: () => Navigator.of(
            context,
          ).push(MaterialPageRoute(builder: (_) => const ReleaseNotesPage())),
        ),
        ListTile(
          leading: const Icon(Icons.code),
          title: const Text('Source code'),
          subtitle: const Text(_sourceUrl),
          onTap: () => launchUrl(
            Uri.parse(_sourceUrl),
            mode: LaunchMode.externalApplication,
          ),
        ),
        ListTile(
          leading: const Icon(Icons.description_outlined),
          title: const Text('Open source licenses'),
          subtitle: const Text(
            'Flutter, Dart and Rust packages used by this app',
          ),
          onTap: () => showLicensePage(
            context: context,
            applicationName: 'Stash',
            applicationVersion: _version,
            applicationIcon: const Padding(
              padding: EdgeInsets.all(8),
              child: AppLogo(size: 48),
            ),
          ),
        ),
      ],
    );
  }
}
