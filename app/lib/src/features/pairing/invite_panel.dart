import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/notice.dart';
import '../../core/utils/describe_error.dart';
import 'nearby_pairing.dart';
import 'pair_envelope.dart';
import 'pairing_widgets.dart';

/// Nearby devices waiting to join, and the code-based ways to invite one.
class InvitePanel extends StatefulWidget {
  final String? retryRequest;

  /// Once the device joined, with the name it goes by. Called once.
  final void Function(String name) onJoined;

  const InvitePanel({super.key, this.retryRequest, required this.onJoined});

  @override
  State<InvitePanel> createState() => _InvitePanelState();
}

class _InvitePanelState extends State<InvitePanel> {
  final _name = TextEditingController();
  String? _deviceId;

  /// For a new device on another relay or none, which scans it.
  String? _responseCode;
  bool _finished = false;

  /// Why the new device has to scan [_responseCode].
  String? _relayMismatch;

  /// The code being paired by comparing codes, for [_useResponseCode].
  PairEnvelope? _codeRequest;
  String? _fallbackError;

  String? _retryError;

  late final DevicesModel _devices = context.read<DevicesModel>();

  @override
  void initState() {
    super.initState();
    _devices.addListener(_checkJoined);
    final retry = widget.retryRequest;
    if (retry != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _acceptAgain(retry));
    }
  }

  Future<void> _acceptAgain(String code) async {
    // Backing out before the first frame disposes this screen.
    if (!mounted) return;
    final request = PairEnvelope.tryParse(code);
    if (request == null) {
      setState(() => _retryError = "That doesn't look like a pairing code.");
      return;
    }
    try {
      await _acceptByResponseCode(context.read<StashService>(), request);
    } catch (e) {
      if (mounted) setState(() => _retryError = describeError(e));
    }
  }

  @override
  void dispose() {
    _devices.removeListener(_checkJoined);
    _name.dispose();
    super.dispose();
  }

  /// No longer pending means the new device announced itself.
  void _checkJoined() {
    final deviceId = _deviceId;
    if (deviceId == null || _finished || _devices.isPendingMember(deviceId)) {
      return;
    }
    _finished = true;
    widget.onJoined(
      _name.text.trim().isEmpty ? 'New device' : _name.text.trim(),
    );
  }

  void _admitted(String name) {
    if (_finished) return;
    _finished = true;
    widget.onJoined(name);
  }

  /// On one relay, both devices show a code to compare before anything is
  /// admitted. Otherwise the new device scans a response code.
  Future<void> _accept(StashService service, PairEnvelope request) async {
    final ownUrl = service.relayUrl;
    if (ownUrl != null && request.relayUrl == ownUrl) {
      final suggested = (request.deviceName ?? '').trim();
      setState(() {
        _codeRequest = request;
        _fallbackError = null;
      });
      await context.read<NearbyModel>().pairByCode(
        request.bytes,
        suggested.isEmpty ? null : suggested,
      );
      return;
    }
    await _acceptByResponseCode(service, request);
  }

  /// The same relay URL doesn't mean the new device can read it, e.g.
  /// without the passphrase. A response code carries this device's.
  Future<void> _useResponseCode() async {
    final request = _codeRequest;
    if (request == null) return;
    final service = context.read<StashService>();
    final nearby = context.read<NearbyModel>();
    try {
      if (nearby.pairing) await nearby.cancel();
      await _acceptByResponseCode(service, request);
    } catch (e) {
      if (mounted) setState(() => _fallbackError = describeError(e));
    }
  }

  Future<void> _acceptByResponseCode(
    StashService service,
    PairEnvelope request,
  ) async {
    final result = await service.devices.pairingAccept(
      request.bytes,
      requestCode: request.encode(),
    );
    final ownUrl = service.relayUrl;
    String? mismatch;
    if (request.relayUrl == ownUrl) {
      mismatch =
          "If the new device can't reach this relay, for example without "
          'its passphrase, it uses this code instead.';
    } else {
      mismatch = request.relayUrl == null
          ? 'The new device has no relay configured.'
          : ownUrl == null
          ? "This device has no relay, so the new device can't reach it there."
          : 'The new device is using a different relay (${request.relayUrl}).';
    }
    final deviceId = result.deviceId;
    final suggested = (request.deviceName ?? '').trim();
    // Accepting again keeps a name the user already gave it.
    final name =
        service.devices.nicknameFor(deviceId) ??
        (suggested.isEmpty ? 'Unknown device' : suggested);
    await service.devices.setNickname(deviceId, name);
    if (!mounted) return;
    _name.text = name;
    setState(() {
      _deviceId = deviceId;
      _relayMismatch = mismatch;
      _responseCode = PairEnvelope(
        kind: PairEnvelopeKind.response,
        bytes: result.responseBytes,
      ).encode();
    });
    // It may have announced itself already.
    _checkJoined();
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final nearby = context.watch<NearbyModel>();
    final responseCode = _responseCode;
    final choosing = widget.retryRequest == null && responseCode == null;
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (choosing) ...[
            NearbyInviteSection(onAdmitted: _admitted),
            const OrUseACode(),
            if (nearby.pairing && nearby.byCode) ...[
              PairingCodeCard(
                nearby: nearby,
                title: nearby.peerName == null
                    ? 'Connecting...'
                    : 'Pairing with "${nearby.peerName}"',
              ),
              // Until both show a code: the new device may not reach the relay.
              if (nearby.code == null) _ShowResponseCode(_useResponseCode),
            ] else ...[
              PasteField(
                label: 'Code from the new device',
                onSubmit: (envelope) => _accept(service, envelope),
              ),
              if (nearby.failedByCode && nearby.failure != null) ...[
                const SizedBox(height: 12),
                Notice(nearby.failure!, isError: true),
                if (_codeRequest != null) _ShowResponseCode(_useResponseCode),
              ],
            ],
            if (_fallbackError != null) ...[
              const SizedBox(height: 12),
              Notice(_fallbackError!, isError: true),
            ],
          ] else if (_retryError != null)
            Notice("Couldn't show the code again: $_retryError", isError: true)
          else if (responseCode == null)
            const CircularProgressIndicator()
          else ...[
            TextField(
              controller: _name,
              decoration: const InputDecoration(
                labelText: 'Device name',
                border: OutlineInputBorder(),
              ),
              onChanged: (value) =>
                  service.devices.setNickname(_deviceId!, value),
            ),
            const SizedBox(height: 16),
            Notice(
              '${_relayMismatch ?? 'The new device has to scan this code.'} '
              'Scan the code below on it. It works only with the code you '
              'scanned, and moves the new device to this relay.',
            ),
            const SizedBox(height: 8),
            PairingCode(code: responseCode),
          ],
        ],
      ),
    );
  }
}

/// Falls back from comparing codes to a response code the new device scans.
class _ShowResponseCode extends StatelessWidget {
  final VoidCallback onPressed;

  const _ShowResponseCode(this.onPressed);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: TextButton.icon(
        onPressed: onPressed,
        icon: const Icon(Icons.qr_code),
        label: const Text('Show a code for the new device to scan instead'),
      ),
    );
  }
}
