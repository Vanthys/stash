import 'package:material_ui/material_ui.dart';

Future<String?> showTextPrompt(
  BuildContext context, {
  required String title,
  required String confirmLabel,
  String? initial,
  String? hint,
  String? helper,
}) => showDialog<String>(
  context: context,
  builder: (_) => _TextPromptDialog(
    title: title,
    confirmLabel: confirmLabel,
    initial: initial,
    hint: hint,
    helper: helper,
  ),
);

class _TextPromptDialog extends StatefulWidget {
  final String title;
  final String confirmLabel;
  final String? initial;
  final String? hint;
  final String? helper;

  const _TextPromptDialog({
    required this.title,
    required this.confirmLabel,
    this.initial,
    this.hint,
    this.helper,
  });

  @override
  State<_TextPromptDialog> createState() => _TextPromptDialogState();
}

class _TextPromptDialogState extends State<_TextPromptDialog> {
  late final _controller = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title),
      content: TextField(
        controller: _controller,
        autofocus: true,
        decoration: InputDecoration(
          hintText: widget.hint,
          helperText: widget.helper,
        ),
        onSubmitted: (value) => Navigator.pop(context, value),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        TextButton(
          onPressed: () => Navigator.pop(context, _controller.text),
          child: Text(widget.confirmLabel),
        ),
      ],
    );
  }
}
