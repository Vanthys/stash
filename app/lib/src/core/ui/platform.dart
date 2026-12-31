import 'dart:io';

import 'package:flutter/foundation.dart';

// isDesktop follows defaultTargetPlatform, which tests and debug overrides
// can change: use it for how the UI looks. hostIsDesktop and
// hostIsMobile ask the real OS: use them for native plugins and OS behaviour.

/// What to call pressing something, as a finger or a mouse does it.
String get tapVerb => isDesktop ? 'click' : 'tap';
String get tapVerbCapital => isDesktop ? 'Click' : 'Tap';

/// Windows, Linux or macOS, not the web.
bool get isDesktop =>
    !kIsWeb &&
    switch (defaultTargetPlatform) {
      TargetPlatform.windows ||
      TargetPlatform.linux ||
      TargetPlatform.macOS => true,
      _ => false,
    };

/// Running on Windows, Linux or macOS, whatever the UI pretends to be.
bool get hostIsDesktop =>
    !kIsWeb && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);

/// Running on Android or iOS, whatever the UI pretends to be.
bool get hostIsMobile => !kIsWeb && (Platform.isAndroid || Platform.isIOS);
