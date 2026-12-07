import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Written by release-please (`changelog-path` in release-please-config.json).
const changelogAsset = 'assets/CHANGELOG.md';

const _seenKey = 'stash.release_notes_seen';

class ReleaseSection {
  final String title;
  final List<String> entries;

  const ReleaseSection(this.title, this.entries);
}

class Release {
  final String version;
  final String? date;

  /// Has a protocol change, so devices on older versions stop syncing with it.
  final bool breaking;
  final List<ReleaseSection> sections;

  const Release(this.version, this.date, this.breaking, this.sections);
}

final _heading = RegExp(
  r'^## \[?(\d+\.\d+\.\d+[^\]\s]*)\]?(?:\([^)]*\))?(?:\s+\((\d{4}-\d{2}-\d{2})\))?',
);
// " ([#123](url))" and " ([abc1234](url))" after an entry.
final _links = RegExp(r'\s*\(\[[^\]]*\]\([^)]*\)\)');

/// Newest first, as release-please writes them. Breaking changes repeat the
/// features they belong to, so they only set [Release.breaking].
List<Release> parseChangelog(String source) {
  final releases = <Release>[];
  String? version;
  String? date;
  var breaking = false;
  var sections = <ReleaseSection>[];
  List<String>? entries;

  void finish() {
    if (version != null) {
      releases.add(Release(version, date, breaking, sections));
    }
  }

  for (final line in source.replaceAll('\r\n', '\n').split('\n')) {
    final heading = _heading.firstMatch(line);
    if (heading != null) {
      finish();
      version = heading.group(1);
      date = heading.group(2);
      breaking = false;
      sections = [];
      entries = null;
    } else if (line.startsWith('### ') && version != null) {
      final title = line.substring(4).trim();
      if (title.contains('BREAKING')) {
        breaking = true;
        entries = null;
      } else {
        entries = [];
        sections.add(ReleaseSection(title, entries));
      }
    } else if (line.startsWith('* ') && entries != null) {
      final text = line.substring(2).replaceAll(_links, '').trim();
      if (text.isNotEmpty) {
        entries.add(text[0].toUpperCase() + text.substring(1));
      }
    }
  }
  finish();
  return releases;
}

/// Compares `major.minor.patch`, ignoring any `-pre` or `+build` suffix.
int compareVersions(String a, String b) {
  List<int> parts(String v) => v
      .split(RegExp(r'[-+]'))
      .first
      .split('.')
      .map((p) => int.tryParse(p) ?? 0)
      .toList();
  final x = parts(a), y = parts(b);
  for (var i = 0; i < 3; i++) {
    final d = (i < x.length ? x[i] : 0).compareTo(i < y.length ? y[i] : 0);
    if (d != 0) return d;
  }
  return 0;
}

/// Releases after [seen] up to [current]. Without [seen], just [current].
List<Release> releasesSince(
  List<Release> releases,
  String? seen,
  String current,
) => [
  for (final r in releases)
    if (compareVersions(r.version, current) <= 0 &&
        (seen == null
            ? compareVersions(r.version, current) == 0
            : compareVersions(r.version, seen) > 0))
      r,
];

Future<List<Release>> loadReleaseNotes() async =>
    parseChangelog(await rootBundle.loadString(changelogAsset));

Future<String?> releaseNotesSeen() async =>
    (await SharedPreferences.getInstance()).getString(_seenKey);

Future<void> markReleaseNotesSeen(String version) async =>
    (await SharedPreferences.getInstance()).setString(_seenKey, version);
