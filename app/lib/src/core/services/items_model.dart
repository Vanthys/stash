import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import '../utils/item_ids.dart';
import '../utils/looks_like_url.dart';
import 'attachment_store.dart';
import 'previews.dart';
import 'stash_service.dart';

/// Items, the dashboard query, attachments and transfer progress.
class ItemsModel extends ChangeNotifier {
  ItemsModel(this._session);

  final StashService _session;

  static const _viewSortKey = 'stash.view_sort';
  static const _viewGroupKey = 'stash.view_group';

  List<ItemView> items = [];

  /// Items with files still being read and stored, newest first.
  final List<PendingItem> pendingItems = [];

  /// Null if the item is no longer in the list.
  ItemView? itemById(Uint8List id) {
    for (final item in items) {
      if (bytesEqual(item.id, id)) return item;
    }
    return null;
  }

  /// Oldest first, which is the order a group is shown in.
  List<ItemView> itemsInGroup(Uint8List groupId) {
    final members = [
      for (final item in items)
        if (item.groupId != null && bytesEqual(item.groupId!, groupId)) item,
    ];
    members.sort((a, b) => a.createdAtMs.compareTo(b.createdAtMs));
    return members;
  }

  /// Filtered in Rust. [items] stays unfiltered.
  ItemQuery query = defaultItemQuery;
  List<ItemGroup> results = [];

  bool get isFiltering =>
      query.text.trim().isNotEmpty ||
      query.kinds.isNotEmpty ||
      query.unsyncedOnly;

  Timer? _queryDebounce;
  int _queryGeneration = 0;

  late final AttachmentStore _attachments = AttachmentStore(
    () => _session.handle,
    onDownloadFinished: _clearProgress,
  );

  /// Per item, so a progress tick rebuilds only what shows that item.
  /// Cleared when the transfer finishes; `synced` reports the outcome.
  final Map<String, ValueNotifier<TransferProgressInfo?>> _transferProgress =
      {};

  Future<void> attach() async {
    await _attachments.init();
    await _loadView();
    await purgeExpired();
    _purgeTimer = Timer.periodic(_purgeInterval, (_) => purgeExpired());
    await refresh();
  }

  /// Expired items go on every device by themselves, so a late tick only
  /// shows one a little longer.
  static const _purgeInterval = Duration(seconds: 15);
  Timer? _purgeTimer;

  /// The Rust side tells the list about each item it removes.
  Future<void> purgeExpired() async {
    if (!_session.hasHandle) return;
    try {
      await _session.handle.itemsPurgeExpired();
    } catch (e) {
      debugPrint('purgeExpired failed: $e');
    }
  }

  /// Screens update once the next attach loads new data.
  void detach() {
    _purgeTimer?.cancel();
    _purgeTimer = null;
    items = [];
    pendingItems.clear();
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
    final removed = itemById(id);
    items.removeWhere((i) => bytesEqual(i.id, id));
    if (removed != null) _attachments.forget(removed.attachments);
    _clearProgress(idKey(id));
    _scheduleQuery();
    notifyListeners();
  }

  void onProgress(Uint8List id, TransferProgressInfo progress) =>
      _progressNotifier(idKey(id)).value = progress;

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

  /// Text plus any number of files, as one item. Returns once everything is
  /// stored locally. The upload runs on, and its outcome arrives as an
  /// ItemUpsert. With files, a placeholder shows from the start, since
  /// reading and encrypting a large file takes a moment. With [ttl] the item
  /// disappears from every device that long from now.
  Future<void> addItem({
    String text = '',
    List<NewAttachment> files = const [],
    Uint8List? groupId,
    Duration? ttl,
  }) async {
    // Some apps share URLs with stray whitespace; a link is stored bare.
    if (looksLikeUrl(text)) text = text.trim();
    if (text.trim().isEmpty && files.isEmpty) return;
    final handle = _session.handle;
    final ttlMs = ttl == null ? null : BigInt.from(ttl.inMilliseconds);
    if (files.isEmpty) {
      await handle.itemAdd(
        text: text,
        attachments: [],
        groupId: groupId,
        ttlMs: ttlMs,
      );
      return;
    }
    final pending = PendingItem(
      files.length == 1 ? files.single.name : '${files.length} files',
      _kindOfFiles(files),
    );
    pendingItems.insert(0, pending);
    notifyListeners();
    try {
      final blobIds = <Uint8List>[];
      for (final file in files) {
        final bytes = await file.readBytes();
        final preview = await computePreview(
          mimeType: file.mimeType,
          bytes: bytes,
          path: file.path,
        );
        final staged = await handle.attachmentStage(
          name: file.name,
          mimeType: file.mimeType,
          plaintext: bytes,
          preview: preview,
        );
        blobIds.add(staged.blobId);
      }
      final view = await handle.itemAdd(
        text: text,
        attachments: blobIds,
        groupId: groupId,
        ttlMs: ttlMs,
      );
      unawaited(
        handle
            .itemRetrySync(id: view.id)
            .then(
              (_) {},
              onError: (Object e) => debugPrint('addItem: sync failed: $e'),
            ),
      );
      // So the real card replaces the placeholder in one frame, without waiting for the query debounce.
      await _runQuery();
    } finally {
      pendingItems.remove(pending);
      notifyListeners();
    }
  }

  /// Each file as an item of its own, all in one new group. Text, if any,
  /// becomes the group's first item, so it titles the group.
  Future<void> addGroup({
    String text = '',
    required List<NewAttachment> files,
    Duration? ttl,
  }) async {
    final groupId = await newGroupId();
    if (text.trim().isNotEmpty) {
      await addItem(text: text, groupId: groupId, ttl: ttl);
    }
    for (final file in files) {
      await addItem(files: [file], groupId: groupId, ttl: ttl);
    }
  }

  /// Last write wins. Attachments stay. False if the item is gone.
  Future<bool> editText(Uint8List id, String text) async {
    final view = await _session.handle.itemEdit(id: id, text: text);
    return view != null;
  }

  /// The item's group, if it has others in it. A group id left on a lone
  /// item, as from before groups of one dissolved, counts as none.
  Uint8List? groupOf(ItemView item) {
    final groupId = item.groupId;
    if (groupId == null) return null;
    var count = 0;
    for (final other in items) {
      if (other.groupId != null &&
          bytesEqual(other.groupId!, groupId) &&
          ++count == 2) {
        return groupId;
      }
    }
    return null;
  }

  /// Last write wins, on every device. Null takes the items out of their
  /// groups. A group left with a single item dissolves.
  Future<void> setItemsGroup(List<Uint8List> ids, Uint8List? groupId) async {
    await _session.handle.itemsSetGroup(ids: ids, groupId: groupId);
    await _refreshNow();
  }

  /// Puts [dragged] in [target]'s group, starting a new one if the target is alone.
  Future<void> groupWith(ItemView dragged, ItemView target) async {
    final existing = groupOf(target);
    await setItemsGroup(
      existing == null ? [target.id, dragged.id] : [dragged.id],
      existing ?? await newGroupId(),
    );
  }

  Future<void> removeItem(Uint8List id) => removeItems([id]);

  /// A group left with a single item dissolves.
  Future<void> removeItems(List<Uint8List> ids) async {
    await _session.handle.itemsRemove(ids: ids);
    await _refreshNow();
  }

  /// So the grid shows a local change in one step, without waiting for the
  /// item events and the query debounce.
  Future<void> _refreshNow() async {
    _queryDebounce?.cancel();
    await refresh();
  }

  /// Last write wins, on every device. An empty name falls back to the first item.
  Future<void> renameGroup(Uint8List groupId, String name) =>
      _session.handle.groupRename(groupId: groupId, name: name);

  Future<void> removeGroup(Uint8List groupId) =>
      removeItems([for (final item in itemsInGroup(groupId)) item.id]);

  Future<void> retrySyncItem(Uint8List id) async {
    await _session.handle.itemRetrySync(id: id);
  }

  // --- Attachments ---------------------------------------------------------

  Future<Uint8List?> attachmentBytes(
    Uint8List itemId,
    AttachmentView attachment,
  ) => _attachments.bytes(itemId, attachment);

  /// For images. A cache miss still decrypts the full attachment. Null if
  /// [cancelled] before generating starts.
  Future<Uint8List?> imageThumbnail(
    Uint8List itemId,
    AttachmentView attachment, {
    int maxDimension = 400,
    bool Function()? cancelled,
  }) => _attachments.imageThumbnail(
    itemId,
    attachment,
    maxDimension: maxDimension,
    cancelled: cancelled,
  );

  /// For other thumbnail generation, so it shares the image limit.
  Future<T?> runThumbnailJob<T>(
    Future<T> Function() job, {
    bool Function()? cancelled,
  }) => _attachments.thumbnailJobs.run(job, cancelled: cancelled);

  /// Doesn't generate a thumbnail on a miss.
  Future<Uint8List?> cachedThumbnail(AttachmentView attachment) =>
      _attachments.cachedThumbnail(attachment);

  Future<void> cacheThumbnail(AttachmentView attachment, Uint8List bytes) =>
      _attachments.cacheThumbnail(attachment, bytes);

  /// For APIs that need a file path. Plaintext on disk: callers must pass the
  /// path to [releaseAttachmentTempFile].
  Future<String?> attachmentTempFilePath(
    Uint8List itemId,
    AttachmentView attachment,
  ) => _attachments.tempFilePath(itemId, attachment);

  void releaseAttachmentTempFile(String path) =>
      _attachments.releaseTempFile(path);

  // --- Transfer progress ---------------------------------------------------

  /// Null while no transfer is running.
  ValueListenable<TransferProgressInfo?> transferProgress(Uint8List id) =>
      _progressNotifier(idKey(id));

  ValueNotifier<TransferProgressInfo?> _progressNotifier(String key) =>
      _transferProgress.putIfAbsent(key, () => ValueNotifier(null));

  void _clearProgress(String key) => _transferProgress[key]?.value = null;

  @override
  void dispose() {
    _queryDebounce?.cancel();
    _purgeTimer?.cancel();
    super.dispose();
  }
}

/// A file to add. `path` is only needed for video previews.
class NewAttachment {
  NewAttachment({
    required this.name,
    required this.mimeType,
    required this.readBytes,
    this.path,
  });

  final String name;
  final String mimeType;
  final Future<Uint8List> Function() readBytes;
  final String? path;
}

/// An item with files, shown until it exists.
class PendingItem {
  PendingItem(this.label, this.kind);

  final String label;
  final ItemKind kind;
}

/// Mirrors `classify_attachment` in core/search/src/kind.rs.
ItemKind attachmentKindOf(String mimeType, String name) {
  if (mimeType.startsWith('image/')) return ItemKind.image;
  if (mimeType.startsWith('video/')) return ItemKind.video;
  if (mimeType == 'application/pdf' || name.toLowerCase().endsWith('.pdf')) {
    return ItemKind.pdf;
  }
  return ItemKind.file;
}

/// Mirrors `classify` in core/search/src/kind.rs for an item with files.
ItemKind _kindOfFiles(List<NewAttachment> files) {
  final kinds = files.map((f) => attachmentKindOf(f.mimeType, f.name)).toSet();
  return kinds.length == 1 ? kinds.single : ItemKind.file;
}
