// Full-screen camera scanner for pairing codes (see `PairEnvelope`) — pops
// with the raw scanned text once it parses as one. Only
// ever pushed from behind `_cameraScanAvailable` in pairing_page.dart
// (Android/iOS/macOS), so `mobile_scanner`'s platform channel is never
// touched on Linux/Windows, where paste stays the only path.
import 'package:flutter/material.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

import 'pair_envelope.dart';

class QrScannerPage extends StatefulWidget {
  const QrScannerPage({super.key});

  @override
  State<QrScannerPage> createState() => _QrScannerPageState();
}

class _QrScannerPageState extends State<QrScannerPage> {
  final _controller = MobileScannerController();

  // Guards against a burst of `onDetect` calls for the same frame trying to
  // pop more than once.
  bool _handled = false;
  String? _decodeError;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _onDetect(BarcodeCapture capture) {
    if (_handled) return;
    if (capture.barcodes.isEmpty) return;
    final raw = capture.barcodes.first.rawValue;
    if (raw == null) return;
    if (PairEnvelope.tryParse(raw) != null) {
      _handled = true;
      Navigator.of(context).pop(raw);
    } else {
      // Not a pairing QR (or a stray/unrelated one) — keep scanning rather
      // than bailing out on the first bad frame.
      if (mounted) setState(() => _decodeError = "That QR code doesn't look like a pairing code. Please try again.");
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Scan QR code')),
      body: Stack(
        fit: StackFit.expand,
        children: [
          MobileScanner(
            controller: _controller,
            onDetect: _onDetect,
            errorBuilder: (context, error) => _PermissionDenied(error: error),
          ),
          if (_decodeError != null)
            Align(
              alignment: Alignment.bottomCenter,
              child: Container(
                margin: const EdgeInsets.all(16),
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: Theme.of(context).colorScheme.errorContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(_decodeError!, textAlign: TextAlign.center),
              ),
            ),
        ],
      ),
    );
  }
}

class _PermissionDenied extends StatelessWidget {
  final MobileScannerException error;

  const _PermissionDenied({required this.error});

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(Icons.no_photography_outlined, size: 48),
            const SizedBox(height: 16),
            const Text('Camera unavailable — use paste instead.', textAlign: TextAlign.center),
            const SizedBox(height: 8),
            Text('${error.errorCode}', style: Theme.of(context).textTheme.bodySmall, textAlign: TextAlign.center),
            const SizedBox(height: 16),
            FilledButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Back')),
          ],
        ),
      ),
    );
  }
}
