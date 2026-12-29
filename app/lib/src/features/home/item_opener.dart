import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/snack.dart';
import '../compose/compose_draft.dart';
import 'item_viewer_controller.dart';

/// What is shown over or next to the cards. Lives as long as it's open,
/// wherever it's shown meanwhile.
sealed class Opened {
  /// Asks first if closing it loses anything. False if it stays.
  Future<bool> leave(BuildContext context);

  void dispose();
}

class OpenedItem extends Opened {
  final ItemView item;

  /// Just its one attachment, without the item's text and status around it.
  final bool attachmentOnly;

  final edit = ItemViewerController();

  OpenedItem(this.item, {required this.attachmentOnly});

  @override
  Future<bool> leave(BuildContext context) => edit.leaveEditing(context);

  @override
  void dispose() => edit.dispose();
}

/// A new item being written.
class OpenedDraft extends Opened {
  final ComposeDraft draft;

  OpenedDraft(this.draft);

  @override
  Future<bool> leave(BuildContext context) async {
    // It may still fail, and then this is the only copy.
    if (draft.busy) {
      context.showSnack('Still adding this item');
      return false;
    }
    if (!draft.dirty) return true;
    return await confirm(
          context,
          title: 'Discard this item?',
          content: "It hasn't been added yet.",
          confirmLabel: 'Discard',
        ) &&
        context.mounted;
  }

  @override
  void dispose() => draft.dispose();
}

/// Which item the desktop layout has open.
class ItemOpener extends ChangeNotifier {
  /// Off in narrow windows, where items open in pages of their own.
  bool enabled = false;

  Opened? get current => _current;
  Opened? _current;

  /// The open item, or null if it's a new one or nothing.
  ItemView? get currentItem => switch (_current) {
    OpenedItem(:final item) => item,
    _ => null,
  };

  /// Replaces the open item, asking first if that loses an edit.
  Future<void> open(
    BuildContext context,
    ItemView item, {
    required bool attachmentOnly,
    bool edit = false,
  }) async {
    var opened = switch (_current) {
      final OpenedItem current
          when current.item.id == item.id &&
              current.attachmentOnly == attachmentOnly =>
        current,
      _ => null,
    };
    if (opened == null) {
      if (!await _leave(context)) return;
      _show(opened = OpenedItem(item, attachmentOnly: attachmentOnly));
    }
    if (edit && context.mounted) {
      // [item] goes stale on edits.
      final latest = context.read<ItemsModel>().itemById(item.id) ?? item;
      opened.edit.startEditing(latest.text);
    }
  }

  /// Starts a new item with [text], unless one is already open.
  Future<void> compose(BuildContext context, {String text = ''}) async {
    if (_current is OpenedDraft || !await _leave(context)) return;
    if (!context.mounted) return;
    final groupId = context.read<ItemsModel>().query.groupId;
    _show(OpenedDraft(ComposeDraft(text: text, groupId: groupId)));
  }

  /// Closes what's open without asking, once there's nothing to lose.
  void done() => _show(null);

  Future<void> close(BuildContext context) async {
    if (await _leave(context)) _show(null);
  }

  Future<bool> _leave(BuildContext context) async =>
      await _current?.leave(context) ?? true;

  void _show(Opened? next) {
    final previous = _current;
    if (previous == next) return;
    _current = next;
    notifyListeners();
    // Once the viewer using it is gone.
    if (previous != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => previous.dispose());
    }
  }

  @override
  void dispose() {
    _current?.dispose();
    super.dispose();
  }
}
