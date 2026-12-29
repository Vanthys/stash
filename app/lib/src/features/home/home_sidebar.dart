import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/actions.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/shortcuts.dart';
import '../../core/widgets/app_logo.dart';
import '../../core/widgets/title_bar.dart';
import 'group_badge.dart';
import 'group_card.dart';
import 'item_drag.dart';

/// The place the cards are from, as a title for them.
String placeTitle(ItemsModel model) {
  final groupId = model.query.groupId;
  if (groupId == null) return 'All items';
  final members = model.itemsInGroup(groupId);
  return members.isEmpty ? 'Group' : groupTitle(members);
}

/// The desktop layout's way around: all items, the groups, syncing and settings.
class HomeSidebar extends StatelessWidget {
  final VoidCallback onNew;
  final VoidCallback onSettings;

  const HomeSidebar({super.key, required this.onNew, required this.onSettings});

  static const width = 220.0;
  static const collapsedWidth = 56.0;

  @override
  Widget build(BuildContext context) {
    final model = context.watch<ItemsModel>();
    final collapsed = context.select<DesktopLayout, bool>(
      (layout) => layout.sidebarCollapsed,
    );
    final syncing = context.select<SyncModel, bool>((s) => s.syncing);
    final theme = Theme.of(context);
    final query = model.query;

    return AnimatedContainer(
      duration: Motion.short,
      curve: Motion.curve,
      width: collapsed ? collapsedWidth : width,
      color: theme.colorScheme.surfaceContainer,
      // Laid out at its final width, so labels don't squeeze on the way.
      child: ClipRect(
        child: OverflowBox(
          alignment: Alignment.topLeft,
          minWidth: collapsed ? collapsedWidth : width,
          maxWidth: collapsed ? collapsedWidth : width,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // The window buttons get a strip of their own on this side.
              if (windowButtonInsets(context).left > 0)
                const SizedBox(height: titleBarHeight, child: WindowDragArea()),
              _Header(collapsed: collapsed),
              Padding(
                padding: const EdgeInsets.fromLTRB(8, 4, 8, 12),
                child: _NewButton(collapsed: collapsed, onPressed: onNew),
              ),
              Expanded(
                child: ListView(
                  padding: const EdgeInsets.symmetric(horizontal: 8),
                  children: [
                    LeaveGroupTarget(
                      builder: (hovering) => SidebarTile(
                        icon: Icons.layers_outlined,
                        label: 'All items',
                        count: model.items.length,
                        collapsed: collapsed,
                        selected: query.groupId == null,
                        dropping: hovering,
                        onTap: () => model.openGroup(null),
                      ),
                    ),
                    _Groups(collapsed: collapsed),
                  ],
                ),
              ),
              Padding(
                padding: const EdgeInsets.all(8),
                child: Column(
                  children: [
                    SidebarTile(
                      icon: Icons.sync,
                      label: syncing ? 'Syncing…' : 'Sync now',
                      collapsed: collapsed,
                      busy: syncing,
                      onTap: syncing ? null : () => syncNowAndReport(context),
                    ),
                    SidebarTile(
                      icon: Icons.settings_outlined,
                      label: 'Settings',
                      collapsed: collapsed,
                      onTap: onSettings,
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The groups: the pinned ones right below all items, then the named ones by
/// name, so each keeps its place, then the latest of the others.
class _Groups extends StatefulWidget {
  final bool collapsed;

  const _Groups({required this.collapsed});

  @override
  State<_Groups> createState() => _GroupsState();
}

typedef _Group = (String, List<ItemView>);

class _GroupsState extends State<_Groups> {
  static const _latest = 5;

  bool _showAll = false;

  @override
  Widget build(BuildContext context) {
    final model = context.watch<ItemsModel>();
    final groups = model.groups;
    final pinned = [
      for (final id in model.pinnedGroups)
        if (groups.remove(id) case final members?) (id, members),
    ];
    final named = <_Group>[];
    final unnamed = <_Group>[];
    for (final MapEntry(key: id, value: members) in groups.entries) {
      (members.first.groupName == null ? unnamed : named).add((id, members));
    }
    named.sort((a, b) {
      final byName = groupTitle(a.$2)
          .toLowerCase()
          .compareTo(groupTitle(b.$2).toLowerCase());
      return byName != 0 ? byName : a.$1.compareTo(b.$1);
    });
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final (id, members) in pinned)
          _tile(model, id, members, pinned: true),
        if (named.isNotEmpty)
          _section(model, SidebarSection.named, 'Groups', named),
        if (unnamed.isNotEmpty)
          _section(
            model,
            SidebarSection.unnamed,
            named.isEmpty ? 'Groups' : 'Unnamed',
            unnamed,
            limit: _latest,
          ),
      ],
    );
  }

  /// Shows [limit] of the groups until asked for more, or all without one.
  Widget _section(
    ItemsModel model,
    SidebarSection section,
    String label,
    List<_Group> groups, {
    int? limit,
  }) {
    final layout = context.watch<DesktopLayout>();
    final folded = layout.isFolded(section);
    void toggle() => layout.toggleSection(section);
    final limited = limit != null && groups.length > limit;
    final shown = [
      for (final (index, group) in groups.indexed)
        if ((!folded && (!limited || _showAll || index < limit)) ||
            // The open group always shows, so the sidebar says where you are.
            group.$1 == model.query.groupId)
          group,
    ];
    final hidden = groups.length - shown.length;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.collapsed)
          const Divider(height: 17, indent: 8, endIndent: 8)
        else
          _OpensWhileDragging(
            onOpen: folded ? toggle : null,
            child: _SectionHeading(
              label: label,
              count: groups.length,
              folded: folded,
              onToggle: toggle,
            ),
          ),
        AnimatedSize(
          duration: Motion.short,
          curve: Motion.curve,
          alignment: Alignment.topCenter,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (id, members) in shown) _tile(model, id, members),
              if (folded) ...[
                // Without a heading, the way to unfold it.
                if (widget.collapsed && hidden > 0) _more(hidden, toggle),
              ] else if (hidden > 0)
                _more(hidden, () => setState(() => _showAll = true))
              else if (limited && _showAll)
                SidebarTile(
                  icon: Icons.expand_less,
                  label: 'Show fewer',
                  collapsed: widget.collapsed,
                  onTap: () => setState(() => _showAll = false),
                ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _more(int hidden, VoidCallback onShow) => _OpensWhileDragging(
    onOpen: onShow,
    child: SidebarTile(
      icon: widget.collapsed ? null : Icons.expand_more,
      leading: widget.collapsed ? _HiddenCount(hidden) : null,
      label: 'Show $hidden more',
      collapsed: widget.collapsed,
      onTap: onShow,
    ),
  );

  Widget _tile(
    ItemsModel model,
    String id,
    List<ItemView> members, {
    bool pinned = false,
  }) => GroupPanelDropTarget(
    key: ValueKey('group:$id'),
    member: members.first,
    builder: (drop) => SidebarTile(
      leading: GroupBadge(groupId: id, members: members),
      label: groupTitle(members),
      count: members.length,
      collapsed: widget.collapsed,
      selected: model.query.groupId == id,
      dropping: drop == PanelDrop.add,
      onTap: () => model.openGroup(id),
      onMenu: (position) => showGroupMenu(context, members, position),
      onUnpin: pinned ? () => model.togglePinnedGroup(id) : null,
    ),
  );
}

/// How many groups the collapsed sidebar leaves out.
class _HiddenCount extends StatelessWidget {
  final int count;

  const _HiddenCount(this.count);

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Center(
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: Text(
          '+$count',
          style: theme.textTheme.labelMedium?.copyWith(
            color: theme.colorScheme.onSurfaceVariant,
          ),
        ),
      ),
    );
  }
}

/// Holding an item over it shows the groups it hides, to drop the item there.
class _OpensWhileDragging extends StatelessWidget {
  final VoidCallback? onOpen;
  final Widget child;

  const _OpensWhileDragging({required this.onOpen, required this.child});

  @override
  Widget build(BuildContext context) => DragTarget<ItemView>(
    onWillAcceptWithDetails: (_) {
      onOpen?.call();
      return false;
    },
    builder: (_, _, _) => child,
  );
}

/// Folds the groups under it away.
class _SectionHeading extends StatelessWidget {
  final String label;
  final int count;
  final bool folded;
  final VoidCallback onToggle;

  const _SectionHeading({
    required this.label,
    required this.count,
    required this.folded,
    required this.onToggle,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final color = theme.colorScheme.onSurfaceVariant;
    final style = theme.textTheme.labelMedium?.copyWith(color: color);
    return Padding(
      padding: const EdgeInsets.only(top: 10, bottom: 2),
      child: Semantics(
        expanded: !folded,
        child: InkWell(
          borderRadius: Corners.control,
          onTap: onToggle,
          child: SizedBox(
            height: 28,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              child: Row(
                children: [
                  Text(label, style: style),
                  const SizedBox(width: 4),
                  AnimatedRotation(
                    turns: folded ? -0.25 : 0,
                    duration: Motion.short,
                    curve: Motion.curve,
                    child: Icon(Icons.expand_more, size: 16, color: color),
                  ),
                  const Spacer(),
                  if (folded) Text('$count', style: style),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _Header extends StatelessWidget {
  final bool collapsed;

  const _Header({required this.collapsed});

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      height: titleBarHeight,
      child: Stack(
        fit: StackFit.expand,
        children: [
          const WindowDragArea(),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8),
            child: Row(
              children: [
                IconButton(
                  tooltip:
                      '${collapsed ? 'Expand' : 'Collapse'} sidebar '
                      '(${commandLabel('B')})',
                  icon: const Icon(Icons.menu),
                  onPressed: context.read<DesktopLayout>().toggleSidebar,
                ),
                if (!collapsed) ...[
                  const SizedBox(width: 6),
                  const IgnorePointer(child: AppLogo(size: 24)),
                  const SizedBox(width: 10),
                  IgnorePointer(
                    child: Text(
                      'Stash',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _NewButton extends StatelessWidget {
  final bool collapsed;
  final VoidCallback onPressed;

  const _NewButton({required this.collapsed, required this.onPressed});

  @override
  Widget build(BuildContext context) {
    final style = FilledButton.styleFrom(
      minimumSize: const Size(40, 40),
      padding: const EdgeInsets.symmetric(horizontal: 10),
      alignment: Alignment.centerLeft,
    );
    return Tooltip(
      message: 'New item (${commandLabel('N')})',
      child: FilledButton(
        style: style,
        onPressed: onPressed,
        child: Row(
          children: [
            const Icon(Icons.add, size: 20),
            if (!collapsed) ...[const SizedBox(width: 12), const Text('New')],
          ],
        ),
      ),
    );
  }
}

/// One row of the sidebar. Collapsed, only its icon, with the label on hover.
class SidebarTile extends StatelessWidget {
  final IconData? icon;

  /// Takes the place of [icon].
  final Widget? leading;
  final String label;
  final int? count;
  final bool collapsed;
  final bool selected;

  /// An item is held over it that it would take.
  final bool dropping;

  /// Shows a spinner in place of the icon.
  final bool busy;
  final VoidCallback? onTap;

  /// Right-clicked, at this position on the screen.
  final ValueChanged<Offset>? onMenu;

  /// Shows a pin that takes it off the pinned ones.
  final VoidCallback? onUnpin;

  const SidebarTile({
    super.key,
    this.icon,
    this.leading,
    required this.label,
    this.count,
    required this.collapsed,
    this.selected = false,
    this.dropping = false,
    this.busy = false,
    required this.onTap,
    this.onMenu,
    this.onUnpin,
  }) : assert((icon == null) != (leading == null));

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final color = selected
        ? scheme.onSecondaryContainer
        : scheme.onSurfaceVariant;
    final tile = Padding(
      padding: const EdgeInsets.only(bottom: 2),
      child: Material(
        color: selected ? scheme.secondaryContainer : Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: Corners.control,
          side: dropping
              ? BorderSide(color: scheme.primary, width: 2)
              : BorderSide.none,
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          onSecondaryTapUp: onMenu == null
              ? null
              : (details) => onMenu!(details.globalPosition),
          child: SizedBox(
            height: 36,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Row(
                children: [
                  SizedBox.square(
                    dimension: 24,
                    child: busy
                        ? const Padding(
                            padding: EdgeInsets.all(4),
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : leading ?? Icon(icon, size: 20, color: color),
                  ),
                  if (!collapsed) ...[
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodyMedium?.copyWith(
                          color: color,
                          fontWeight: selected ? FontWeight.w500 : null,
                        ),
                      ),
                    ),
                    if (onUnpin != null)
                      IconButton(
                        tooltip: 'Unpin group',
                        icon: const Icon(Icons.push_pin, size: 14),
                        color: color,
                        style: cardActionStyle,
                        onPressed: onUnpin,
                      ),
                    if (count != null) ...[
                      const SizedBox(width: 8),
                      Text(
                        '$count',
                        style: theme.textTheme.bodySmall?.copyWith(
                          color: color,
                        ),
                      ),
                    ],
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
    return Semantics(
      selected: selected,
      child: collapsed ? Tooltip(message: label, child: tile) : tile,
    );
  }
}
