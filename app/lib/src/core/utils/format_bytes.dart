/// "512 B" / "3.4 KB" / "1.2 MB" / "2.0 GB" — binary (1024) units, one
/// decimal place once we're past bytes.
String formatBytes(int bytes) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  double value = bytes.toDouble();
  var unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return unit == 0 ? '$bytes ${units[unit]}' : '${value.toStringAsFixed(1)} ${units[unit]}';
}
