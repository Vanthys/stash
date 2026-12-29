import 'dart:math';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/update_checker.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/leave_guard.dart';
import '../../core/widgets/sidebar_tile.dart';
import '../../core/widgets/title_bar.dart';
import 'settings_group.dart';

/// Shows the settings over the page, until they're closed.
Future<void> showSettingsModal(
  BuildContext context, {
  bool focusRelay = false,
}) => Navigator.of(context).push(
  PageRouteBuilder<void>(
    opaque: false,
    transitionDuration: Motion.short,
    reverseTransitionDuration: Motion.short,
    pageBuilder: (_, _, _) => SettingsModal(focusRelay: focusRelay),
    transitionsBuilder: (_, animation, _, child) => FadeTransition(
      opacity: animation.drive(CurveTween(curve: Motion.curve)),
      child: child,
    ),
  ),
);

/// The settings of the desktop layout: the groups on the left, the chosen one
/// on the right. What a group opens stays in there, with a way back.
class SettingsModal extends StatefulWidget {
  final bool focusRelay;

  const SettingsModal({super.key, this.focusRelay = false});

  @override
  State<SettingsModal> createState() => _SettingsModalState();
}

class _SettingsModalState extends State<SettingsModal> {
  // As large as an open item.
  static const _size = Size(860, 660);

  late SettingsGroup _group = widget.focusRelay
      ? SettingsGroup.sync
      : SettingsGroup.appearance;

  /// The pages of the chosen group. A new one for each group.
  var _pages = GlobalKey<NavigatorState>();

  final _leaving = LeaveGuard();
  final _focus = FocusScopeNode(debugLabel: 'settings');

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  Future<void> _close() async {
    if (!await _leaving.mayLeave() || !mounted) return;
    // Not again while it's on its way out.
    if (ModalRoute.of(context)?.isCurrent ?? false) Navigator.pop(context);
  }

  /// One step out: of the page a group opened, then of the settings.
  Future<void> _back() async {
    if (await _pages.currentState?.maybePop() ?? false) return;
    await _close();
  }

  Future<void> _select(SettingsGroup group) async {
    if (!await _leaving.mayLeave() || !mounted) return;
    setState(() {
      _group = group;
      _pages = GlobalKey();
    });
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event.logicalKey != LogicalKeyboardKey.escape) {
      return KeyEventResult.ignored;
    }
    if (event is KeyDownEvent) _back();
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    // Covers the page's own scaffold, so messages show above the settings.
    return Scaffold(
      backgroundColor: Colors.transparent,
      body: LayoutBuilder(
        builder: (context, box) {
          final width = min(_size.width, box.maxWidth - 32);
          return Stack(
            children: [
              Positioned.fill(
                child: ModalBarrier(color: Colors.black54, onDismiss: _close),
              ),
              const Positioned(
                top: 0,
                left: 0,
                right: 0,
                height: titleBarHeight,
                child: WindowDragArea(),
              ),
              Center(
                child: SizedBox(
                  width: width,
                  // Stays clear of the window buttons.
                  height: min(_size.height, box.maxHeight - 2 * titleBarHeight),
                  child: Focus(
                    canRequestFocus: false,
                    skipTraversal: true,
                    onKeyEvent: _onKey,
                    child: FocusScope(
                      node: _focus,
                      autofocus: true,
                      child: _content(context, collapsed: width < 700),
                    ),
                  ),
                ),
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _content(BuildContext context, {required bool collapsed}) {
    final scheme = Theme.of(context).colorScheme;
    return Material(
      color: scheme.surfaceContainerLow,
      elevation: 6,
      borderRadius: Corners.window,
      clipBehavior: Clip.antiAlias,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            width: collapsed ? 56 : 200,
            child: ColoredBox(
              color: scheme.surfaceContainer,
              child: _groups(context, collapsed: collapsed),
            ),
          ),
          Expanded(
            child: Stack(
              children: [
                Positioned.fill(child: _pane(context)),
                Positioned(
                  top: (titleBarHeight - _closeSize) / 2,
                  right: 4,
                  child: IconButton(
                    tooltip: 'Close',
                    icon: const Icon(Icons.close),
                    color: scheme.onSurfaceVariant,
                    onPressed: _close,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  static const _closeSize = 40.0;

  Widget _groups(BuildContext context, {required bool collapsed}) {
    final scheme = Theme.of(context).colorScheme;
    final service = context.watch<StashService>();
    context.watch<SyncModel>();
    final update = context.watch<UpdateChecker>().available;
    final relayProblem = service.hasRelay && service.sync.syncError != null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SizedBox(
          height: titleBarHeight,
          child: collapsed
              ? null
              : Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 16),
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: Text(
                      'Settings',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                  ),
                ),
        ),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.fromLTRB(8, 4, 8, 8),
            children: [
              for (final group in SettingsGroup.shown) ...[
                if (group.startsSection)
                  const Divider(height: 17, indent: 8, endIndent: 8),
                SidebarTile(
                  icon: group.icon,
                  label: group.title,
                  collapsed: collapsed,
                  selected: group == _group,
                  color: group == SettingsGroup.sync && relayProblem
                      ? scheme.error
                      : null,
                  trailing: group == SettingsGroup.about && update != null
                      ? Tooltip(
                          message: '${update.version} available',
                          child: Icon(
                            Icons.system_update_outlined,
                            size: 16,
                            color: scheme.primary,
                          ),
                        )
                      : null,
                  onTap: () => _select(group),
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }

  Widget _pane(BuildContext context) {
    final theme = Theme.of(context);
    final color = theme.colorScheme.surfaceContainerLow;
    final group = _group;
    return Provider.value(
      value: _leaving,
      child: InsetPages(
        trailing: _closeSize,
        child: Theme(
          data: theme.copyWith(
            scaffoldBackgroundColor: color,
            appBarTheme: theme.appBarTheme.copyWith(backgroundColor: color),
          ),
          child: Navigator(
            key: _pages,
            onGenerateRoute: (settings) => MaterialPageRoute<void>(
              settings: settings,
              builder: (_) => group.page,
            ),
          ),
        ),
      ),
    );
  }
}
