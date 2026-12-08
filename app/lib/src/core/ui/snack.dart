import 'package:material_ui/material_ui.dart';

extension ShowSnack on BuildContext {
  /// Shows [message] in a snackbar. Does nothing once the widget is gone.
  void showSnack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(this).showMessage(message);
  }
}

extension ShowMessage on ScaffoldMessengerState {
  /// For a messenger kept across an `await`, when the context may be gone.
  void showMessage(String message) =>
      showSnackBar(SnackBar(content: Text(message)));
}
