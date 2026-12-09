import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/share_intent_service.dart';
import 'package:stash/src/core/services/stash_service.dart';

/// Plays the Android side of `stash/share`: a queue of shares.
class _FakeAndroid {
  _FakeAndroid(this.channel) {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
          calls.add(call.method);
          switch (call.method) {
            case 'peek':
              return List<Object?>.of(queue);
            case 'take':
              final taken = List<Object?>.of(queue);
              queue.clear();
              return taken;
            case 'release':
              released.add(call.arguments as String);
              return null;
          }
          return null;
        });
  }

  final MethodChannel channel;
  final queue = <Map<String, Object?>>[];
  final calls = <String>[];
  final released = <String>[];

  /// What `ShareReceiver.kt` sends when a share has been copied.
  Future<void> announce() =>
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .handlePlatformMessage(
            channel.name,
            const StandardMethodCodec().encodeMethodCall(
              const MethodCall('available'),
            ),
            (_) {},
          );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel('stash/share-test');
  late _FakeAndroid android;
  late List<String> saved;

  ShareIntentService service({bool supported = true}) =>
      ShareIntentService.withSaver(
        (text, files) async => saved.add(
          [text, for (final f in files) '${f.name}:${f.mimeType}'].join('|'),
        ),
        supported: supported,
        channel: channel,
      );

  setUp(() {
    android = _FakeAndroid(channel);
    saved = [];
  });

  test('peeking leaves the share for start', () async {
    android.queue.add({'text': 'hello', 'files': <Object?>[]});
    final shares = service();

    final peeked = await shares.peekInitial();
    expect(peeked.single.text, 'hello');
    expect(saved, isEmpty);

    await shares.start();
    expect(saved, ['hello']);
    expect(android.queue, isEmpty);
  });

  test('a share is one item: its text and all its files', () async {
    android.queue.add({
      'text': 'look',
      'files': [
        {'path': '/c/0/a.png', 'name': 'a.png', 'mimeType': 'image/png'},
        {'path': '/c/1/b.pdf', 'name': 'b.pdf', 'mimeType': null},
      ],
      'dir': '/c',
    });
    await service().start();

    // Without a type from Android, the name decides.
    expect(saved, ['look|a.png:image/png|b.pdf:application/pdf']);
    expect(android.released, ['/c']);
  });

  test('a share arriving while running is saved', () async {
    final shares = service();
    await shares.start();
    expect(saved, isEmpty);

    android.queue.add({'text': 'https://example.com', 'dir': '/d'});
    await android.announce();
    await pumpEventQueue();

    expect(saved, ['https://example.com']);
    expect(android.released, ['/d']);
  });

  test('a failed save still frees the copied files', () async {
    android.queue.add({'text': 'x', 'dir': '/e'});
    await ShareIntentService.withSaver(
      (_, _) async => throw Exception('stash closed'),
      supported: true,
      channel: channel,
    ).start();
    expect(android.released, ['/e']);
  });

  test('does nothing where shares are not received', () async {
    android.queue.add({'text': 'hello'});
    final shares = service(supported: false);
    expect(await shares.peekInitial(), isEmpty);
    await shares.start();
    expect(android.calls, isEmpty);
    expect(saved, isEmpty);
  });

  test('NewAttachment keeps a type Android gave', () {
    final a = NewAttachment.fromFile(
      name: 'x.bin',
      mimeType: 'image/heic',
      readBytes: () async => Uint8List(0),
    );
    expect(a.mimeType, 'image/heic');
  });
}
