import 'dart:io' show Platform;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';

import 'app_log.dart';

/// Android drops multicast packets unless an app holds this lock, and finding
/// devices on the network (mDNS) needs them. A no-op elsewhere. LAN sync and
/// nearby pairing each hold it, so it's released when neither does.
class MulticastLock {
  static const _channel = MethodChannel('stash/multicast');

  static int _holders = 0;

  static Future<void> acquire() async {
    _holders++;
    if (_holders == 1) await _call('acquire');
  }

  static Future<void> release() async {
    if (_holders == 0) return;
    _holders--;
    if (_holders == 0) await _call('release');
  }

  static Future<void> _call(String method) async {
    if (kIsWeb || !Platform.isAndroid) return;
    try {
      await _channel.invokeMethod<void>(method);
    } catch (e) {
      AppLog.instance.warning('multicast lock $method failed: $e');
    }
  }
}
