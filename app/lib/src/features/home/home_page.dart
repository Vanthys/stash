import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../core/ui/actions.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/shortcuts.dart';
import '../../core/ui/snack.dart';
import '../../core/ui/status_banner.dart';
import '../../core/widgets/title_bar.dart';
import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/update_checker.dart';
import '../../core/services/tray_service.dart';
import '../compose/compose.dart';
import '../settings/settings_modal.dart';
import '../settings/settings_page.dart';
import '../settings/updates_section.dart';
import '../settings/whats_new.dart';
import 'card_cursor.dart';
import 'group_card.dart';
import 'group_title.dart';
import 'home_drop_target.dart';
import 'home_sidebar.dart';
import 'home_top_bar.dart';
import 'item_card.dart';
import 'item_drag.dart';
import 'item_grid.dart';
import 'item_opener.dart';
import 'item_search_bar.dart';
import 'opened_item_layer.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  bool _searching = false;
  final _searchFocus = FocusNode();

  /// A scope, so that leaving a text field leads back here and the shortcuts
  /// keep working.
  final _focus = FocusScopeNode(debugLabel: 'home');

  /// The cards as one stop for Tab. The arrows go on from there.
  final _cardsFocus = FocusNode(debugLabel: 'cards');
  final _cursor = CardCursor();
  final _opener = ItemOpener();

  /// Keeps the cards and their place when the layout changes.
  final _content = GlobalKey();

  /// As of the last build.
  bool _wide = false;
  StreamSubscription<TrayRequest>? _trayRequests;
  ItemsModel? _trayItems;

  @override
  void initState() {
    super.initState();
    _opener.addListener(_onOpenedItem);
    if (TrayService.platformHasTray) {
      _trayRequests = context.read<TrayService>().requests.listen(
        _onTrayRequest,
      );
      _trayItems = context.read<ItemsModel>()..addListener(_updateTrayLatest);
      _updateTrayLatest();
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final notice = context.read<StashService>().takeNotice();
      if (notice != null && mounted) {
        context.showSnack(notice);
      }
      if (mounted) unawaited(showWhatsNewIfUpdated(context));
    });
  }

  @override
  void dispose() {
    unawaited(_trayRequests?.cancel());
    _trayItems?.removeListener(_updateTrayLatest);
    _searchFocus.dispose();
    _cardsFocus.dispose();
    _focus.dispose();
    _cursor.dispose();
    _opener.dispose();
    super.dispose();
  }

  /// Previews what the tray's "Copy latest" would copy.
  void _updateTrayLatest() =>
      context.read<TrayService>().setLatest(_trayItems?.latestWithText?.text);

  Future<void> _onTrayRequest(TrayRequest request) async {
    switch (request) {
      case TrayRequest.newNote:
        await _compose();
      case TrayRequest.paste:
        await _composeFromClipboard();
      case TrayRequest.copyLatest:
        final latest = context.read<ItemsModel>().latestWithText;
        if (latest != null) {
          await Clipboard.setData(ClipboardData(text: latest.text));
        }
    }
  }

  /// Ctrl+V outside a text field, and the tray's Paste: compose, filled in
  /// with the clipboard's text.
  Future<void> _composeFromClipboard() async {
    if (_composing) return;
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    if (!mounted) return;
    await _compose(text: data?.text ?? '');
  }

  bool get _composing => composeSheetOpen || _opener.current is OpenedDraft;

  /// Where items open in wide windows, in a sheet otherwise.
  Future<void> _compose({String text = ''}) async {
    if (_composing) return;
    if (_wide) {
      await _opener.compose(context, text: text);
    } else {
      await showComposeSheet(context, text: text);
    }
  }

  /// Text fields keep Ctrl+V for themselves.
  bool get _editingText =>
      FocusManager.instance.primaryFocus?.context
          ?.findAncestorWidgetOfExactType<EditableText>() !=
      null;

  void _onOpenedItem() {
    setState(() {});
    if (_opener.currentItem case final item?) {
      _cursor.follow(item.id);
    } else if (_opener.current == null) {
      // The closed item had the focus; the shortcuts need it here.
      _focusCards();
    }
  }

  void _focusCards() {
    // Asked for focus, a scope would pass it on to what last had it.
    _focus.focusedChild?.unfocus();
    if (!_focus.hasPrimaryFocus) _focus.requestFocus();
  }

  /// The settings are in front of everything.
  bool _inSettings = false;

  late final _shortcuts = <ShortcutActivator, VoidCallback>{
    commandKey(LogicalKeyboardKey.keyF): _openSearch,
    commandKey(LogicalKeyboardKey.keyN): _compose,
    commandKey(LogicalKeyboardKey.comma): _openSettings,
  };

  late final _wideShortcuts = <ShortcutActivator, VoidCallback>{
    commandKey(LogicalKeyboardKey.keyB): () {
      if (!_covered) context.read<DesktopLayout>().toggleSidebar();
    },
    const SingleActivator(LogicalKeyboardKey.escape): _onEscape,
  };

  /// Only with the focus on the cards, so a button or a text field that has
  /// it gets these keys itself.
  late final _cardShortcuts = <ShortcutActivator, VoidCallback>{
    const SingleActivator(LogicalKeyboardKey.arrowLeft): () =>
        _cursor.moveBy(-1),
    const SingleActivator(LogicalKeyboardKey.arrowRight): () =>
        _cursor.moveBy(1),
    const SingleActivator(LogicalKeyboardKey.arrowUp): () =>
        _cursor.moveByRow(-1),
    const SingleActivator(LogicalKeyboardKey.arrowDown): () =>
        _cursor.moveByRow(1),
    for (final key in [
      LogicalKeyboardKey.enter,
      LogicalKeyboardKey.numpadEnter,
    ])
      SingleActivator(key, includeRepeats: false): _openCard,
    const SingleActivator(LogicalKeyboardKey.keyE, includeRepeats: false):
        _editCard,
    for (final key in deleteKeys)
      SingleActivator(key, includeRepeats: false): _removeCard,
    const SingleActivator(LogicalKeyboardKey.contextMenu): _showCardMenu,
    const SingleActivator(LogicalKeyboardKey.f10, shift: true): _showCardMenu,
  };

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    final onCards = _focus.hasPrimaryFocus || _cardsFocus.hasPrimaryFocus;
    return runShortcut({
      ..._shortcuts,
      if (_wide) ..._wideShortcuts,
      if (_wide && onCards) ..._cardShortcuts,
    }, event);
  }

  void _openCard() {
    final (card, context) = _cursor.current ?? (null, null);
    if (card == null || context == null) return;
    if (card.isGroup) {
      context.read<ItemsModel>().openGroup(card.items.first.groupId);
    } else {
      openItem(context, card.items.single);
    }
  }

  void _editCard() {
    final (card, context) = _cursor.current ?? (null, null);
    if (card == null || context == null) return;
    if (card.isGroup) {
      promptGroupName(context, card.items);
    } else {
      openItem(context, card.items.single, edit: true);
    }
  }

  void _removeCard() {
    final (card, context) = _cursor.current ?? (null, null);
    if (card == null || context == null) return;
    if (card.isGroup) {
      confirmRemoveGroup(context, card.items.first.groupId!);
    } else {
      confirmRemoveItem(context, card.items.single.id);
    }
  }

  void _showCardMenu() {
    final (card, context) = _cursor.current ?? (null, null);
    if (card == null || context == null) return;
    final box = context.findRenderObject()! as RenderBox;
    final center = box.localToGlobal(box.size.center(Offset.zero));
    if (card.isGroup) {
      showGroupMenu(context, card.items, center);
    } else {
      showItemMenu(context, card.items.single, center);
    }
  }

  /// One step out: of a button, the open item, the filters, then the group.
  void _onEscape() {
    final model = context.read<ItemsModel>();
    final query = model.query;
    if (!_focus.hasPrimaryFocus && !_cardsFocus.hasPrimaryFocus) {
      _focusCards();
    } else if (_opener.current != null) {
      _opener.close(context);
    } else if (query.picksItems) {
      model.setQuery(query.cleared().inGroup(query.groupId));
    } else if (query.groupId != null) {
      model.openGroup(null);
    } else {
      _cursor.hide();
    }
  }

  /// From the search to what it found.
  void _leaveSearch() {
    _focusCards();
    _cursor.toFirst();
  }

  /// Whether an open item is in front of the cards.
  bool get _covered =>
      _opener.current != null &&
      !(_wide && context.read<DesktopLayout>().itemPlace == ItemPlace.side);

  void _openSearch() {
    if (_covered) return;
    if (_wide || _searching) {
      _searchFocus.requestFocus();
    } else {
      setState(() => _searching = true);
    }
  }

  void _closeSearch() {
    final service = context.read<ItemsModel>();
    setState(() => _searching = false);
    service.setQuery(service.query.cleared());
  }

  Future<void> _openSettings({bool focusRelay = false}) async {
    if (!_wide) {
      await Navigator.of(context).push(
        MaterialPageRoute(builder: (_) => SettingsPage(focusRelay: focusRelay)),
      );
      return;
    }
    setState(() => _inSettings = true);
    await showSettingsModal(context, focusRelay: focusRelay);
    if (mounted) setState(() => _inSettings = false);
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => _build(context, constraints.maxWidth),
  );

  Widget _build(BuildContext context, double width) {
    final wide = usesDesktopLayout(width);
    _wide = wide;
    _opener.enabled = wide;
    final opened = _opener.current != null;
    final layout = context.watch<DesktopLayout>();
    final sidebarWidth = layout.sidebarCollapsed
        ? HomeSidebar.collapsedWidth
        : HomeSidebar.width;
    final sideWidth = wide ? layout.sideWidthIn(width - sidebarWidth) : 0.0;
    final items = context.watch<ItemsModel>();
    // Single values, so a sync poll doesn't rebuild the grid.
    final hasRelay = context.select<StashService, bool>((s) => s.hasRelay);
    final removed = context.select<StashService, bool>(
      (s) => s.removedFromGroup,
    );
    final syncError = context.select<SyncModel, String?>((s) => s.syncError);
    final passphraseRejected = context.select<SyncModel, bool>(
      (s) => s.relayPassphraseRejected,
    );
    final lanSyncOn = context.select<SyncModel, bool>((s) => s.lanSyncOn);
    final update = context.select<UpdateChecker, UpdateInfo?>(
      (u) => u.showBanner ? u.available : null,
    );
    final syncing = context.select<SyncModel, bool>((s) => s.syncing);
    final hasItems = items.items.isNotEmpty;
    // Filters set in the wide layout stay visible, and can be cleared, in this one.
    final searching = !wide && (_searching || items.isFiltering);
    final content = KeyedSubtree(
      key: _content,
      child: Column(
        children: [
          if (removed)
            StatusBanner(
              icon: Icons.person_off_outlined,
              text:
                  'This device was removed from the stash and no longer syncs. '
                  'Reset it to start over or join again.',
              actionLabel: 'Reset',
              isError: true,
              onAction: () => _confirmReset(context),
            )
          // Without a relay, syncing on the network is a full setup.
          else if (!hasRelay && !lanSyncOn)
            StatusBanner(
              icon: Icons.cloud_off_outlined,
              text: 'No relay and network sync is off — items stay on this device.',
              actionLabel: 'Set up relay',
              onAction: () => _openSettings(focusRelay: true),
            )
          else if (passphraseRejected)
            StatusBanner(
              icon: Icons.key_off_outlined,
              text: "The relay doesn't accept this device's passphrase, so nothing syncs through it.",
              actionLabel: 'Relay settings',
              isError: true,
              onAction: () => _openSettings(focusRelay: true),
            )
          else if (syncError != null)
            StatusBanner(
              icon: Icons.sync_problem_outlined,
              text: 'Background sync is failing: $syncError',
              actionLabel: 'Relay settings',
              isError: true,
              onAction: () => _openSettings(focusRelay: true),
            ),
          if (update != null)
            StatusBanner(
              icon: Icons.system_update_outlined,
              text: 'Stash ${update.version} is available',
              actionLabel: 'Details',
              onAction: () => showUpdateDialog(context, update),
              onClose: context.read<UpdateChecker>().dismiss,
            ),
          if (wide) const _CardsHeader(),
          Expanded(
            // So the header coming and going doesn't reset the cards.
            key: const ValueKey('cards'),
            child: RefreshIndicator(
              onRefresh: () => syncNowAndReport(context),
              child: HomeDropTarget(
                enabled: _opener.current is! OpenedDraft && !_inSettings,
                child: Focus(
                  focusNode: _cardsFocus,
                  canRequestFocus: wide,
                  descendantsAreFocusable: !wide,
                  onFocusChange: (focused) {
                    if (focused) _cursor.show();
                  },
                  child: ItemGrid(
                    groups: items.results,
                    pending: items.pendingItems,
                    query: items.query,
                    stashEmpty: !hasItems && items.pendingItems.isEmpty,
                    filtering: items.isFiltering,
                    openGroupId: items.resultsQuery.groupId,
                    // What a filter finds shouldn't hide inside a group.
                    flat: wide && items.resultsQuery.picksItems,
                    onOpenGroup: wide ? items.openGroup : null,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
    return PopScope(
      canPop: !searching && !opened,
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) return;
        if (opened) {
          _opener.close(context);
        } else {
          _closeSearch();
        }
      },
      child: Shortcuts(
        shortcuts: const {
          SingleActivator(LogicalKeyboardKey.keyV, control: true):
              _PasteIntent(),
          SingleActivator(LogicalKeyboardKey.keyV, meta: true): _PasteIntent(),
        },
        child: Actions(
          actions: {
            _PasteIntent: _PasteAction(
              isBlocked: () => _editingText || _covered,
              onPaste: _composeFromClipboard,
            ),
          },
          child: FocusScope(
            node: _focus,
            autofocus: true,
            onKeyEvent: _onKey,
            // The mouse shows for itself where it is.
            child: Listener(
              onPointerDown: (_) => _cursor.hide(),
              child: MultiProvider(
                providers: [
                  ChangeNotifierProvider.value(value: _opener),
                  ChangeNotifierProvider.value(value: _cursor),
                ],
                child: Scaffold(
                  // An item carried over from a wide window has its own.
                  appBar: wide || opened
                      ? null
                      : searching
                      ? _searchAppBar()
                      : _defaultAppBar(context, syncing, hasItems),
                  body: OpenedItemLayer(
                    wide: wide,
                    sideWidth: sideWidth,
                    child: wide
                        ? _wideBody(
                            context,
                            sidebarWidth: sidebarWidth,
                            content: Padding(
                              padding: EdgeInsets.only(
                                right:
                                    opened && layout.itemPlace == ItemPlace.side
                                    ? sideWidth
                                    : 0,
                              ),
                              child: content,
                            ),
                          )
                        : content,
                  ),
                  floatingActionButton: wide || opened
                      ? null
                      : FloatingActionButton(
                          onPressed: _compose,
                          child: const Icon(Icons.add),
                        ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _wideBody(
    BuildContext context, {
    required double sidebarWidth,
    required Widget content,
  }) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        HomeSidebar(onNew: _compose, onSettings: _openSettings),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              HomeTopBar(
                searchFocus: _searchFocus,
                onLeaveSearch: _leaveSearch,
                sidebarWidth: sidebarWidth,
              ),
              Expanded(child: content),
            ],
          ),
        ),
      ],
    );
  }

  StashAppBar _defaultAppBar(
    BuildContext context,
    bool syncing,
    bool hasItems,
  ) {
    return StashAppBar(
      title: const Text('Stash'),
      actions: [
        if (hasItems) ...[
          IconButton(
            tooltip: 'Search',
            icon: const Icon(Icons.search),
            onPressed: _openSearch,
          ),
          const ViewMenu(),
        ],
        IconButton(
          tooltip: 'Sync now',
          icon: syncing
              ? const SizedBox(
                  width: 20,
                  height: 20,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : const Icon(Icons.sync),
          onPressed: syncing ? null : () => syncNowAndReport(context),
        ),
        IconButton(
          tooltip: 'Settings',
          icon: const Icon(Icons.settings_outlined),
          onPressed: _openSettings,
        ),
      ],
    );
  }

  StashAppBar _searchAppBar() {
    final service = context.read<ItemsModel>();
    return StashAppBar(
      leading: IconButton(
        tooltip: 'Close search',
        icon: const Icon(Icons.arrow_back),
        onPressed: _closeSearch,
      ),
      title: SearchField(focusNode: _searchFocus, onClose: _closeSearch),
      dragByTitle: false,
      actions: [
        if (service.query.text.isNotEmpty)
          IconButton(
            tooltip: 'Clear search',
            icon: const Icon(Icons.close),
            onPressed: () {
              service.setQuery(service.query.copyWith(text: ''));
              _searchFocus.requestFocus();
            },
          ),
        const ViewMenu(),
      ],
      bottom: const SearchFilterChips(),
    );
  }

  Future<void> _confirmReset(BuildContext context) async {
    final stash = context.read<StashService>();
    final confirmed = await confirm(
      context,
      title: 'Reset this device?',
      content: 'Deletes all local data. Items stay on the devices still in the stash.',
      confirmLabel: 'Reset',
      destructive: true,
    );
    if (confirmed) await stash.resetLocalData();
  }
}

/// Names where the cards below are from, with their filters and how they're
/// sorted. In a group, also the way back.
class _CardsHeader extends StatefulWidget {
  const _CardsHeader();

  @override
  State<_CardsHeader> createState() => _CardsHeaderState();
}

class _CardsHeaderState extends State<_CardsHeader> {
  /// The group whose name is being edited.
  String? _renaming;

  /// Global, as the title moves when the filters get a row of their own.
  final _titleKey = GlobalKey();

  @override
  Widget build(BuildContext context) {
    final model = context.watch<ItemsModel>();
    final theme = Theme.of(context);
    final style = theme.textTheme.titleLarge;
    final muted = theme.colorScheme.onSurfaceVariant;
    final groupId = model.query.groupId;
    final members = groupId == null
        ? const <ItemView>[]
        : model.itemsInGroup(groupId);
    final back = [
      LeaveGroupTarget(
        builder: (hovering) => TextButton.icon(
          style: TextButton.styleFrom(
            foregroundColor: muted,
            textStyle: style,
            padding: const EdgeInsets.symmetric(horizontal: 8),
            side: hovering
                ? BorderSide(color: theme.colorScheme.primary, width: 2)
                : null,
          ),
          icon: const Icon(Icons.arrow_back, size: 20),
          label: const Text('All items'),
          onPressed: () => model.openGroup(null),
        ),
      ),
      Icon(Icons.chevron_right, size: 20, color: muted),
    ];
    final titleStyle = style?.copyWith(fontWeight: FontWeight.w600);
    final title = members.isEmpty
        ? Text(
            placeTitle(model),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: titleStyle,
          )
        : GroupTitle(
            key: _titleKey,
            members: members,
            style: titleStyle,
            editing: _renaming == groupId,
            onEditing: (editing) =>
                setState(() => _renaming = editing ? groupId : null),
          );
    return LayoutBuilder(
      builder: (context, box) {
        final oneRow = box.maxWidth >= _oneRowWidth;
        return Padding(
          padding: EdgeInsets.fromLTRB(groupId == null ? 16 : 8, 4, 12, 0),
          child: Column(
            children: [
              Row(
                children: [
                  if (groupId != null) ...back,
                  if (oneRow) ...[
                    ConstrainedBox(
                      constraints: BoxConstraints(maxWidth: box.maxWidth * 0.3),
                      child: title,
                    ),
                    const SizedBox(width: 20),
                    const Expanded(child: PlaceFilterChips()),
                    const SizedBox(width: 8),
                  ] else
                    Expanded(
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: title,
                      ),
                    ),
                  if (members.isNotEmpty)
                    GroupMenu(
                      members: members,
                      onRename: () => setState(() => _renaming = groupId),
                    ),
                  const ViewMenu(),
                ],
              ),
              if (!oneRow)
                Padding(
                  padding: EdgeInsets.only(left: groupId == null ? 0 : 8),
                  child: const PlaceFilterChips(),
                ),
            ],
          ),
        );
      },
    );
  }

  /// Narrower than this, next to the side pane, the filters go below.
  static const _oneRowWidth = 720.0;
}

class _PasteIntent extends Intent {
  const _PasteIntent();
}

/// Disabled while a text field has focus, so the key reaches the field, and
/// behind an open item.
class _PasteAction extends Action<_PasteIntent> {
  _PasteAction({required this.isBlocked, required this.onPaste});

  final bool Function() isBlocked;
  final Future<void> Function() onPaste;

  @override
  bool isEnabled(_PasteIntent intent) => !isBlocked();

  @override
  Object? invoke(_PasteIntent intent) => onPaste();
}
