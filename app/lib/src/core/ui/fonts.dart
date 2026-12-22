import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// The bundled font families, declared in pubspec.yaml. Changing a font is a
/// change there and here.
const uiFont = 'IBM Plex Sans';
const monoFont = 'JuliaMono';

const _licenses = {
  'IBM Plex Sans': 'assets/fonts/IBMPlexSans-OFL.txt',
  // Note math, drawn by the bridge from the font it embeds.
  'IBM Plex Math': 'assets/fonts/IBMPlexMath-OFL.txt',
  'JuliaMono': 'assets/fonts/JuliaMono-OFL.txt',
};

/// Adds the fonts' licenses to the license page, read only once it asks.
void registerFontLicenses() {
  LicenseRegistry.addLicense(() async* {
    for (final MapEntry(key: font, value: asset) in _licenses.entries) {
      yield LicenseEntryWithLineBreaks([
        font,
      ], await rootBundle.loadString(asset));
    }
  });
}
