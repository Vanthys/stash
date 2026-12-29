import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/platform.dart';
import '../../core/ui/shortcuts.dart';
import '../home/group_card.dart' show groupTitle;
import '../home/home_drop_target.dart';
import '../home/item_viewer.dart' show NoteTextScale;
import '../home/note_source.dart';
import '../home/viewer_frame.dart';
import 'burn_picker.dart';
import 'compose_draft.dart';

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

  Future<void> _submit(BuildContext context) async {
    if (draft.busy || draft.isEmpty) return;
    final added = await draft.submit(context.read<ItemsModel>());
    if (added && context.mounted) onAdded();
  }

  String _title(BuildContext context) {
    final groupId = draft.groupId;
    if (groupId == null) return 'New item';
    final members = context.select<ItemsModel, List<ItemView>?>(
      (items) => namesPlace && items.query.groupId == groupId
          ? null
          : items.groups[groupId],
    );
    return members == null ? 'New item' : 'New item in ${groupTitle(members)}';
  }

  @override
  Widget build(BuildContext context) {
    void submit() => _submit(context);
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
              title: Text(_title(context), overflow: TextOverflow.ellipsis),
              actions: [
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: _addButton(submit),
                ),
              ],
            ),
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  child: Padding(
                    padding: textPadding + const EdgeInsets.only(top: 8),
                    child: _field(context),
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
                  child: _options(context),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _addButton(VoidCallback submit) => draft.busy
      ? const Padding(
          padding: EdgeInsets.all(12),
          child: SizedBox.square(
            dimension: 20,
            child: CircularProgressIndicator(strokeWidth: 2),
          ),
        )
      : Tooltip(
          message: commandLabel('Enter'),
          child: ListenableBuilder(
            listenable: draft.text,
            builder: (context, _) => FilledButton(
              onPressed: draft.isEmpty ? null : submit,
              child: const Text('Add'),
            ),
          ),
        );

  Widget _field(BuildContext context) => NoteTextScale(
    child: NoteSourceField(
      controller: draft.text,
      child: TextField(
        controller: draft.text,
        inputFormatters: const [ListContinuation(), PasteAsMarkdown()],
        autofocus: true,
        style: isDesktop ? Theme.of(context).textTheme.bodyMedium : null,
        enabled: !draft.busy,
        expands: true,
        maxLines: null,
        keyboardType: TextInputType.multiline,
        textAlignVertical: TextAlignVertical.top,
        decoration: const InputDecoration.collapsed(
          hintText: 'Write a note or paste a link…',
        ),
      ),
    ),
  );

  Widget _options(BuildContext context) {
    final theme = Theme.of(context);
    final chipColor = theme.colorScheme.surfaceContainerHigh;
    final busy = draft.busy;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (draft.files.isNotEmpty)
          ConstrainedBox(
            // Many files scroll, so the text keeps its room.
            constraints: const BoxConstraints(maxHeight: 120),
            child: SingleChildScrollView(
              child: Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    for (final file in draft.files)
                      InputChip(
                        backgroundColor: chipColor,
                        avatar: const Icon(Icons.attach_file, size: 18),
                        label: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 240),
                          child: Text(
                            file.name,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        onDeleted: busy ? null : () => draft.removeFile(file),
                      ),
                  ],
                ),
              ),
            ),
          ),
        if (draft.error case final error?)
          Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: Text(
              error,
              style: TextStyle(color: theme.colorScheme.error),
            ),
          ),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            ActionChip(
              avatar: const Icon(Icons.attach_file, size: 18),
              label: Text(draft.files.isEmpty ? 'Attach files' : 'Attach more'),
              backgroundColor: chipColor,
              onPressed: busy ? null : draft.pickFiles,
            ),
            BurnChip(draft: draft),
            if (draft.files.length > 1)
              Tooltip(
                message: 'Each file becomes its own item, grouped together',
                child: FilterChip(
                  label: const Text('Separate items'),
                  backgroundColor: chipColor,
                  selected: draft.separate,
                  onSelected: busy ? null : (on) => draft.separate = on,
                ),
              ),
          ],
        ),
      ],
    );
  }
}
