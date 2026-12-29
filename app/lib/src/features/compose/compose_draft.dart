import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';

import '../../core/services/items_model.dart';
import '../../core/utils/describe_error.dart';
import '../home/note_source.dart';

const _defaultTtl = Duration(days: 1);

/// How long an item can stay before it burns.
const ttlPresets = [Duration(hours: 1), _defaultTtl, Duration(days: 7)];

/// An item being written: text plus attachments, like an email. Whatever
/// shows it owns it, so it can go on in another place.
class ComposeDraft extends ChangeNotifier {
  ComposeDraft({String text = '', this.groupId})
    : _initialText = text,
      text = NoteSourceController(text: text);

  final String _initialText;
  final NoteSourceController text;

  /// The group that was open: written inside it, the item belongs there.
  final String? groupId;

  List<NewAttachment> get files => _files;
  final List<NewAttachment> _files = [];

  /// Each file as its own item in one group, instead of one item with all files.
  bool get separate => _separate && _files.length > 1;
  bool _separate = false;
  set separate(bool value) {
    _separate = value;
    notifyListeners();
  }

  /// Null keeps the item for good.
  Duration? get ttl => _ttl;
  Duration? _ttl;
  set ttl(Duration? value) {
    _ttl = value;
    notifyListeners();
  }

  void burn(bool on) => ttl = on ? _defaultTtl : null;

  bool get busy => _busy;
  bool _busy = false;

  String? get error => _error;
  String? _error;

  bool _disposed = false;

  bool get isEmpty => text.text.trim().isEmpty && _files.isEmpty;

  /// Whether leaving it loses anything. Text it was opened with, as from the
  /// clipboard, doesn't count by itself.
  bool get dirty =>
      !isEmpty &&
      (_files.isNotEmpty || text.text != _initialText || ttl != null);

  void addFiles(Iterable<NewAttachment> files) {
    if (busy) return;
    _files.addAll(files);
    notifyListeners();
  }

  void removeFile(NewAttachment file) {
    _files.remove(file);
    notifyListeners();
  }

  Future<void> pickFiles() async {
    final picked = await FilePicker.pickFiles();
    if (_disposed) return;
    addFiles([
      for (final file in picked)
        NewAttachment.fromFile(
          name: file.name,
          readBytes: file.readAsBytes,
          path: kIsWeb ? null : file.path,
        ),
    ]);
  }

  /// Adds the item. False if that failed, with the reason in [error].
  Future<bool> submit(ItemsModel items) async {
    if (busy) return false;
    if (isEmpty) {
      _error = 'Nothing to add';
      notifyListeners();
      return false;
    }
    _busy = true;
    _error = null;
    notifyListeners();
    try {
      final files = [..._files];
      if (separate) {
        await items.addGroup(
          text: text.text,
          files: files,
          groupId: groupId,
          ttl: ttl,
        );
      } else {
        await items.addItem(
          text: text.text,
          files: files,
          groupId: groupId,
          ttl: ttl,
        );
      }
      return true;
    } catch (e) {
      _error = describeError(e);
      return false;
    } finally {
      _busy = false;
      // Left before it was done.
      if (!_disposed) notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    text.dispose();
    super.dispose();
  }
}
