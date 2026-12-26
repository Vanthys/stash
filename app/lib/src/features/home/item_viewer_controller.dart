import 'package:material_ui/material_ui.dart';

import '../../core/ui/confirm.dart';
import 'note_source.dart';

/// The edit in progress in an item viewer. Whatever shows the viewer owns it,
/// so the edit can outlive one viewer and go on in another.
class ItemViewerController extends ChangeNotifier {
  NoteSourceController? _text;
  String _base = '';

  /// Null while not editing.
  NoteSourceController? get text => _text;

  /// The text the edit started from. Compared on save to detect a concurrent
  /// edit from another device.
  String get base => _base;

  bool get editing => _text != null;
  bool get dirty => editing && _text!.text != _base;

  void startEditing(String text) {
    if (editing) return;
    _base = text;
    _text = NoteSourceController(text: text)..addListener(notifyListeners);
    notifyListeners();
  }

  void stopEditing() {
    final text = _text;
    if (text == null) return;
    _text = null;
    text.removeListener(notifyListeners);
    notifyListeners();
    // Disposed after the frame, once the TextField using it is gone.
    WidgetsBinding.instance.addPostFrameCallback((_) => text.dispose());
  }

  /// Ends the edit, asking first if that loses changes. False if it goes on.
  Future<bool> leaveEditing(BuildContext context) async {
    if (dirty) {
      final discard = await confirm(
        context,
        title: 'Discard changes?',
        content: 'Your edits will be lost.',
        confirmLabel: 'Discard',
      );
      if (!discard || !context.mounted) return false;
    }
    stopEditing();
    return true;
  }

  @override
  void dispose() {
    _text?.dispose();
    super.dispose();
  }
}
