import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:package_info_plus/package_info_plus.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart' as rust;
import '../utils/describe_error.dart';

// Set by official builds (`--dart-define`, from .env or CI's variables).
// Without them the app never checks.
const _buildUrl = String.fromEnvironment('STASH_UPDATE_URL');
const _buildKey = String.fromEnvironment('STASH_UPDATE_KEY');

enum UpdateChannel { stable, dev }

/// A newer build for this platform, from the channel's signed manifest.
class UpdateInfo {
  final String version;
  final int build;
  final int protocol;
  final String notes;
  final Uri url;
  final String sha256;
  final int size;

  /// Published builds with newer code than this one, say dev builds after
  /// the release tag of a stable one. Apps on them don't take this.
  final List<int> olderThan;

  const UpdateInfo({
    required this.version,
    required this.build,
    required this.protocol,
    required this.notes,
    required this.url,
    required this.sha256,
    required this.size,
    this.olderThan = const [],
  });

  /// `url` is absolute, or relative to the update URL.
  factory UpdateInfo.fromJson(Map<String, dynamic> json, Uri root) =>
      UpdateInfo(
        version: json['version'] as String,
        build: json['build'] as int,
        protocol: json['protocol'] as int,
        notes: json['notes'] as String? ?? '',
        url: root.resolve(json['url'] as String),
        sha256: json['sha256'] as String,
        size: json['size'] as int,
        olderThan: [
          for (final build in json['older_than'] as List? ?? const [])
            build as int,
        ],
      );
}

/// Checks `<update url>/<channel>/latest.json`: `{"manifest", "signature"}`,
/// both base64, signed with the release key by `stash-release`.
typedef OpenManifest = String Function(
  String manifest,
  String signature,
  String publicKey,
);

/// Checks a downloaded package against the manifest and installs it. Returns
/// the command to start before quitting: the program, then its arguments.
typedef InstallPackage = Future<List<String>> Function(
  String package,
  String sha256,
  int size,
);

class UpdateChecker extends ChangeNotifier {
  static const _channelKey = 'stash.update_channel';
  static const _autoKey = 'stash.update_auto';
  static const _lastCheckKey = 'stash.update_last_check';
  static const _dismissedKey = 'stash.update_dismissed_build';
  static const _interval = Duration(hours: 24);

  UpdateChecker({
    String? baseUrl,
    String? publicKey,
    String? platform,
    bool? packaged,
    this.client,
    OpenManifest? openManifest,
    Future<int> Function()? installedBuild,
    bool Function()? canInstallHere,
    InstallPackage? installPackage,
    this.timeout = const Duration(seconds: 10),
  }) : _baseUrl = baseUrl ?? (kDebugMode ? '' : _buildUrl),
       _publicKey = publicKey ?? _buildKey,
       platform = platform ?? _hostPlatform(),
       packaged = packaged ?? _isPackaged(),
       _openManifest = openManifest ?? _openWithRust,
       _installedBuild = installedBuild ?? _packageBuild,
       _canInstallHere = canInstallHere ?? _canInstallWithRust,
       _installPackage = installPackage ?? _installWithRust;

  final String _baseUrl;
  final String _publicKey;

  /// For a response to start, and between parts of a download.
  final Duration timeout;

  /// For tests. Each check opens and closes its own client without one.
  final http.Client? client;
  final OpenManifest _openManifest;
  final Future<int> Function() _installedBuild;
  final bool Function() _canInstallHere;
  final InstallPackage _installPackage;
  bool? _canInstall;

  /// This platform's key in the manifest, or null where there are no builds.
  final String? platform;

  /// Installed by a Linux package manager, which updates it too.
  final bool packaged;

  UpdateChannel channel = UpdateChannel.stable;
  bool autoCheck = true;
  DateTime? lastChecked;
  UpdateInfo? available;
  String? error;
  bool checking = false;

  /// While [install] runs. [installProgress] is the share downloaded, null
  /// once the download is done and the files are being swapped.
  bool installing = false;
  double? installProgress;
  String? installError;
  int _dismissedBuild = 0;
  Timer? _timer;
  Future<void>? _running;
  UpdateChannel? _runningChannel;

  /// False for builds without an update server, debug builds, packages, and
  /// platforms without builds.
  bool get enabled =>
      !packaged &&
      _baseUrl.isNotEmpty &&
      _publicKey.isNotEmpty &&
      platform != null;

  /// Whether [install] works here: the portable Windows build or the macOS
  /// bundle, in a folder it can write to. Elsewhere the update downloads in
  /// the browser.
  bool get canInstall =>
      enabled &&
      (platform == 'windows-x64' || platform == 'macos') &&
      (_canInstall ??= _canInstallHere());

  /// [available], unless the banner for that build was closed.
  bool get showBanner =>
      available != null && available!.build > _dismissedBuild;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    channel =
        UpdateChannel.values.asNameMap()[prefs.getString(_channelKey)] ??
        UpdateChannel.stable;
    autoCheck = prefs.getBool(_autoKey) ?? true;
    final last = prefs.getInt(_lastCheckKey);
    lastChecked = last == null
        ? null
        : DateTime.fromMillisecondsSinceEpoch(last);
    _dismissedBuild = prefs.getInt(_dismissedKey) ?? 0;
    notifyListeners();
    _schedule();
  }

  Future<void> setChannel(UpdateChannel value) async {
    if (value == channel) return;
    channel = value;
    available = null;
    error = null;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_channelKey, value.name);
    await check();
  }

  Future<void> setAutoCheck(bool value) async {
    if (value == autoCheck) return;
    autoCheck = value;
    notifyListeners();
    _schedule();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_autoKey, value);
  }

  /// Hides the banner until a newer build than [available] comes out.
  Future<void> dismiss() async {
    final build = available?.build;
    if (build == null) return;
    _dismissedBuild = build;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setInt(_dismissedKey, build);
  }

  /// A check while one runs waits for that one.
  /// A check while one for the same channel runs waits for that one. After
  /// a channel switch, a check of the new channel follows the running one.
  Future<void> check() {
    if (!enabled) return Future.value();
    final running = _running;
    if (running != null) {
      return _runningChannel == channel
          ? running
          : running.then((_) => check());
    }
    _runningChannel = channel;
    return _running = _check(channel).whenComplete(() {
      _running = null;
      _runningChannel = null;
    });
  }

  /// Results land only while [channel] is still [requested].
  Future<void> _check(UpdateChannel requested) async {
    checking = true;
    notifyListeners();
    final httpClient = client ?? http.Client();
    try {
      final root = Uri.parse(_baseUrl.endsWith('/') ? _baseUrl : '$_baseUrl/');
      final resp = await httpClient
          .get(root.resolve('${requested.name}/latest.json'))
          .timeout(timeout);
      if (resp.statusCode != 200) {
        throw UpdateCheckException(
          'the update server answered ${resp.statusCode}',
        );
      }
      final Map<String, dynamic> manifest;
      try {
        final envelope = jsonDecode(resp.body) as Map<String, dynamic>;
        manifest = jsonDecode(
          _openManifest(
            envelope['manifest'] as String,
            envelope['signature'] as String,
            _publicKey,
          ),
        ) as Map<String, dynamic>;
      } on TypeError {
        throw const UpdateCheckException(
          'the update server sent something that is not a manifest',
        );
      } on FormatException {
        throw const UpdateCheckException(
          'the update server sent something that is not a manifest',
        );
      }
      if (manifest['channel'] != requested.name) {
        throw UpdateCheckException(
          'the ${requested.name} manifest is for ${manifest['channel']}',
        );
      }
      final entry = (manifest['platforms'] as Map<String, dynamic>?)?[platform];
      final info = entry == null
          ? null
          : UpdateInfo.fromJson(entry as Map<String, dynamic>, root);
      final installed = await _installedBuild();
      if (channel != requested) return;
      // A higher build number, but not older code than the installed build,
      // as a stable build can be for someone coming from dev.
      available =
          info != null &&
              info.build > installed &&
              !info.olderThan.contains(installed)
          ? info
          : null;
      error = null;
      lastChecked = DateTime.now();
      final prefs = await SharedPreferences.getInstance();
      await prefs.setInt(_lastCheckKey, lastChecked!.millisecondsSinceEpoch);
    } catch (e) {
      if (channel == requested) error = describeError(e);
    } finally {
      if (client == null) httpClient.close();
      checking = false;
      notifyListeners();
    }
  }

  /// Downloads [available] and installs it. Returns the command to start in
  /// place of this process, or null when it failed, with the reason in
  /// [installError].
  Future<List<String>?> install() async {
    final update = available;
    if (update == null || installing || !canInstall) return null;
    installing = true;
    installProgress = 0;
    installError = null;
    notifyListeners();
    final httpClient = client ?? http.Client();
    Directory? temp;
    try {
      temp = await Directory.systemTemp.createTemp('stash-update-');
      final package = File('${temp.path}${Platform.pathSeparator}update.zip');
      final resp = await httpClient
          .send(http.Request('GET', update.url))
          .timeout(timeout);
      if (resp.statusCode != 200) {
        throw UpdateCheckException(
          'the update server answered ${resp.statusCode}',
        );
      }
      final sink = package.openWrite();
      var received = 0;
      var shownPercent = 0;
      try {
        // Fails a download that stalls, not only one that never starts.
        await for (final chunk in resp.stream.timeout(timeout)) {
          received += chunk.length;
          if (received > update.size) {
            throw const UpdateCheckException(
              'the download is larger than the update server said',
            );
          }
          sink.add(chunk);
          final percent = received * 100 ~/ update.size;
          if (percent != shownPercent) {
            shownPercent = percent;
            installProgress = received / update.size;
            notifyListeners();
          }
        }
      } finally {
        await sink.close();
      }
      installProgress = null;
      notifyListeners();
      return await _installPackage(package.path, update.sha256, update.size);
    } catch (e) {
      installError = describeError(e);
      return null;
    } finally {
      if (client == null) httpClient.close();
      try {
        await temp?.delete(recursive: true);
      } on FileSystemException {
        // Left in the temp folder for the system to clear.
      }
      installing = false;
      installProgress = null;
      notifyListeners();
    }
  }

  void _schedule() {
    _timer?.cancel();
    _timer = null;
    if (!enabled || !autoCheck) return;
    unawaited(check());
    _timer = Timer.periodic(_interval, (_) => unawaited(check()));
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  static String? _hostPlatform() {
    if (kIsWeb) return null;
    if (Platform.isWindows) return 'windows-x64';
    if (Platform.isLinux) return 'linux-x64';
    if (Platform.isAndroid) return 'android';
    if (Platform.isMacOS) return 'macos';
    return null;
  }

  /// Packages add this file, see linux/packaging/README.md.
  static bool _isPackaged() =>
      !kIsWeb &&
      Platform.isLinux &&
      File('${File(Platform.resolvedExecutable).parent.path}/data/packaged')
          .existsSync();

  static String _openWithRust(
    String manifest,
    String signature,
    String publicKey,
  ) => rust.openUpdateManifest(
    manifest: manifest,
    signature: signature,
    publicKey: publicKey,
  );

  static bool _canInstallWithRust() => rust.canInstallUpdate();

  static Future<List<String>> _installWithRust(
    String package,
    String sha256,
    int size,
  ) => rust.installUpdate(
    package: package,
    sha256: sha256,
    size: BigInt.from(size),
  );

  static Future<int> _packageBuild() async =>
      int.tryParse((await PackageInfo.fromPlatform()).buildNumber) ?? 0;
}

class UpdateCheckException implements Exception {
  final String message;
  const UpdateCheckException(this.message);

  @override
  String toString() => message;
}
