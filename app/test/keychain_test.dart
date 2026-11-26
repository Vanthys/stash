import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/identity_store.dart';

const _channel = MethodChannel('plugins.it_nomads.com/flutter_secure_storage');

/// The plugin on macOS without a Team ID: every delete fails with -34018,
/// as it also tries the data protection keychain.
void _mockMacKeychain(Map<String, String> stored, {Object? deleteError}) {
  TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
      .setMockMethodCallHandler(_channel, (call) async {
        final key = (call.arguments as Map)['key'] as String?;
        switch (call.method) {
          case 'read':
            // Slots prefix their keys; match on the name.
            return stored.entries
                .where((e) => key?.endsWith(e.key) ?? false)
                .firstOrNull
                ?.value;
          case 'delete':
            throw deleteError ??
                PlatformException(
                  code: 'Unexpected security result code, Code: -34018',
                  message: 'A required entitlement is not present.',
                  details: -34018,
                );
        }
        return null;
      });
  addTearDown(
    () => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(_channel, null),
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('deleting a key that is gone ignores the missing entitlement', () async {
    _mockMacKeychain({});
    // Creating a stash without a relay deletes the relay settings.
    await (await IdentityStore().active()).saveRelayUrl(null);
  });

  test('a key still there after the delete is still an error', () async {
    _mockMacKeychain({'relay_url': 'wss://relay.example'});
    final store = await IdentityStore().active();
    final url = await store.relayUrl();
    expect(url, isNotNull);
    await expectLater(
      store.saveRelayUrl(null),
      throwsA(isA<PlatformException>()),
    );
  });

  test('other keychain errors are still errors', () async {
    _mockMacKeychain({}, deleteError: PlatformException(code: 'denied'));
    await expectLater(
      (await IdentityStore().active()).saveRelayUrl(null),
      throwsA(isA<PlatformException>()),
    );
  });
}
