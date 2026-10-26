import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/utils/safe_file_name.dart';

void main() {
  test('keeps an ordinary name', () {
    expect(safeFileName('holiday photo.jpg'), 'holiday photo.jpg');
  });

  test('cannot leave the directory', () {
    expect(safeFileName('../../etc/passwd'), '____etc_passwd');
    expect(safeFileName(r'..\..\Windows\win.ini'), '____Windows_win.ini');
    expect(safeFileName('..'), '_');
  });

  test('drops characters Windows refuses', () {
    expect(safeFileName('C:report?.pdf'), 'C_report_.pdf');
    expect(safeFileName('a\u0000b'), 'a_b');
  });

  test('drops trailing dots and spaces, and surrounding whitespace', () {
    expect(safeFileName('report. . '), 'report');
    expect(safeFileName('  notes.txt'), 'notes.txt');
  });

  test('falls back when nothing is left', () {
    expect(safeFileName(''), 'attachment');
    expect(safeFileName('   '), 'attachment');
    expect(safeFileName('.'), 'attachment');
  });
}
