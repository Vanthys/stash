import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../home/note_source.dart';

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
      builder: (_) => _ComposeSheet(initialText: text),
    );
  } finally {
    _openSheets--;
  }
}

/// A note, a link, files, or any mix: text plus attachments, like an email.
class _ComposeSheet extends StatefulWidget {
  final String initialText;

  const _ComposeSheet({this.initialText = ''});

  @override
  State<_ComposeSheet> createState() => _ComposeSheetState();
}

const _defaultTtl = Duration(days: 1);
const _ttlPresets = [
  ('1 hour', Duration(hours: 1)),
  ('1 day', _defaultTtl),
  ('1 week', Duration(days: 7)),
];

class _ComposeSheetState extends State<_ComposeSheet> {
  late final _textController = NoteSourceController(text: widget.initialText);
  final List<PlatformFile> _files = [];

  /// Each file as its own item in one group, instead of one item with all files.
  bool _separate = false;

  /// Null keeps the item for good.
  Duration? _ttl;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _textController.dispose();
    super.dispose();
  }

  Future<void> _pickFiles() async {
    final picked = await FilePicker.pickFiles();
    if (picked.isNotEmpty) setState(() => _files.addAll(picked));
  }

  NewAttachment _attachment(PlatformFile file) => NewAttachment.fromFile(
    name: file.name,
    readBytes: file.readAsBytes,
    path: kIsWeb ? null : file.path,
  );

  Future<void> _submit() async {
    final text = _textController.text;
    if (text.trim().isEmpty && _files.isEmpty) {
      setState(() => _error = 'Nothing to add');
      return;
    }
    final service = context.read<ItemsModel>();
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final files = _files.map(_attachment).toList();
      if (_separate && files.length > 1) {
        await service.addGroup(text: text, files: files, ttl: _ttl);
      } else {
        await service.addItem(
          text: text,
          files: files,
          // Written inside an open group, it belongs there.
          groupId: service.query.groupId,
          ttl: _ttl,
        );
      }
      if (mounted) Navigator.of(context).pop();
    } catch (e) {
      if (mounted) setState(() => _error = describeError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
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
          Text('Add to stash', style: Theme.of(context).textTheme.titleLarge),
          const SizedBox(height: 16),
          // Scrolls between the title and Add, so many attachments can't push Add off screen.
          Flexible(
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  NoteSourceField(
                    controller: _textController,
                    child: TextField(
                      controller: _textController,
                      inputFormatters: const [
                        ListContinuation(),
                        PasteAsMarkdown(),
                      ],
                      minLines: 3,
                      maxLines: 8,
                      autofocus: true,
                      decoration: const InputDecoration(
                        hintText: 'Write a note or paste a link...',
                        border: OutlineInputBorder(),
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),
                  if (_files.isNotEmpty) ...[
                    Wrap(
                      spacing: 8,
                      runSpacing: 4,
                      children: [
                        for (final file in _files)
                          InputChip(
                            avatar: const Icon(Icons.attach_file, size: 18),
                            label: Text(
                              file.name,
                              overflow: TextOverflow.ellipsis,
                            ),
                            onDeleted: _busy
                                ? null
                                : () => setState(() => _files.remove(file)),
                          ),
                      ],
                    ),
                    const SizedBox(height: 8),
                  ],
                  Align(
                    alignment: Alignment.centerLeft,
                    child: TextButton.icon(
                      onPressed: _busy ? null : _pickFiles,
                      icon: const Icon(Icons.attach_file),
                      label: Text(
                        _files.isEmpty ? 'Attach files' : 'Attach more',
                      ),
                    ),
                  ),
                  if (_files.length > 1)
                    SwitchListTile(
                      contentPadding: EdgeInsets.zero,
                      title: const Text('Add as separate items'),
                      subtitle: const Text(
                        'Each file becomes its own item, grouped together',
                      ),
                      value: _separate,
                      onChanged: _busy
                          ? null
                          : (on) => setState(() => _separate = on),
                    ),
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Burn after a while'),
                    subtitle: const Text('Disappears from every device'),
                    value: _ttl != null,
                    onChanged: _busy
                        ? null
                        : (on) =>
                              setState(() => _ttl = on ? _defaultTtl : null),
                  ),
                  if (_ttl != null)
                    SegmentedButton<Duration>(
                      showSelectedIcon: false,
                      segments: [
                        for (final (label, ttl) in _ttlPresets)
                          ButtonSegment(value: ttl, label: Text(label)),
                      ],
                      selected: {_ttl!},
                      onSelectionChanged: _busy
                          ? null
                          : (selection) =>
                                setState(() => _ttl = selection.single),
                    ),
                  if (_error != null) ...[
                    const SizedBox(height: 8),
                    Text(
                      _error!,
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
            onPressed: _busy ? null : _submit,
            child: _busy
                ? const CircularProgressIndicator()
                : const Text('Add'),
          ),
        ],
      ),
    );
  }
}
