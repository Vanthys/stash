import 'dart:async';
import 'dart:io' show Platform;

import 'package:device_info_plus/device_info_plus.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/notice.dart';
import '../../core/utils/describe_error.dart';
import 'nearby_pairing.dart';
import 'pair_envelope.dart';
import 'pairing_widgets.dart';

/// On Android the user-chosen device name needs a permission, so this uses manufacturer + model.
Future<String> suggestedDeviceName() async {
  const fallback = 'Unknown device';
  if (kIsWeb) return fallback;
  try {
    final info = DeviceInfoPlugin();
    String? name;
    if (Platform.isAndroid) {
      final a = await info.androidInfo;
      final maker = a.manufacturer.isEmpty
          ? ''
          : a.manufacturer[0].toUpperCase() + a.manufacturer.substring(1);
      name = a.model.toLowerCase().startsWith(maker.toLowerCase())
          ? a.model
          : '$maker ${a.model}';
    } else if (Platform.isIOS) {
      name = (await info.iosInfo).name;
    } else if (Platform.isMacOS) {
      name = (await info.macOsInfo).computerName;
    } else if (Platform.isWindows) {
      name = (await info.windowsInfo).computerName;
    } else {
      name = Platform.localHostname;
    }
    name = name.trim();
    return name.isEmpty || name == 'localhost' ? fallback : name;
  } catch (_) {
    return fallback;
  }
}

/// This device's side of joining: nearby, or by code. The lifecycle moves
/// on once it joined.
class JoinPanel extends StatefulWidget {
  const JoinPanel({super.key});

  @override
  State<JoinPanel> createState() => _JoinPanelState();
}

class _JoinPanelState extends State<JoinPanel> {
  /// A code is accepted for 15 minutes, so a fresh one replaces it before then.
  static const _refreshEvery = Duration(minutes: 10);

  String? _requestCode;
  String? _deviceName;
  String? _loadError;
  bool _done = false;
  Timer? _refresh;

  /// Null while loading.
  bool? _hasRelay;

  late final NearbyModel _nearby;

  @override
  void initState() {
    super.initState();
    // Read here, not lazily: dispose() can't look up ancestors.
    _nearby = context.read<NearbyModel>();
    _load();
  }

  @override
  void dispose() {
    _refresh?.cancel();
    unawaited(_nearby.stopListeningForCode());
    super.dispose();
  }

  Future<void> _load() async {
    final service = context.read<StashService>();
    try {
      final deviceName = await suggestedDeviceName();
      if (!mounted) return;
      setState(() {
        _deviceName = deviceName;
        _hasRelay = service.relayUrl != null;
      });
      await _showCode();
      // Left meanwhile: dispose() already ran and would miss these.
      if (!mounted) return;
      _refresh = Timer.periodic(_refreshEvery, (_) => _showCode());
      if (_hasRelay!) await _nearby.listenForCode();
    } catch (e) {
      if (mounted) setState(() => _loadError = describeError(e));
    }
  }

  Future<void> _showCode() async {
    final service = context.read<StashService>();
    if (!service.hasHandle) return;
    final bytes = await service.pairingRequestBytes();
    if (!mounted) return;
    setState(() {
      _requestCode = PairEnvelope(
        kind: PairEnvelopeKind.request,
        bytes: bytes,
        relayUrl: service.relayUrl,
        deviceName: _deviceName,
      ).encode();
    });
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final nearby = context.watch<NearbyModel>();
    if (_done) {
      return const Center(
        child: Padding(
          padding: EdgeInsets.all(24),
          child: Text('Paired! Existing items will arrive with the next sync.'),
        ),
      );
    }
    if (_loadError != null) {
      return Padding(
        padding: const EdgeInsets.all(24),
        child: Notice(
          "Couldn't prepare a pairing request: $_loadError",
          isError: true,
        ),
      );
    }
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (_deviceName != null) ...[
            NearbyJoinSection(name: _deviceName!),
            const OrUseACode(),
          ],
          if (nearby.pairing && nearby.byCode)
            PairingCodeCard(nearby: nearby, title: 'A device scanned this code')
          else if (_requestCode == null)
            const CircularProgressIndicator()
          else
            PairingCode(code: _requestCode!),
          const SizedBox(height: 16),
          if (nearby.failedByCode && nearby.failure != null) ...[
            Notice(nearby.failure!, isError: true),
            const SizedBox(height: 12),
          ],
          if (_hasRelay == true) ...[
            if (!nearby.pairing)
              const Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                  SizedBox(width: 12),
                  Flexible(
                    child: Text('Waiting for another device to scan this...'),
                  ),
                ],
              ),
            ExpansionTile(
              title: const Text('Other ways to join'),
              shape: const Border(),
              collapsedShape: const Border(),
              children: [
                const Text(
                  'If the other device is on another relay, it shows a code '
                  'instead. Scan that one here.',
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 12),
                _joinPasteField(service),
              ],
            ),
          ] else if (_hasRelay == false) ...[
            const Text(
              'Then scan the code the other device shows.',
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 12),
            _joinPasteField(service),
          ],
        ],
      ),
    );
  }

  Widget _joinPasteField(StashService service) => PasteField(
    label: 'Code from the other device',
    onSubmit: (envelope) async {
      await service.pairingApplyResponse(envelope.bytes);
      if (mounted) setState(() => _done = true);
    },
  );
}
