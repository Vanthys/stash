import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/release_notes.dart';

const _changelog = '''
# Changelog

## [0.3.0](https://github.com/x/y/compare/app-v0.2.0...app-v0.3.0) (2026-11-25)


### ⚠ BREAKING CHANGES

* hide device ids from the relay ([#164](https://github.com/x/y/issues/164))

### Features

* hide device ids from the relay ([#164](https://github.com/x/y/issues/164)) ([547acdc](https://github.com/x/y/commit/547acdc))
* add a tray icon

### Fixes

* keep pairing secrets ([08fbd4a](https://github.com/x/y/commit/08fbd4a))

## [0.2.0](https://github.com/x/y/compare/app-v0.1.0...app-v0.2.0) (2026-10-31)

### Features

* support macos ([6df3eab](https://github.com/x/y/commit/6df3eab))

## 0.1.0 (2026-10-28)

### Features

* first release
''';

void main() {
  final releases = parseChangelog(_changelog);

  test('parses versions, dates and sections without links', () {
    expect(releases.map((r) => r.version), ['0.3.0', '0.2.0', '0.1.0']);
    expect(releases.first.date, '2026-11-25');
    expect(releases.first.sections.map((s) => s.title), ['Features', 'Fixes']);
    expect(releases.first.sections.first.entries, [
      'Hide device ids from the relay',
      'Add a tray icon',
    ]);
    expect(releases.first.sections.last.entries, ['Keep pairing secrets']);
  });

  test('breaking changes only set the flag', () {
    expect(releases.first.breaking, isTrue);
    expect(releases[1].breaking, isFalse);
  });

  test('compares versions numerically and ignores suffixes', () {
    expect(compareVersions('0.10.0', '0.9.9'), greaterThan(0));
    expect(compareVersions('0.3.0-dev.4+abc', '0.3.0'), 0);
    expect(compareVersions('1.0.0', '1.0.1'), lessThan(0));
  });

  test('picks the releases since the one last seen', () {
    List<String> since(String? seen, String current) =>
        releasesSince(releases, seen, current).map((r) => r.version).toList();
    expect(since('0.1.0', '0.3.0'), ['0.3.0', '0.2.0']);
    expect(since(null, '0.3.0'), ['0.3.0']);
    expect(since('0.2.0', '0.2.0'), isEmpty);
    // A build newer than its changelog shows what it has.
    expect(since('0.1.0', '0.2.5'), ['0.2.0']);
  });

  test('the bundled changelog parses', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    final bundled = await loadReleaseNotes();
    expect(bundled, isNotEmpty);
    expect(bundled.first.sections, isNotEmpty);
  });
}
