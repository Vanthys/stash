import 'dart:async';
import 'dart:io' show File;

import 'package:flutter/foundation.dart';
import 'package:mime/mime.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import '../../rust_api.dart' as rust show newItemSection;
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
  static const _pinnedKey = 'stash.pinned_groups';

  List<ItemView> items = [];

  /// Items with files still being read and stored, newest first.
  final List<PendingItem> pendingItems = [];

  /// Null if the item is no longer in the list.
  ItemView? itemById(String id) {
    for (final item in items) {
      if (item.id == id) return item;
    }
    return null;
  }

  /// The newest item with text, a note or a link: what "Copy latest" copies.
  ItemView? get latestWithText {
    ItemView? latest;
    for (final item in items) {
      if (item.text.trim().isEmpty) continue;
      if (latest == null || item.createdAtMs > latest.createdAtMs) {
        latest = item;
      }
    }
    return latest;
  }

  /// Oldest first, which is the order a group is shown in.
  List<ItemView> itemsInGroup(String groupId) {
    final members = [
      for (final item in items)
        if (item.groupId == groupId) item,
    ];
    members.sort((a, b) => a.createdAtMs.compareTo(b.createdAtMs));
    return members;
  }

  /// Filtered in Rust. [items] stays unfiltered.
  ItemQuery query = defaultItemQuery;
  List<ItemGroup> results = [];

  /// The query [results] are for. Follows [query] once they are in.
  ItemQuery resultsQuery = defaultItemQuery;

  /// Shows only this group's items, or all items when null. Keeps the search.
  void openGroup(String? groupId) => setQuery(
    query.copyWith(kinds: const [], unsyncedOnly: false).inGroup(groupId),
  );

  /// Back to all items once the open group has dissolved.
  void _leaveDissolvedGroup() {
    final groupId = query.groupId;
    if (groupId != null && itemsInGroup(groupId).length < 2) {
      query = query.inGroup(null);
    }
  }

  /// Ids of the groups kept at the top of the sidebar, in the order they were
  /// pinned. Only on this device for now.
  List<String> pinnedGroups = const [];

  Future<void> togglePinnedGroup(String groupId) async {
    pinnedGroups = pinnedGroups.contains(groupId)
        ? [
            for (final id in pinnedGroups)
              if (id != groupId) id,
          ]
        : [...pinnedGroups, groupId];
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setStringList(_pinnedKey, pinnedGroups);
  }

  /// Forgets what belongs to the stash this device leaves.
  Future<void> clearStored() async {
    pinnedGroups = const [];
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_pinnedKey);
  }

  bool get isFiltering => query.groupId != null || query.picksItems;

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

  /// Ticks when a missing attachment may have become reachable: after a sync,
  /// or when nearby devices change. Thumbnails that failed to fetch retry then.
  Listenable get attachmentSourcesChanged => _attachmentSources;
  final ValueNotifier<int> _attachmentSources = ValueNotifier(0);

  void onAttachmentSourcesChanged() => _attachmentSources.value++;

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
    resultsQuery = defaultItemQuery;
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
    final idx = items.indexWhere((i) => i.id == item.id);
    if (idx >= 0) {
      items[idx] = item;
    } else {
      items.insert(0, item);
    }
    // A finished upload always ends in an ItemUpsert.
    _clearProgress(item.id);
    _leaveDissolvedGroup();
    _scheduleQuery();
    notifyListeners();
  }

  void onRemoved(String id) {
    final removed = itemById(id);
    items.removeWhere((i) => i.id == id);
    if (removed != null) _attachments.forget(removed.attachments);
    _clearProgress(id);
    _leaveDissolvedGroup();
    _scheduleQuery();
    notifyListeners();
  }

  void onProgress(String id, TransferProgressInfo progress) =>
      _progressNotifier(id).value = progress;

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
    pinnedGroups = prefs.getStringList(_pinnedKey) ?? const [];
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
    _leaveDissolvedGroup();
    final generation = ++_queryGeneration;
    final asked = query;
    final groups = await _session.handle.itemsQuery(
      query: asked,
      utcOffsetMinutes: DateTime.now().timeZoneOffset.inMinutes,
    );
    // Superseded by a newer query.
    if (generation != _queryGeneration) return;
    results = groups;
    resultsQuery = asked;
  }

  /// The section key and label an item of [kind] added now shows under, in
  /// the current grouping.
  (String, String) newItemSection(ItemKind kind) {
    final section = rust.newItemSection(kind: kind, groupBy: query.groupBy);
    return (section.key, section.label);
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
    String? groupId,
    Duration? ttl,
  }) async {
    // Some apps share URLs with stray whitespace; a link is stored bare.
    if (looksLikeUrl(text)) text = text.trim();
    if (text.trim().isEmpty && files.isEmpty) return;
    final handle = _session.handle;
    final ttlMs = ttl?.inMilliseconds;
    if (files.isEmpty) {
      await handle.itemAdd(
        text: text,
        attachments: [],
        groupId: groupId,
        ttlMs: ttlMs,
      );
      await _queryNow();
      return;
    }
    final pending = PendingItem(
      files.length == 1 ? files.single.name : '${files.length} files',
      filesKind(
        files: [
          for (final f in files) FileMeta(name: f.name, mimeType: f.mimeType),
        ],
      ),
      groupId: groupId,
    );
    pendingItems.insert(0, pending);
    notifyListeners();
    try {
      final blobIds = <String>[];
      for (final file in files) {
        // From disk a chunk at a time, so a large file isn't held in memory.
        final path = file.path;
        final onDisk =
            !kIsWeb &&
            path != null &&
            path.isNotEmpty &&
            await File(path).exists();
        final bytes = !onDisk || previewNeedsBytes(file.mimeType)
            ? await file.readBytes()
            : null;
        final preview = await computePreview(
          mimeType: file.mimeType,
          bytes: bytes,
          path: onDisk ? path : null,
        );
        final staged = onDisk
            ? await handle.attachmentStageFile(
                name: file.name,
                mimeType: file.mimeType,
                path: path,
                preview: preview,
              )
            : await handle.attachmentStage(
                name: file.name,
                mimeType: file.mimeType,
                plaintext: bytes!,
                preview: preview,
              );
        blobIds.add(staged.blobId);
      }
      await handle.itemAdd(
        text: text,
        attachments: blobIds,
        groupId: groupId,
        ttlMs: ttlMs,
      );
      // Rust uploads it in the background; the outcome arrives as an ItemUpsert.
      // So the real card replaces the placeholder in one frame, without waiting for the query debounce.
      await _runQuery();
    } finally {
      pendingItems.remove(pending);
      notifyListeners();
    }
  }

  /// Each file as an item of its own, all in the group [groupId], or in a new
  /// one. Text, if any, comes first, so it titles a new group.
  Future<void> addGroup({
    String text = '',
    required List<NewAttachment> files,
    String? groupId,
    Duration? ttl,
  }) async {
    groupId ??= await newGroupId();
    if (text.trim().isNotEmpty) {
      await addItem(text: text, groupId: groupId, ttl: ttl);
    }
    for (final file in files) {
      await addItem(files: [file], groupId: groupId, ttl: ttl);
    }
  }

  /// Last write wins. Attachments stay. False if the item is gone.
  Future<bool> editText(String id, String text) async {
    final view = await _session.handle.itemEdit(id: id, text: text);
    await _queryNow();
    return view != null;
  }

  /// The item's group, if it has others in it. A group id left on a lone
  /// item, as from before groups of one dissolved, counts as none.
  String? groupOf(ItemView item) {
    final groupId = item.groupId;
    if (groupId == null) return null;
    var count = 0;
    for (final other in items) {
      if (other.groupId == groupId && ++count == 2) {
        return groupId;
      }
    }
    return null;
  }

  /// Every group's items, oldest first, by group id. Newest group first.
  Map<String, List<ItemView>> get groups {
    final all = <String, List<ItemView>>{};
    for (final item in items) {
      if (item.groupId case final groupId?) (all[groupId] ??= []).add(item);
    }
    // As in [groupOf], a lone item is no group.
    all.removeWhere((_, members) => members.length < 2);
    for (final members in all.values) {
      members.sort((a, b) => a.createdAtMs.compareTo(b.createdAtMs));
    }
    final newestFirst = all.entries.toList()
      ..sort((a, b) {
        final byAge = b.value.last.createdAtMs.compareTo(
          a.value.last.createdAtMs,
        );
        return byAge != 0 ? byAge : a.key.compareTo(b.key);
      });
    return Map.fromEntries(newestFirst);
  }

  /// Last write wins, on every device. Null takes the items out of their
  /// groups. A group left with a single item dissolves. The items move at
  /// once, and back if storing that fails.
  GroupMove setItemsGroup(List<String> ids, String? groupId) =>
      _move({for (final id in ids) id: (id: groupId, name: null)});

  /// Puts [dragged] in [target]'s group, starting a new one if the target is alone.
  Future<GroupMove> groupWith(ItemView dragged, ItemView target) async {
    final existing = groupOf(target);
    return setItemsGroup(
      existing == null ? [target.id, dragged.id] : [dragged.id],
      existing ?? await createGroupId(),
    );
  }

  /// Leaves out items that have moved on since.
  GroupMove undoMove(GroupMove move) => _move(_before(move));

  Map<String, ItemGroupRef> _before(GroupMove move) => {
    for (final MapEntry(key: id, value: (:before, :after))
        in move.changes.entries)
      if (itemById(id) case final item? when item.groupId == after.id)
        id: before,
  };

  GroupMove _move(Map<String, ItemGroupRef> targets) {
    final groups = {for (final item in items) item.id: item.groupId};
    final names = {for (final item in items) item.groupId: ?item.groupName};
    final left = <String>{};
    for (final MapEntry(key: id, value: target) in targets.entries) {
      if (!groups.containsKey(id) || groups[id] == target.id) continue;
      if (groups[id] case final old?) left.add(old);
      groups[id] = target.id;
    }
    // As the Rust side does: a group left with a single item dissolves.
    for (final group in left) {
      final members = [
        for (final entry in groups.entries)
          if (entry.value == group) entry.key,
      ];
      if (members.length == 1) groups[members.single] = null;
    }
    final changes = {
      for (final item in items)
        if (groups[item.id] != item.groupId)
          item.id: (
            before: (id: item.groupId, name: item.groupName),
            after: (
              id: groups[item.id],
              name: names[groups[item.id]] ?? targets[item.id]?.name,
            ),
          ),
    };
    if (changes.isEmpty) return GroupMove(changes, Future.value());
    _showGroups({
      for (final MapEntry(:key, :value) in changes.entries) key: value.after,
    });
    return GroupMove(changes, _storeMove(targets, changes));
  }

  Future<void> _storeMove(
    Map<String, ItemGroupRef> targets,
    GroupChanges changes,
  ) async {
    final byGroup = <String?, List<String>>{};
    for (final MapEntry(key: id, value: target) in targets.entries) {
      (byGroup[target.id] ??= []).add(id);
    }
    try {
      for (final MapEntry(key: groupId, value: ids) in byGroup.entries) {
        await storeItemsGroup(ids, groupId);
      }
    } catch (_) {
      _showGroups(_before(GroupMove(changes, Future.value())));
      rethrow;
    }
  }

  void _showGroups(Map<String, ItemGroupRef> groups) {
    ItemView moved(ItemView item) => switch (groups[item.id]) {
      final group? => _inGroup(item, group),
      null => item,
    };
    items = [for (final item in items) moved(item)];
    final shownGroup = resultsQuery.groupId;
    results = [
      for (final section in results)
        if ([
              for (final item in section.items.map(moved))
                if (shownGroup == null || item.groupId == shownGroup) item,
            ]
            case final left when left.isNotEmpty)
          ItemGroup(key: section.key, label: section.label, items: left),
    ];
    _leaveDissolvedGroup();
    // A query still running has the groups from before.
    _queryGeneration++;
    _scheduleQuery();
    notifyListeners();
  }

  @protected
  Future<void> storeItemsGroup(List<String> ids, String? groupId) =>
      _session.handle.itemsSetGroup(ids: ids, groupId: groupId);

  @protected
  Future<String> createGroupId() => newGroupId();

  Future<void> removeItem(String id) => removeItems([id]);

  /// A group left with a single item dissolves.
  Future<void> removeItems(List<String> ids) async {
    await _session.handle.itemsRemove(ids: ids);
    await _queryNow();
  }

  /// So the grid shows a local change in one step, without waiting for the
  /// query debounce. The items themselves update from their events.
  Future<void> _queryNow() async {
    _queryDebounce?.cancel();
    await _runQuery();
    notifyListeners();
  }

  /// Last write wins, on every device. An empty name falls back to the first item.
  Future<void> renameGroup(String groupId, String name) async {
    await _session.handle.groupRename(groupId: groupId, name: name);
    await _queryNow();
  }

  Future<void> removeGroup(String groupId) =>
      removeItems([for (final item in itemsInGroup(groupId)) item.id]);

  Future<void> retrySyncItem(String id) async {
    await _session.handle.itemRetrySync(id: id);
  }

  // --- Attachments ---------------------------------------------------------

  Future<Uint8List?> attachmentBytes(
    String itemId,
    AttachmentView attachment,
  ) => _attachments.bytes(itemId, attachment);

  /// Where each of the item's attachments can be fetched from, by blob id.
  /// Asks the relay about those this device doesn't have.
  Future<Map<String, AttachmentLocation>> attachmentLocations(String itemId) =>
      _attachments.locations(itemId);

  /// Null if it has none or can't make one, and, without generating, if
  /// [cancelled] by its turn. A cache miss decrypts the whole attachment.
  Future<Uint8List?> thumbnail(
    String itemId,
    AttachmentView attachment, {
    bool Function()? cancelled,
  }) => _attachments.thumbnail(itemId, attachment, cancelled: cancelled);

  /// For APIs that need a file path. Plaintext on disk: callers must pass the
  /// path to [releaseAttachmentTempFile].
  Future<String?> attachmentTempFilePath(
    String itemId,
    AttachmentView attachment,
  ) => _attachments.tempFilePath(itemId, attachment);

  void releaseAttachmentTempFile(String path) =>
      _attachments.releaseTempFile(path);

  // --- Transfer progress ---------------------------------------------------

  /// Null while no transfer is running.
  ValueListenable<TransferProgressInfo?> transferProgress(String id) =>
      _progressNotifier(id);

  ValueNotifier<TransferProgressInfo?> _progressNotifier(String key) =>
      _transferProgress.putIfAbsent(key, () => ValueNotifier(null));

  void _clearProgress(String key) => _transferProgress[key]?.value = null;

  @override
  void dispose() {
    _queryDebounce?.cancel();
    _purgeTimer?.cancel();
    _attachmentSources.dispose();
    super.dispose();
  }
}

/// A group an item can be in, or none.
typedef ItemGroupRef = ({String? id, String? name});

/// By item id.
typedef GroupChanges = Map<String, ({ItemGroupRef before, ItemGroupRef after})>;

/// Items that changed groups, including the last one of a dissolved group.
class GroupMove {
  GroupMove(this.changes, this.stored);

  final GroupChanges changes;

  /// Fails if the move couldn't be stored and was taken back. Also waits for
  /// the broadcast, which can take a while.
  final Future<void> stored;
}

ItemView _inGroup(ItemView item, ItemGroupRef group) => ItemView(
  id: item.id,
  text: item.text,
  attachments: item.attachments,
  groupId: group.id,
  groupName: group.name,
  createdAtMs: item.createdAtMs,
  modifiedAtMs: item.modifiedAtMs,
  expiresAtMs: item.expiresAtMs,
  synced: item.synced,
  kind: item.kind,
);

/// A file to add. `path` is only needed for video previews.
class NewAttachment {
  NewAttachment({
    required this.name,
    required this.mimeType,
    required this.readBytes,
    this.path,
  });

  /// A file to attach. Without [mimeType], the type is guessed from [name].
  NewAttachment.fromFile({
    required this.name,
    required this.readBytes,
    this.path,
    String? mimeType,
  }) : mimeType =
           mimeType ?? lookupMimeType(name) ?? 'application/octet-stream';

  final String name;
  final String mimeType;
  final Future<Uint8List> Function() readBytes;
  final String? path;
}

/// An item with files, shown until it exists.
class PendingItem {
  PendingItem(this.label, this.kind, {this.groupId});

  final String label;
  final ItemKind kind;
  final String? groupId;
}
