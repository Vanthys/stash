// Pairing has two sides, both handled here:
//  - "Invite a device": this (already-paired) device shows its own accept
//    flow — paste the new device's request bytes, get back response bytes.
//  - "Join a stash": a fresh, unpaired device shows its own request bytes
//    (as a QR code) and waits to paste back the response.
// No camera dependency on purpose — everything also works by copy/paste,
// which keeps pairing usable on desktop, not just phone-to-phone.
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/services/stash_service.dart';

class PairingPage extends StatefulWidget {
  /// True right after `startUnpairedStash()` — this device has no group yet
  /// and should open straight on the "Join a stash" tab.
  final bool joiningFresh;

  const PairingPage({super.key, this.joiningFresh = false});

  @override
  State<PairingPage> createState() => _PairingPageState();
}

class _PairingPageState extends State<PairingPage> with SingleTickerProviderStateMixin {
  late final TabController _tab;

  @override
  void initState() {
    super.initState();
    _tab = TabController(length: 2, vsync: this, initialIndex: widget.joiningFresh ? 1 : 0);
  }

  @override
  void dispose() {
    _tab.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Pairing'),
        bottom: TabBar(
          controller: _tab,
          tabs: const [
            Tab(text: 'Invite a device'),
            Tab(text: 'Join a stash'),
          ],
        ),
      ),
      body: TabBarView(
        controller: _tab,
        children: const [_InviteTab(), _JoinTab()],
      ),
    );
  }
}

/// Shows scanned/pasted bytes as both a QR code and selectable base64 text.
class _BytesCode extends StatelessWidget {
  final Uint8List bytes;
  final String caption;

  const _BytesCode({required this.bytes, required this.caption});

  @override
  Widget build(BuildContext context) {
    final b64 = base64Encode(bytes);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(caption, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 12),
        Container(
          padding: const EdgeInsets.all(16),
          color: Colors.white,
          child: QrImageView(data: b64, size: 220),
        ),
        const SizedBox(height: 12),
        SelectableText(b64, textAlign: TextAlign.center, style: const TextStyle(fontFamily: 'monospace', fontSize: 11)),
        const SizedBox(height: 8),
        TextButton.icon(
          onPressed: () async {
            await Clipboard.setData(ClipboardData(text: b64));
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Copied to clipboard')));
            }
          },
          icon: const Icon(Icons.copy, size: 16),
          label: const Text('Copy'),
        ),
      ],
    );
  }
}

/// A paste field + submit button that decodes base64 into bytes.
class _PasteField extends StatefulWidget {
  final String label;
  final Future<void> Function(Uint8List bytes) onSubmit;

  const _PasteField({required this.label, required this.onSubmit});

  @override
  State<_PasteField> createState() => _PasteFieldState();
}

class _PasteFieldState extends State<_PasteField> {
  final _controller = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final bytes = base64Decode(_controller.text.trim());
      await widget.onSubmit(bytes);
    } catch (e) {
      setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        TextField(
          controller: _controller,
          minLines: 3,
          maxLines: 6,
          decoration: InputDecoration(
            labelText: widget.label,
            border: const OutlineInputBorder(),
            errorText: _error,
          ),
        ),
        const SizedBox(height: 8),
        SizedBox(
          width: double.infinity,
          child: FilledButton(
            onPressed: _busy ? null : _submit,
            child: _busy ? const CircularProgressIndicator() : const Text('Submit'),
          ),
        ),
      ],
    );
  }
}

class _InviteTab extends StatefulWidget {
  const _InviteTab();

  @override
  State<_InviteTab> createState() => _InviteTabState();
}

class _InviteTabState extends State<_InviteTab> {
  Uint8List? _responseBytes;

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          const Text(
            "Paste the request bytes shown on the new device's \"Join a stash\" tab.",
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: 16),
          _PasteField(
            label: 'Request bytes',
            onSubmit: (bytes) async {
              final response = await service.pairingAccept(bytes);
              setState(() => _responseBytes = response);
            },
          ),
          if (_responseBytes != null) ...[
            const SizedBox(height: 32),
            _BytesCode(bytes: _responseBytes!, caption: 'Send this back to the new device'),
          ],
        ],
      ),
    );
  }
}

class _JoinTab extends StatefulWidget {
  const _JoinTab();

  @override
  State<_JoinTab> createState() => _JoinTabState();
}

class _JoinTabState extends State<_JoinTab> {
  Uint8List? _requestBytes;
  bool _done = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final service = context.read<StashService>();
    final bytes = await service.pairingRequestBytes();
    if (mounted) setState(() => _requestBytes = bytes);
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    if (_done) {
      return const Center(
        child: Padding(
          padding: EdgeInsets.all(24),
          child: Text('Paired! Pull to sync on the home page to fetch the group\'s existing items.'),
        ),
      );
    }
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (_requestBytes == null)
            const CircularProgressIndicator()
          else
            _BytesCode(bytes: _requestBytes!, caption: 'Show this to an existing device'),
          const SizedBox(height: 32),
          const Text('Then paste the response bytes it gives you back:'),
          const SizedBox(height: 16),
          _PasteField(
            label: 'Response bytes',
            onSubmit: (bytes) async {
              await service.pairingApplyResponse(bytes);
              setState(() => _done = true);
            },
          ),
        ],
      ),
    );
  }
}
