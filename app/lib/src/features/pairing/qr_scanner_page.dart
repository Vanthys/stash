// Only push this on platforms `flutter_zxing` supports; see `_cameraScanAvailable`.
import 'package:material_ui/material_ui.dart';
import 'package:flutter_zxing/flutter_zxing.dart';

import '../../core/ui/notice.dart';
import 'pair_envelope.dart';

class QrScannerPage extends StatefulWidget {
  const QrScannerPage({super.key});

  @override
  State<QrScannerPage> createState() => _QrScannerPageState();
}

class _QrScannerPageState extends State<QrScannerPage> {
  // Pairing codes are dense, so decode the whole frame at full resolution.
  final _controller = ScannerController(
    formats: {BarcodeFormat.qrCode},
    options: const ReaderOptions(),
    scanWindow: const ScanWindow.full(),
    resolution: CameraResolution.fullHd,
  );

  // `onDetect` can fire several times before the pop completes.
  bool _handled = false;
  String? _decodeError;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _onDetect(BarcodeCapture capture) {
    if (_handled) return;
    final raw = capture.barcodes.first.text;
    if (PairEnvelope.tryParse(raw) != null) {
      _handled = true;
      Navigator.of(context).pop(raw);
    } else {
      if (mounted) {
        setState(
          () => _decodeError = "That QR code doesn't look like a pairing code. Please try again.",
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Scan QR code')),
      body: Stack(
        fit: StackFit.expand,
        children: [
          // flutter_zxing's controls still read package:flutter/material.dart's theme.
          // ignore: deprecated_member_use
          MaterialUiCompatibilityBridge(
            child: BarcodeScanner(
              controller: _controller,
              onDetect: _onDetect,
              errorBuilder: (context, error) => _PermissionDenied(error: error),
            ),
          ),
          if (_decodeError != null)
            Align(
              alignment: Alignment.bottomCenter,
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Notice(_decodeError!, isError: true),
              ),
            ),
        ],
      ),
    );
  }
}

class _PermissionDenied extends StatelessWidget {
  final Object error;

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
            const Text(
              'Camera unavailable — use paste instead.',
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 8),
            Text(
              '$error',
              style: Theme.of(context).textTheme.bodySmall,
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 16),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Back'),
            ),
          ],
        ),
      ),
    );
  }
}
