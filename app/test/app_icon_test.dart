import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/theme_settings.dart';

/// Every accent needs an icon from tool/icons/generate.dart and a launcher
/// entry on each platform; these catch an accent added in one place only.
void main() {
  final manifest = File('android/app/src/main/AndroidManifest.xml')
      .readAsStringSync();
  final windowsTable = File('windows/runner/app_icons.h').readAsStringSync();

  for (final accent in AccentColor.values) {
    final name = accent.name;
    final suffix = accent == AccentColor.green ? '' : '_$name';
    final alias = 'Launcher${name[0].toUpperCase()}${name.substring(1)}';

    test('$name has an icon everywhere', () {
      expect(File(accent.iconAsset).existsSync(), isTrue);
      expect(
        File(
          'android/app/src/main/res/mipmap-anydpi-v26/ic_launcher$suffix.xml',
        ).existsSync(),
        isTrue,
      );
      expect(manifest, contains('android:name=".$alias"'));
      expect(manifest, contains('android:icon="@mipmap/ic_launcher$suffix"'));
      expect(windowsTable, contains('{"$name", '));
    });
  }

  test('only the default launcher entry starts enabled', () {
    final enabled = RegExp(
      r'android:name="\.(Launcher\w+)"[^>]*android:enabled="true"',
    ).allMatches(manifest).map((m) => m[1]).toList();
    expect(enabled, ['LauncherGreen']);
  });
}
