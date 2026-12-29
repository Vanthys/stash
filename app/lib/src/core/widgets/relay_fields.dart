import 'package:material_ui/material_ui.dart';

/// The relay URL and passphrase, the passphrase hidden until shown.
class RelayFields extends StatefulWidget {
  final TextEditingController urlController;
  final TextEditingController passphraseController;
  final String urlLabel;
  final String? urlHint;
  final bool enabled;
  final ValueChanged<String>? onUrlChanged;
  final ValueChanged<String>? onPassphraseChanged;

  const RelayFields({
    super.key,
    required this.urlController,
    required this.passphraseController,
    this.urlLabel = 'Relay URL',
    this.urlHint,
    this.enabled = true,
    this.onUrlChanged,
    this.onPassphraseChanged,
  });

  @override
  State<RelayFields> createState() => _RelayFieldsState();
}

class _RelayFieldsState extends State<RelayFields> {
  bool _obscurePassphrase = true;

  @override
  Widget build(BuildContext context) {
    return Column(
      children: [
        TextField(
          controller: widget.urlController,
          enabled: widget.enabled,
          onChanged: widget.onUrlChanged,
          decoration: InputDecoration(
            labelText: widget.urlLabel,
            hintText: widget.urlHint,
            border: const OutlineInputBorder(),
          ),
          keyboardType: TextInputType.url,
        ),
        const SizedBox(height: 12),
        TextField(
          controller: widget.passphraseController,
          enabled: widget.enabled,
          obscureText: _obscurePassphrase,
          onChanged: widget.onPassphraseChanged,
          decoration: InputDecoration(
            labelText: 'Passphrase (leave blank for a public relay)',
            border: const OutlineInputBorder(),
            suffixIcon: IconButton(
              icon: Icon(
                _obscurePassphrase
                    ? Icons.visibility_off_outlined
                    : Icons.visibility_outlined,
              ),
              onPressed: () =>
                  setState(() => _obscurePassphrase = !_obscurePassphrase),
            ),
          ),
        ),
      ],
    );
  }
}
