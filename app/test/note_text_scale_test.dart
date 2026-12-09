import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/theme_settings.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('note size steps up, down, stops at the ends and resets', () async {
    final settings = ThemeSettings();
    await settings.stepNoteTextScale(1);
    expect(settings.noteTextScale, 1.1);
    await settings.stepNoteTextScale(-2);
    expect(settings.noteTextScale, 0.9);
    for (var i = 0; i < 20; i++) {
      await settings.stepNoteTextScale(1);
    }
    expect(settings.noteTextScale, ThemeSettings.noteTextScales.last);
    await settings.stepNoteTextScale(0);
    expect(settings.noteTextScale, 1.0);
  });

  test('the note size is kept between launches', () async {
    await ThemeSettings().stepNoteTextScale(2);
    final reloaded = ThemeSettings();
    await reloaded.load();
    expect(reloaded.noteTextScale, 1.25);
  });
}
