import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import 'item_viewer_controller.dart';

/// An item shown over or next to the cards.
class OpenedItem {
  final ItemView item;

  /// Just its one attachment, without the item's text and status around it.
  final bool attachmentOnly;

  /// Lives as long as the item is open, wherever it's shown meanwhile.
  final edit = ItemViewerController();

  OpenedItem(this.item, {required this.attachmentOnly});
}

/// Which item the desktop layout has open.
class ItemOpener extends ChangeNotifier {
  /// Off in narrow windows, where items open in pages of their own.
  bool enabled = false;

  OpenedItem? get current => _current;
  OpenedItem? _current;

  /// Replaces the open item, asking first if that loses an edit.
  Future<void> open(
    BuildContext context,
    ItemView item, {
    required bool attachmentOnly,
    bool edit = false,
  }) async {
    final current = _current;
    final same =
        current?.item.id == item.id &&
        current?.attachmentOnly == attachmentOnly;
    if (!same) {
      if (!await _leave(context)) return;
      _show(OpenedItem(item, attachmentOnly: attachmentOnly));
    }
    if (edit && context.mounted) {
      // [item] goes stale on edits.
      final latest = context.read<ItemsModel>().itemById(item.id) ?? item;
      _current!.edit.startEditing(latest.text);
    }
  }

  Future<void> close(BuildContext context) async {
    if (await _leave(context)) _show(null);
  }

  Future<bool> _leave(BuildContext context) async =>
      await _current?.edit.leaveEditing(context) ?? true;

  void _show(OpenedItem? next) {
    final previous = _current;
    if (previous == next) return;
    _current = next;
    notifyListeners();
    // Once the viewer using it is gone.
    if (previous != null) {
      WidgetsBinding.instance.addPostFrameCallback(
        (_) => previous.edit.dispose(),
      );
    }
  }

  @override
  void dispose() {
    _current?.edit.dispose();
    super.dispose();
  }
}
