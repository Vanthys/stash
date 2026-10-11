import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:mime/mime.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';

Future<void> showComposeSheet(BuildContext context) {
  return showModalBottomSheet(context: context, isScrollControlled: true, builder: (_) => const _ComposeSheet());
}

enum _ComposeKind { text, link, file }

class _ComposeSheet extends StatefulWidget {
  const _ComposeSheet();

  @override
  State<_ComposeSheet> createState() => _ComposeSheetState();
}

class _ComposeSheetState extends State<_ComposeSheet> {
  _ComposeKind _kind = _ComposeKind.text;
  final _textController = TextEditingController();
  PlatformFile? _pickedFile;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _textController.dispose();
    super.dispose();
  }

  Future<void> _pickFile() async {
    final file = await FilePicker.pickFile();
    if (file != null) {
      setState(() => _pickedFile = file);
    }
  }

  String? _validate() => switch (_kind) {
    _ComposeKind.text || _ComposeKind.link => _textController.text.trim().isEmpty ? 'Nothing to add' : null,
    _ComposeKind.file => _pickedFile == null ? 'Pick a file first' : null,
  };

  Future<void> _submit() async {
    final invalid = _validate();
    if (invalid != null) {
      setState(() => _error = invalid);
      return;
    }
    final service = context.read<StashService>();
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      switch (_kind) {
        case _ComposeKind.text:
          await service.addTextItem(_textController.text);
        case _ComposeKind.link:
          await service.addLinkItem(_textController.text.trim());
        case _ComposeKind.file:
          final file = _pickedFile!;
          await service.addFileItem(
            mimeType: lookupMimeType(file.name) ?? 'application/octet-stream',
            fileName: file.name,
            bytes: await file.readAsBytes(),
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
          SegmentedButton<_ComposeKind>(
            segments: const [
              ButtonSegment(value: _ComposeKind.text, label: Text('Note'), icon: Icon(Icons.notes)),
              ButtonSegment(value: _ComposeKind.link, label: Text('Link'), icon: Icon(Icons.link)),
              ButtonSegment(value: _ComposeKind.file, label: Text('File'), icon: Icon(Icons.attach_file)),
            ],
            selected: {_kind},
            onSelectionChanged: (s) => setState(() => _kind = s.first),
          ),
          const SizedBox(height: 16),
          switch (_kind) {
            _ComposeKind.text => TextField(
              controller: _textController,
              minLines: 3,
              maxLines: 8,
              autofocus: true,
              decoration: const InputDecoration(hintText: 'Write a note...', border: OutlineInputBorder()),
            ),
            _ComposeKind.link => TextField(
              controller: _textController,
              autofocus: true,
              keyboardType: TextInputType.url,
              decoration: const InputDecoration(hintText: 'https://...', border: OutlineInputBorder()),
            ),
            _ComposeKind.file => OutlinedButton.icon(
              onPressed: _pickFile,
              icon: const Icon(Icons.folder_open),
              label: Text(_pickedFile?.name ?? 'Choose a file'),
            ),
          },
          if (_error != null) ...[
            const SizedBox(height: 8),
            Text(_error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
          ],
          const SizedBox(height: 24),
          FilledButton(
            onPressed: _busy ? null : _submit,
            child: _busy ? const CircularProgressIndicator() : const Text('Add'),
          ),
        ],
      ),
    );
  }
}
