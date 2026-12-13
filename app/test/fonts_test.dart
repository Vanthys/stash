import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:stash/src/core/theme.dart';
import 'package:stash/src/core/ui/fonts.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('the theme uses the bundled UI font', () {
    final theme = stashTheme(Brightness.light, Colors.blue);
    expect(theme.textTheme.bodyMedium!.fontFamily, uiFont);
    expect(theme.textTheme.titleLarge!.fontFamily, uiFont);
  });

  test('both fonts are bundled', () async {
    final manifest = await AssetManifest.loadFromAssetBundle(rootBundle);
    final assets = manifest.listAssets();
    expect(assets, contains('assets/fonts/IBMPlexSans-Regular.ttf'));
    expect(assets, contains('assets/fonts/JuliaMono-Regular.ttf'));
  });

  test("the fonts' licenses are on the license page", () async {
    registerFontLicenses();
    final packages = {
      await for (final entry in LicenseRegistry.licenses) ...entry.packages,
    };
    expect(packages, containsAll([uiFont, monoFont]));
  });
}
