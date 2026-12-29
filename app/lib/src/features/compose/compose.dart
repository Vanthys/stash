import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../home/note_source.dart';
import 'burn_picker.dart';
import 'compose_draft.dart';

/// Whether a compose sheet is showing, so the tray and paste don't stack a
/// second one.
bool get composeSheetOpen => _openSheets > 0;
int _openSheets = 0;

/// Opens compose, with [text] already filled in.
Future<void> showComposeSheet(BuildContext context, {String text = ''}) async {
  _openSheets++;
  try {
    await showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (_) => _ComposeSheet(
        initialText: text,
        groupId: context.read<ItemsModel>().query.groupId,
      ),
    );
  } finally {
    _openSheets--;
  }
}

/// A note, a link, files, or any mix: text plus attachments, like an email.
class _ComposeSheet extends StatefulWidget {
  final String initialText;
  final String? groupId;

  const _ComposeSheet({required this.initialText, required this.groupId});

  @override
  State<_ComposeSheet> createState() => _ComposeSheetState();
}

class _ComposeSheetState extends State<_ComposeSheet> {
  late final _draft = ComposeDraft(
    text: widget.initialText,
    groupId: widget.groupId,
  );

  @override
  void dispose() {
    _draft.dispose();
    super.dispose();
  }

  /// Stands for any time that isn't a preset.
  static const _custom = Duration.zero;

  /// Null for the one already chosen.
  Future<void> _chooseTtl(Duration? choice) async {
    final current = _draft.ttl;
    if (choice == null && ttlPresets.contains(current)) return;
    if (choice != null && choice != _custom) {
      _draft.ttl = choice;
      return;
    }
    final ttl = await askTtl(context, initial: current);
    if (ttl != null && mounted) _draft.ttl = ttl;
  }

  Future<void> _submit() async {
    final added = await _draft.submit(context.read<ItemsModel>());
    if (added && mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _draft,
    // Adding may still fail, and then this is the only copy.
    builder: (context, _) =>
        PopScope(canPop: !_draft.busy, child: _form(context)),
  );

  Widget _form(BuildContext context) {
    final ComposeDraft(:files, :ttl, :busy, :error) = _draft;
    return Padding(
      padding: EdgeInsets.only(
        left: 24,
        right: 24,
        top: 24,
        bottom: MediaQuery.of(context).viewInsets.bottom + 24,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('New item', style: Theme.of(context).textTheme.titleLarge),
          const SizedBox(height: 16),
          // Scrolls between the title and Add, so many attachments can't push Add off screen.
          Flexible(
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  NoteSourceField(
                    controller: _draft.text,
                    child: TextField(
                      controller: _draft.text,
                      inputFormatters: const [
                        ListContinuation(),
                        PasteAsMarkdown(),
                      ],
                      minLines: 3,
                      maxLines: 8,
                      autofocus: true,
                      enabled: !busy,
                      decoration: const InputDecoration(
                        hintText: 'Write a note or paste a link…',
                        border: OutlineInputBorder(),
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),
                  if (files.isNotEmpty) ...[
                    Wrap(
                      spacing: 8,
                      runSpacing: 4,
                      children: [
                        for (final file in files)
                          InputChip(
                            avatar: const Icon(Icons.attach_file, size: 18),
                            label: Text(
                              file.name,
                              overflow: TextOverflow.ellipsis,
                            ),
                            onDeleted: busy
                                ? null
                                : () => _draft.removeFile(file),
                          ),
                      ],
                    ),
                    const SizedBox(height: 8),
                  ],
                  Align(
                    alignment: Alignment.centerLeft,
                    child: TextButton.icon(
                      onPressed: busy ? null : _draft.pickFiles,
                      icon: const Icon(Icons.attach_file),
                      label: Text(
                        files.isEmpty ? 'Attach files' : 'Attach more',
                      ),
                    ),
                  ),
                  if (files.length > 1)
                    SwitchListTile(
                      contentPadding: EdgeInsets.zero,
                      title: const Text('Separate items'),
                      subtitle: const Text(
                        'Each file becomes its own item, grouped together',
                      ),
                      value: _draft.separate,
                      onChanged: busy ? null : (on) => _draft.separate = on,
                    ),
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Burn after a while'),
                    subtitle: const Text('Disappears from every device'),
                    value: ttl != null,
                    onChanged: busy ? null : _draft.burn,
                  ),
                  if (ttl != null)
                    SegmentedButton<Duration>(
                      showSelectedIcon: false,
                      // Choosing the custom time again changes it.
                      emptySelectionAllowed: true,
                      segments: [
                        for (final ttl in ttlPresets)
                          ButtonSegment(
                            value: ttl,
                            label: Text(formatTtl(ttl)),
                          ),
                        ButtonSegment(
                          value: _custom,
                          label: Text(
                            ttlPresets.contains(ttl)
                                ? 'Custom'
                                : formatTtl(ttl),
                          ),
                        ),
                      ],
                      selected: {ttlPresets.contains(ttl) ? ttl : _custom},
                      onSelectionChanged: busy
                          ? null
                          : (selection) => _chooseTtl(selection.firstOrNull),
                    ),
                  if (error != null) ...[
                    const SizedBox(height: 8),
                    Text(
                      error,
                      style: TextStyle(
                        color: Theme.of(context).colorScheme.error,
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 16),
          FilledButton(
            onPressed: busy ? null : _submit,
            child: busy
                ? const SizedBox.square(
                    dimension: 20,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Text('Add'),
          ),
        ],
      ),
    );
  }
}
