import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import '../utils/item_ids.dart';
import '../utils/looks_like_url.dart';
import 'attachment_store.dart';
import 'stash_service.dart';

/// Items, the dashboard query, attachments and transfer progress.
class ItemsModel extends ChangeNotifier {
  ItemsModel(this._session);

  final StashService _session;

  static const _viewSortKey = 'stash.view_sort';
  static const _viewGroupKey = 'stash.view_group';

  List<ItemView> items = [];

  /// Files still being read and stored, newest first.
  final List<PendingFile> pendingFiles = [];

  /// Null if the item is no longer in the list.
  ItemView? itemById(Uint8List id) {
    for (final item in items) {
      if (bytesEqual(item.id, id)) return item;
    }
    return null;
  }

  /// Filtered in Rust. [items] stays unfiltered.
  ItemQuery query = defaultItemQuery;
  List<ItemGroup> results = [];

  bool get isFiltering => query.text.trim().isNotEmpty || query.kinds.isNotEmpty || query.unsyncedOnly;

  Timer? _queryDebounce;
  int _queryGeneration = 0;

  late final AttachmentStore _attachments = AttachmentStore(() => _session.handle, onDownloadFinished: _clearProgress);

  /// Per item, so a progress tick rebuilds only what shows that item.
  /// Cleared when the transfer finishes; `synced` reports the outcome.
  final Map<String, ValueNotifier<TransferProgressInfo?>> _transferProgress = {};

  Future<void> attach() async {
    await _attachments.init();
    await _loadView();
    await refresh();
  }

  /// Screens update once the next attach loads new data.
  void detach() {
    items = [];
    pendingFiles.clear();
    _queryDebounce?.cancel();
    _queryGeneration++;
    query = defaultItemQuery;
    results = [];
    _attachments.clearMemory();
    for (final progress in _transferProgress.values) {
      progress.value = null;
    }
  }

  Future<void> purgeTempFiles() => _attachments.purgeTempFiles();

  Future<void> refresh() async {
    items = await _session.handle.itemsList();
    await _runQuery();
    notifyListeners();
  }

  void onUpsert(ItemView item) {
    final idx = items.indexWhere((i) => bytesEqual(i.id, item.id));
    if (idx >= 0) {
      items[idx] = item;
    } else {
      items.insert(0, item);
    }
    // A finished upload always ends in an ItemUpsert.
    _clearProgress(idKey(item.id));
    _scheduleQuery();
    notifyListeners();
  }

  void onRemoved(Uint8List id) {
    items.removeWhere((i) => bytesEqual(i.id, id));
    _attachments.forget(id);
    _clearProgress(idKey(id));
    _scheduleQuery();
    notifyListeners();
  }

  void onProgress(Uint8List id, TransferProgressInfo progress) => _progressNotifier(idKey(id)).value = progress;

  // --- Query ---------------------------------------------------------------

  void setQuery(ItemQuery next, {bool debounce = false}) {
    query = next;
    notifyListeners();
    _queryDebounce?.cancel();
    if (debounce) {
      _queryDebounce = Timer(const Duration(milliseconds: 150), _rerunQuery);
    } else {
      _rerunQuery();
    }
  }

  /// Sort and grouping persist, unlike filters.
  Future<void> setView({SortOrder? sort, GroupBy? groupBy}) async {
    setQuery(query.copyWith(sort: sort, groupBy: groupBy));
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_viewSortKey, query.sort.name);
    await prefs.setString(_viewGroupKey, query.groupBy.name);
  }

  Future<void> _loadView() async {
    final prefs = await SharedPreferences.getInstance();
    query = defaultItemQuery.copyWith(
      sort: SortOrder.values.asNameMap()[prefs.getString(_viewSortKey)],
      groupBy: GroupBy.values.asNameMap()[prefs.getString(_viewGroupKey)],
    );
  }

  void _rerunQuery() => unawaited(_runQuery().then((_) => notifyListeners()));

  /// Coalesces item event bursts into at most one query per window.
  void _scheduleQuery() {
    if (_queryDebounce?.isActive ?? false) return;
    _queryDebounce = Timer(const Duration(milliseconds: 250), _rerunQuery);
  }

  Future<void> _runQuery() async {
    if (!_session.hasHandle) return;
    final generation = ++_queryGeneration;
    final groups = await _session.handle.itemsQuery(
      query: query,
      utcOffsetMinutes: DateTime.now().timeZoneOffset.inMinutes,
    );
    // Superseded by a newer query.
    if (generation != _queryGeneration) return;
    results = groups;
  }

  // --- Changes -------------------------------------------------------------

  /// Obvious URLs become links, since some apps share them as plain text.
  Future<void> addTextItem(String text) async {
    final trimmed = text.trim();
    if (looksLikeUrl(trimmed)) return addLinkItem(trimmed);
    await _session.handle.itemAdd(contentType: 'text/plain', payload: Uint8List.fromList(utf8.encode(text)));
  }

  Future<void> addLinkItem(String url) async {
    await _session.handle.itemAdd(contentType: 'text/uri-list', payload: Uint8List.fromList(utf8.encode(url)));
  }

  /// Returns once the file is stored locally. The upload runs on, and its
  /// outcome arrives as an ItemUpsert. A placeholder shows from the start,
  /// since reading and encrypting a large file takes a moment.
  Future<void> addFileItem({
    required String mimeType,
    required String fileName,
    required Future<Uint8List> Function() readBytes,
  }) async {
    final pending = PendingFile(fileName, _kindOf(mimeType, fileName));
    pendingFiles.insert(0, pending);
    notifyListeners();
    try {
      final handle = _session.handle;
      final view = await handle.itemAddAttachment(
        contentType: fileName,
        mimeType: mimeType,
        plaintext: await readBytes(),
      );
      unawaited(
        handle
            .itemRetrySync(id: view.id)
            .then((_) {}, onError: (Object e) => debugPrint('addFileItem: sync failed: $e')),
      );
      // So the real card replaces the placeholder in one frame, without waiting for the query debounce.
      await _runQuery();
    } finally {
      pendingFiles.remove(pending);
      notifyListeners();
    }
  }

  /// Last write wins. Keeps the content type. False if the item is gone.
  Future<bool> editTextItem(Uint8List id, String text) async {
    final view = await _session.handle.itemEdit(id: id, payload: Uint8List.fromList(utf8.encode(text)));
    return view != null;
  }

  Future<void> removeItem(Uint8List id) => _session.handle.itemRemove(id: id);

  Future<void> retrySyncItem(Uint8List id) async {
    await _session.handle.itemRetrySync(id: id);
  }

  // --- Attachments ---------------------------------------------------------

  Future<Uint8List?> attachmentBytes(Uint8List id) => _attachments.bytes(id);

  /// A cache miss still decrypts the full attachment.
  Future<Uint8List?> thumbnailBytes(Uint8List id, {int maxDimension = 400}) =>
      _attachments.thumbnail(id, maxDimension: maxDimension);

  /// Doesn't generate a thumbnail on a miss.
  Future<Uint8List?> cachedThumbnail(Uint8List id) => _attachments.cachedThumbnail(id);

  Future<void> cacheThumbnail(Uint8List id, Uint8List bytes) => _attachments.cacheThumbnail(id, bytes);

  /// For APIs that need a file path. Plaintext on disk: callers must pass the
  /// path to [releaseAttachmentTempFile].
  Future<String?> attachmentTempFilePath(ItemView item) => _attachments.tempFilePath(item);

  void releaseAttachmentTempFile(String path) => _attachments.releaseTempFile(path);

  // --- Transfer progress ---------------------------------------------------

  /// Null while no transfer is running.
  ValueListenable<TransferProgressInfo?> transferProgress(Uint8List id) => _progressNotifier(idKey(id));

  ValueNotifier<TransferProgressInfo?> _progressNotifier(String key) =>
      _transferProgress.putIfAbsent(key, () => ValueNotifier(null));

  void _clearProgress(String key) => _transferProgress[key]?.value = null;

  @override
  void dispose() {
    _queryDebounce?.cancel();
    super.dispose();
  }
}

/// A file being added, shown until its item exists.
class PendingFile {
  PendingFile(this.name, this.kind);

  final String name;
  final ItemKind kind;
}

/// Mirrors `classify` in core/search/src/kind.rs.
ItemKind _kindOf(String mimeType, String fileName) {
  if (mimeType.startsWith('image/')) return ItemKind.image;
  if (mimeType.startsWith('video/')) return ItemKind.video;
  if (mimeType == 'application/pdf' || fileName.toLowerCase().endsWith('.pdf')) return ItemKind.pdf;
  return ItemKind.file;
}
