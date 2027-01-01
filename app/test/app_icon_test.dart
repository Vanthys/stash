import 'dart:io';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/icon/design.dart' show iconPresets;
import 'package:stash/src/core/icon/render.dart';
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

  test('the icon presets are the accents, green first', () {
    expect(
      [for (final (name, _) in iconPresets) name],
      [
        AccentColor.green.name,
        for (final a in AccentColor.values)
          if (a != AccentColor.green) a.name,
      ],
    );
  });

  test('only the default launcher entry starts enabled', () {
    final enabled = RegExp(
      r'android:name="\.(Launcher\w+)"[^>]*android:enabled="true"',
    ).allMatches(manifest).map((m) => m[1]).toList();
    expect(enabled, ['LauncherGreen']);
  });

  test('no launcher entry starts MainActivity directly', () {
    // Android would close the app when an icon change disables the entry.
    final targets = RegExp(r'android:targetActivity="([^"]+)"')
        .allMatches(manifest)
        .map((m) => m[1])
        .toSet();
    expect(targets, {'.ForwardActivity'});
  });

  test('flutter run can start MainActivity whichever icon is chosen', () {
    final activity = RegExp(
      r'<activity\s[^>]*android:name="\.MainActivity".*?</activity>',
      dotAll: true,
    ).firstMatch(manifest)![0]!;
    // `flutter run` launches this rather than an alias that may be disabled.
    expect(activity, contains('android.intent.category.LAUNCHER'));
    expect(activity, contains('<data android:scheme="stash-launch"/>'));
  });

  group('closest accent', () {
    test('picks each accent for its own seed', () {
      for (final accent in AccentColor.values) {
        expect(AccentColor.closestTo(accent.seed), accent);
      }
    });

    test('picks by hue', () {
      expect(
        AccentColor.closestTo(const Color(0xFF3B5BDB)),
        AccentColor.indigo,
      );
      expect(AccentColor.closestTo(const Color(0xFF2E7D32)), AccentColor.green);
    });

    test('picks neutral for greys', () {
      expect(
        AccentColor.closestTo(const Color(0xFF6E7072)),
        AccentColor.neutral,
      );
    });
  });

  test('ico header lists each PNG', () {
    final small = Uint8List.fromList([1, 2, 3]);
    final large = Uint8List.fromList([4, 5]);
    final ico = ByteData.sublistView(icoFromPngs([(16, small), (256, large)]));
    expect(ico.getUint16(2, Endian.little), 1);
    expect(ico.getUint16(4, Endian.little), 2);
    expect(ico.getUint8(6), 16);
    expect(ico.getUint8(6 + 16), 0); // 256
    final offset = ico.getUint32(6 + 16 + 12, Endian.little);
    expect(ico.lengthInBytes, offset + 2);
    expect(ico.getUint8(offset), 4);
  });
}
