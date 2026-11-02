// Only push this on platforms `flutter_zxing` supports; see `_cameraScanAvailable`.
import 'package:flutter/material.dart';
import 'package:flutter_zxing/flutter_zxing.dart';

import 'pair_envelope.dart';

class QrScannerPage extends StatefulWidget {
  const QrScannerPage({super.key});

  @override
  State<QrScannerPage> createState() => _QrScannerPageState();
}

class _QrScannerPageState extends State<QrScannerPage> {
  // `onDetect` can fire several times before the pop completes.
  bool _handled = false;
  String? _decodeError;
  Object? _cameraError;

  void _onScan(Code code) {
    if (_handled) return;
    final raw = code.text;
    if (raw == null) return;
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
          if (_cameraError != null)
            _PermissionDenied(error: _cameraError!)
          else
            ReaderWidget(
              codeFormat: Format.qrCode,
              // Pairing codes are dense, so decode the whole frame at full resolution.
              tryHarder: true,
              tryInverted: true,
              cropPercent: 1.0,
              resolution: ResolutionPreset.veryHigh,
              scanDelay: const Duration(milliseconds: 250),
              scanDelaySuccess: const Duration(milliseconds: 250),
              showGallery: false,
              showToggleCamera: false,
              // Unreadable frames are normal while aiming; only report real codes.
              onScan: _onScan,
              onControllerCreated: (controller, error) {
                if (error != null && mounted) {
                  setState(() => _cameraError = error);
                }
              },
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
