import 'package:flutter/material.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../rust_api.dart';

const _sourceUrl = 'https://github.com/vanthys/stash';

class AboutBody extends StatefulWidget {
  const AboutBody({super.key});

  @override
  State<AboutBody> createState() => _AboutBodyState();
}

class _AboutBodyState extends State<AboutBody> {
  String? _version;
  int? _protocol;

  @override
  void initState() {
    super.initState();
    PackageInfo.fromPlatform().then((info) {
      if (mounted) {
        setState(() => _version = '${info.version} (${info.buildNumber})');
      }
    }, onError: (_) {});
    // Wrapped so a missing Rust library (widget tests) fails into onError.
    Future(protocolVersion).then((protocol) {
      if (mounted) setState(() => _protocol = protocol);
    }, onError: (_) {});
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final text = Theme.of(context).textTheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.all(16),
          child: Row(
            children: [
              Icon(Icons.inventory_2_outlined, size: 48, color: scheme.primary),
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
                    if (_protocol != null)
                      Text('Protocol $_protocol', style: text.bodySmall),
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
          subtitle: const Text('Flutter and Dart packages used by this app'),
          onTap: () => showLicensePage(
            context: context,
            applicationName: 'Stash',
            applicationVersion: _version,
            applicationIcon: Padding(
              padding: const EdgeInsets.all(8),
              child: Icon(
                Icons.inventory_2_outlined,
                size: 48,
                color: scheme.primary,
              ),
            ),
          ),
        ),
      ],
    );
  }
}
