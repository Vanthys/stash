import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import 'group_card.dart';

/// Groups [dragged] with [target], with a way back.
Future<void> groupItems(
  BuildContext context,
  ItemView dragged,
  ItemView target,
) async {
  final model = context.read<ItemsModel>();
  final messenger = ScaffoldMessenger.of(context);
  final joined = model.groupOf(target);
  final GroupMove move;
  try {
    move = await model.groupWith(dragged, target);
  } catch (e) {
    _showFailure(messenger, e);
    return;
  }
  _report(
    messenger,
    model,
    move,
    joined == null
        ? 'Grouped'
        : 'Moved to ${groupTitle(model.itemsInGroup(joined))}',
  );
}

/// Takes [item] out of its group, with a way back.
void ungroupItem(BuildContext context, ItemView item) {
  final model = context.read<ItemsModel>();
  _report(
    ScaffoldMessenger.of(context),
    model,
    model.setItemsGroup([item.id], null),
    'Removed from group',
  );
}

void _report(
  ScaffoldMessengerState messenger,
  ItemsModel model,
  GroupMove move,
  String message,
) {
  if (move.changes.isEmpty) return;
  messenger
    ..clearSnackBars()
    ..showSnackBar(
      SnackBar(
        content: Text(message, maxLines: 1, overflow: TextOverflow.ellipsis),
        // A snackbar with an action stays until dismissed, unless told otherwise.
        persist: false,
        action: SnackBarAction(
          label: 'Undo',
          onPressed: () => _reportFailure(messenger, model.undoMove(move)),
        ),
      ),
    );
  _reportFailure(messenger, move);
}

void _reportFailure(ScaffoldMessengerState messenger, GroupMove move) =>
    unawaited(move.stored.catchError((Object e) => _showFailure(messenger, e)));

void _showFailure(ScaffoldMessengerState messenger, Object error) {
  if (!messenger.mounted) return;
  messenger
    ..clearSnackBars()
    ..showSnackBar(
      SnackBar(
        content: Text("Couldn't move the item: ${describeError(error)}"),
      ),
    );
}
