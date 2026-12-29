import 'package:flutter/widgets.dart';

/// How round things are, by what they are. The theme gives these to buttons,
/// fields, chips, cards, menus and dialogs, so only other shapes need them.
abstract final class Corners {
  /// Small parts of something else: thumbnails, badges, labels.
  static const part = BorderRadius.all(Radius.circular(4));

  /// What is clicked or typed in, and boxes in a text.
  static const control = BorderRadius.all(Radius.circular(8));

  /// What holds content or floats over it: cards, menus, messages.
  static const surface = BorderRadius.all(Radius.circular(12));

  /// What takes over the window: dialogs, sheets, panes.
  static const window = BorderRadius.all(Radius.circular(16));

  /// An outline around a card, past its margin of 4.
  static const aroundCard = BorderRadius.all(Radius.circular(16));
}
