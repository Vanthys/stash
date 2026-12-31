import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/platform.dart';
import '../../core/ui/shortcuts.dart';
import '../home/group_card.dart' show groupTitle;
import '../home/item_viewer.dart' show NoteTextScale;
import '../home/note_source.dart';
import 'burn_picker.dart';
import 'compose_draft.dart';

// What the pane and the sheet for a new item share. They rebuild these when
// the draft changes.

/// Names the group the item goes in, unless [namesPlace] says that the group
/// whose cards are shown is already named.
String composeTitle(
  BuildContext context,
  ComposeDraft draft, {
  bool namesPlace = false,
}) {
  final groupId = draft.groupId;
  if (groupId == null) return 'New item';
  final members = context.select<ItemsModel, List<ItemView>?>(
    (items) => namesPlace && items.query.groupId == groupId
        ? null
        : items.groups[groupId],
  );
  return members == null ? 'New item' : 'New item in ${groupTitle(members)}';
}

Future<void> submitDraft(
  BuildContext context,
  ComposeDraft draft, {
  required VoidCallback onAdded,
}) async {
  if (draft.busy || draft.isEmpty) return;
  final added = await draft.submit(context.read<ItemsModel>());
  if (added && context.mounted) onAdded();
}

class ComposeAddButton extends StatelessWidget {
  final ComposeDraft draft;
  final VoidCallback onPressed;

  const ComposeAddButton({
    super.key,
    required this.draft,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) => draft.busy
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
              onPressed: draft.isEmpty ? null : onPressed,
              child: const Text('Add'),
            ),
          ),
        );
}

/// The text, without a frame. Fills its place if it [expands].
class ComposeField extends StatelessWidget {
  final ComposeDraft draft;
  final bool expands;

  const ComposeField({super.key, required this.draft, this.expands = false});

  @override
  Widget build(BuildContext context) => NoteTextScale(
    child: NoteSourceField(
      controller: draft.text,
      child: TextField(
        controller: draft.text,
        inputFormatters: const [ListContinuation(), PasteAsMarkdown()],
        autofocus: true,
        style: isDesktop ? Theme.of(context).textTheme.bodyMedium : null,
        enabled: !draft.busy,
        expands: expands,
        maxLines: null,
        keyboardType: TextInputType.multiline,
        textAlignVertical: TextAlignVertical.top,
        decoration: const InputDecoration.collapsed(
          hintText: 'Write a note or paste a link…',
        ),
      ),
    ),
  );
}

/// The attachments and what else can be set for the item.
class ComposeOptions extends StatelessWidget {
  final ComposeDraft draft;

  const ComposeOptions({super.key, required this.draft});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final chipColor = theme.colorScheme.surfaceContainerHigh;
    final busy = draft.busy;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (draft.files.isNotEmpty)
          ConstrainedBox(
            // Many files scroll, so the text keeps its room. Cuts a row in
            // half, to show there is more.
            constraints: const BoxConstraints(maxHeight: 140),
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
