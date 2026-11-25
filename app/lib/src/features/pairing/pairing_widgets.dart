import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/utils/describe_error.dart';
import 'pair_envelope.dart';
import 'qr_scanner_page.dart';

/// Platforms supported by `flutter_zxing`.
bool get _cameraScanAvailable =>
    !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS);

class PairingCode extends StatelessWidget {
  final String code;

  const PairingCode({super.key, required this.code});

  @override
  Widget build(BuildContext context) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          padding: const EdgeInsets.all(16),
          color: Colors.white,
          child: QrImageView(data: code, size: 240),
        ),
        const SizedBox(height: 8),
        TextButton.icon(
          onPressed: () async {
            await Clipboard.setData(ClipboardData(text: code));
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(content: Text('Copied to clipboard')),
              );
            }
          },
          icon: const Icon(Icons.copy, size: 16),
          label: const Text('Copy code'),
        ),
      ],
    );
  }
}

/// Between the nearby section and the code-based ways to pair.
class OrUseACode extends StatelessWidget {
  const OrUseACode({super.key});

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 24),
      child: Row(
        children: [
          const Expanded(child: Divider()),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: Text(
              'Or use a code',
              style: Theme.of(context).textTheme.labelLarge,
            ),
          ),
          const Expanded(child: Divider()),
        ],
      ),
    );
  }
}

class Notice extends StatelessWidget {
  final String text;
  final bool isError;

  const Notice(this.text, {super.key, this.isError = false});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: isError ? scheme.errorContainer : scheme.secondaryContainer,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        text,
        textAlign: TextAlign.center,
        style: TextStyle(
          color: isError
              ? scheme.onErrorContainer
              : scheme.onSecondaryContainer,
        ),
      ),
    );
  }
}

class PasteField extends StatefulWidget {
  final String label;
  final Future<void> Function(PairEnvelope envelope) onSubmit;

  const PasteField({super.key, required this.label, required this.onSubmit});

  @override
  State<PasteField> createState() => _PasteFieldState();
}

class _PasteFieldState extends State<PasteField> {
  final _controller = TextEditingController();
  bool _busy = false;
  String? _error;
  late bool _manualExpanded = !_cameraScanAvailable;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _submitText(String text) async {
    final envelope = PairEnvelope.tryParse(text);
    if (envelope == null) {
      setState(() => _error = "That doesn't look like a pairing code.");
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.onSubmit(envelope);
    } catch (e) {
      if (mounted) setState(() => _error = describeError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _scan() async {
    final text = await Navigator.of(context)
        .push<String>(MaterialPageRoute(builder: (_) => const QrScannerPage()));
    if (text != null) await _submitText(text);
  }

  Widget get _manualField => Column(
    mainAxisSize: MainAxisSize.min,
    children: [
      TextField(
        controller: _controller,
        minLines: 3,
        maxLines: 6,
        decoration: InputDecoration(
          labelText: widget.label,
          border: const OutlineInputBorder(),
        ),
      ),
      const SizedBox(height: 8),
      SizedBox(
        width: double.infinity,
        child: FilledButton(
          onPressed: _busy ? null : () => _submitText(_controller.text),
          child: _busy
              ? const CircularProgressIndicator()
              : const Text('Submit'),
        ),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final error = _error == null
        ? const SizedBox.shrink()
        : Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(
              _error!,
              style: TextStyle(color: Theme.of(context).colorScheme.error),
            ),
          );

    if (!_cameraScanAvailable) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        children: [_manualField, error],
      );
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        SizedBox(
          width: double.infinity,
          child: FilledButton.icon(
            onPressed: _busy ? null : _scan,
            icon: const Icon(Icons.qr_code_scanner),
            label: const Text('Scan QR code'),
          ),
        ),
        const SizedBox(height: 4),
        TextButton(
          onPressed: () => setState(() => _manualExpanded = !_manualExpanded),
          child: Text(
            _manualExpanded
                ? 'Hide manual entry'
                : 'Enter ${widget.label.toLowerCase()} manually instead',
          ),
        ),
        if (_manualExpanded) ...[const SizedBox(height: 4), _manualField],
        error,
      ],
    );
  }
}
