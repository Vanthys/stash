import 'package:flutter/material.dart';

ThemeData stashTheme(Brightness brightness) {
  return ThemeData(
    brightness: brightness,
    colorScheme: ColorScheme.fromSeed(seedColor: Colors.teal, brightness: brightness),
    useMaterial3: true,
  );
}
