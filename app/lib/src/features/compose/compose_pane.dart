import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/ui/shortcuts.dart';
import '../home/home_drop_target.dart';
import '../home/viewer_frame.dart';
import 'compose_draft.dart';
import 'compose_parts.dart';

/// A new item, in any [frame]. The text gets all the room, as in an edit.
class ComposePane extends StatelessWidget {
  final ComposeDraft draft;
  final ViewerFrame frame;

  /// Called once the item is added.
  final VoidCallback onAdded;

  /// Around the text. Its sides also apply to the options below.
  final EdgeInsets textPadding;

  /// Whether the header already names the group whose cards are shown.
  final bool namesPlace;

  const ComposePane({
    super.key,
    required this.draft,
    required this.frame,
    required this.onAdded,
    required this.textPadding,
    this.namesPlace = false,
  });

  @override
  Widget build(BuildContext context) {
    void submit() => submitDraft(context, draft, onAdded: onAdded);
    return ListenableBuilder(
      listenable: draft,
      builder: (context, _) => CallbackShortcuts(
        bindings: {
          commandKey(LogicalKeyboardKey.enter): submit,
          commandKey(LogicalKeyboardKey.keyS): submit,
        },
        child: FileDropTarget(
          label: 'Drop to attach',
          onDrop: draft.addFiles,
          child: frame(
            context,
            ViewerBar(
              title: Text(
                composeTitle(context, draft, namesPlace: namesPlace),
                overflow: TextOverflow.ellipsis,
              ),
              actions: [
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: ComposeAddButton(draft: draft, onPressed: submit),
                ),
              ],
            ),
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  child: Padding(
                    padding: textPadding + const EdgeInsets.only(top: 8),
                    child: ComposeField(draft: draft, expands: true),
                  ),
                ),
                const Divider(height: 1),
                Padding(
                  padding: EdgeInsets.fromLTRB(
                    textPadding.left,
                    8,
                    textPadding.right,
                    8,
                  ),
                  child: ComposeOptions(draft: draft),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
