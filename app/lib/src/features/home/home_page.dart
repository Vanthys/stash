import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../core/ui/actions.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/snack.dart';
import '../../core/ui/status_banner.dart';
import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/update_checker.dart';
import '../../core/services/tray_service.dart';
import '../compose/compose.dart';
import '../settings/settings_page.dart';
import '../settings/updates_section.dart';
import '../settings/whats_new.dart';
import 'home_drop_target.dart';
import 'item_grid.dart';
import 'item_search_bar.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  bool _searching = false;
  final _searchFocus = FocusNode();
  StreamSubscription<TrayRequest>? _trayRequests;
  ItemsModel? _trayItems;

  @override
  void initState() {
    super.initState();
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
    super.dispose();
  }

  /// Previews what the tray's "Copy latest" would copy.
  void _updateTrayLatest() =>
      context.read<TrayService>().setLatest(_trayItems?.latestWithText?.text);

  Future<void> _onTrayRequest(TrayRequest request) async {
    switch (request) {
      case TrayRequest.newNote:
        if (!composeSheetOpen) await showComposeSheet(context);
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
    if (composeSheetOpen) return;
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    if (!mounted) return;
    await showComposeSheet(context, text: data?.text ?? '');
  }

  /// Text fields keep Ctrl+V for themselves.
  bool get _editingText =>
      FocusManager.instance.primaryFocus?.context
          ?.findAncestorWidgetOfExactType<EditableText>() !=
      null;

  void _openSearch() {
    if (_searching) {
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

  @override
  Widget build(BuildContext context) {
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
    return PopScope(
      canPop: !_searching,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _closeSearch();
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
              isEditingText: () => _editingText,
              onPaste: _composeFromClipboard,
            ),
          },
          child: CallbackShortcuts(
            bindings: {
              const SingleActivator(LogicalKeyboardKey.keyF, control: true):
                  _openSearch,
              const SingleActivator(LogicalKeyboardKey.keyF, meta: true):
                  _openSearch,
            },
            child: Focus(
              autofocus: true,
              child: Scaffold(
                appBar: _searching
                    ? _searchAppBar()
                    : _defaultAppBar(context, syncing, hasItems),
                body: Column(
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
                        onAction: () => Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) =>
                                const SettingsPage(focusRelay: true),
                          ),
                        ),
                      )
                    else if (passphraseRejected)
                      StatusBanner(
                        icon: Icons.key_off_outlined,
                        text: "The relay doesn't accept this device's passphrase, so nothing syncs through it.",
                        actionLabel: 'Relay settings',
                        isError: true,
                        onAction: () => Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) =>
                                const SettingsPage(focusRelay: true),
                          ),
                        ),
                      )
                    else if (syncError != null)
                      StatusBanner(
                        icon: Icons.sync_problem_outlined,
                        text: 'Background sync is failing: $syncError',
                        actionLabel: 'Relay settings',
                        isError: true,
                        onAction: () => Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) =>
                                const SettingsPage(focusRelay: true),
                          ),
                        ),
                      ),
                    if (update != null)
                      StatusBanner(
                        icon: Icons.system_update_outlined,
                        text: 'Stash ${update.version} is available',
                        actionLabel: 'Details',
                        onAction: () => showUpdateDialog(context, update),
                        onClose: context.read<UpdateChecker>().dismiss,
                      ),
                    Expanded(
                      child: RefreshIndicator(
                        onRefresh: () => syncNowAndReport(context),
                        child: HomeDropTarget(
                          child: ItemGrid(
                            groups: items.results,
                            pending: items.pendingItems,
                            query: items.query,
                            stashEmpty: !hasItems && items.pendingItems.isEmpty,
                            filtering: items.isFiltering,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                floatingActionButton: FloatingActionButton(
                  onPressed: () => showComposeSheet(context),
                  child: const Icon(Icons.add),
                ),
              ),
            ),
          ),
        ),
      ),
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
          onPressed: () => Navigator.of(context)
              .push(MaterialPageRoute(builder: (_) => const SettingsPage())),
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
    );
    if (confirmed) await stash.resetLocalData();
  }
}

class _PasteIntent extends Intent {
  const _PasteIntent();
}

/// Disabled while a text field has focus, so the key reaches the field.
class _PasteAction extends Action<_PasteIntent> {
  _PasteAction({required this.isEditingText, required this.onPaste});

  final bool Function() isEditingText;
  final Future<void> Function() onPaste;

  @override
  bool isEnabled(_PasteIntent intent) => !isEditingText();

  @override
  Object? invoke(_PasteIntent intent) => onPaste();
}
