import 'package:material_ui/material_ui.dart';
import 'package:package_info_plus/package_info_plus.dart';

import '../../core/services/release_notes.dart';
import '../../core/widgets/title_bar.dart';

/// After an update, shows the notes of the releases since the last one seen.
/// A fresh install marks its version seen during onboarding instead.
Future<void> showWhatsNewIfUpdated(BuildContext context) async {
  try {
    final current = (await PackageInfo.fromPlatform()).version;
    final seen = await releaseNotesSeen();
    if (seen != null && compareVersions(current, seen) <= 0) return;
    await markReleaseNotesSeen(current);
    final releases = releasesSince(await loadReleaseNotes(), seen, current);
    if (releases.isEmpty || !context.mounted) return;
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text("What's new in ${releases.first.version}"),
        content: SizedBox(
          width: 480,
          child: SingleChildScrollView(child: ReleaseNotes(releases)),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('OK'),
          ),
        ],
      ),
    );
  } catch (_) {
    // Release notes are a nicety; never block startup on them.
  }
}

/// Marks the running version seen, so a fresh install shows no notes.
Future<void> markCurrentReleaseSeen() async {
  try {
    await markReleaseNotesSeen((await PackageInfo.fromPlatform()).version);
  } catch (_) {}
}

class ReleaseNotes extends StatelessWidget {
  final List<Release> releases;

  const ReleaseNotes(this.releases, {super.key});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final text = theme.textTheme;
    final single = releases.length == 1;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final release in releases) ...[
          if (!single)
            Padding(
              padding: const EdgeInsets.only(top: 12, bottom: 4),
              child: Text(
                release.date == null
                    ? release.version
                    : '${release.version} · ${release.date}',
                style: text.titleMedium,
              ),
            ),
          if (release.breaking)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 4),
              child: Text(
                'Devices on older versions stop syncing with this one. Update them all.',
                style: text.bodyMedium?.copyWith(
                  color: theme.colorScheme.error,
                ),
              ),
            ),
          for (final section in release.sections)
            if (section.entries.isNotEmpty) ...[
              Padding(
                padding: const EdgeInsets.only(top: 8, bottom: 2),
                child: Text(section.title, style: text.titleSmall),
              ),
              for (final entry in section.entries)
                Padding(
                  padding: const EdgeInsets.only(left: 4, top: 2),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('•  ', style: text.bodyMedium),
                      Expanded(child: Text(entry, style: text.bodyMedium)),
                    ],
                  ),
                ),
            ],
        ],
      ],
    );
  }
}

/// Every release, from the About page.
class ReleaseNotesPage extends StatelessWidget {
  const ReleaseNotesPage({super.key});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: const StashAppBar(title: Text("What's new")),
      body: FutureBuilder<List<Release>>(
        future: loadReleaseNotes(),
        builder: (context, snapshot) {
          final releases = snapshot.data;
          if (releases == null) {
            return snapshot.hasError
                ? const Center(child: Text('No release notes in this build'))
                : const Center(child: CircularProgressIndicator());
          }
          return SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
            child: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 640),
                child: ReleaseNotes(releases),
              ),
            ),
          );
        },
      ),
    );
  }
}
