import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/actions.dart';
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

/// The groups: the named ones by name, so each keeps its place, then the
/// latest of the others.
class _Groups extends StatefulWidget {
  final bool collapsed;

  const _Groups({required this.collapsed});

  @override
  State<_Groups> createState() => _GroupsState();
}

class _GroupsState extends State<_Groups> {
  static const _latest = 5;

  bool _showAll = false;

  @override
  Widget build(BuildContext context) {
    final model = context.watch<ItemsModel>();
    final openId = model.query.groupId;
    final named = <(String, List<ItemView>)>[];
    final unnamed = <(String, List<ItemView>)>[];
    for (final MapEntry(key: id, value: members) in model.groups.entries) {
      (members.first.groupName == null ? unnamed : named).add((id, members));
    }
    named.sort((a, b) {
      final byName = groupTitle(a.$2)
          .toLowerCase()
          .compareTo(groupTitle(b.$2).toLowerCase());
      return byName != 0 ? byName : a.$1.compareTo(b.$1);
    });
    final layout = context.watch<DesktopLayout>();
    final namedFolded = layout.isFolded(SidebarSection.named);
    final unnamedFolded = layout.isFolded(SidebarSection.unnamed);
    // The open group always shows, so the sidebar says where you are.
    final shownNamed = [
      for (final group in named)
        if (!namedFolded || group.$1 == openId) group,
    ];
    final shownUnnamed = [
      for (final (index, group) in unnamed.indexed)
        if ((!unnamedFolded && (_showAll || index < _latest)) ||
            group.$1 == openId)
          group,
    ];
    final hidden = unnamed.length - shownUnnamed.length;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (named.isNotEmpty)
          _section(SidebarSection.named, 'Groups', named.length, [
            for (final (id, members) in shownNamed) _tile(model, id, members),
          ]),
        if (unnamed.isNotEmpty)
          _section(
            SidebarSection.unnamed,
            named.isEmpty ? 'Groups' : 'Unnamed',
            unnamed.length,
            [
              for (final (id, members) in shownUnnamed)
                _tile(model, id, members),
              if (!unnamedFolded &&
                  (hidden > 0 || (_showAll && unnamed.length > _latest)))
                SidebarTile(
                  icon: _showAll ? Icons.expand_less : Icons.expand_more,
                  label: _showAll ? 'Show fewer' : 'Show $hidden more',
                  collapsed: widget.collapsed,
                  onTap: () => setState(() => _showAll = !_showAll),
                ),
            ],
          ),
      ],
    );
  }

  Widget _section(
    SidebarSection section,
    String label,
    int count,
    List<Widget> tiles,
  ) {
    final layout = context.read<DesktopLayout>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!widget.collapsed)
          _SectionHeading(
            label: label,
            count: count,
            folded: layout.isFolded(section),
            onToggle: () => layout.toggleSection(section),
          )
        else if (tiles.isNotEmpty)
          const Divider(height: 17, indent: 8, endIndent: 8),
        AnimatedSize(
          duration: Motion.short,
          curve: Motion.curve,
          alignment: Alignment.topCenter,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: tiles,
          ),
        ),
      ],
    );
  }

  Widget _tile(ItemsModel model, String id, List<ItemView> members) =>
      GroupPanelDropTarget(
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
        ),
      );
}

/// Folds the groups under it away. Holding an item over it unfolds them.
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
      child: DragTarget<ItemView>(
        onWillAcceptWithDetails: (_) {
          if (folded) onToggle();
          return false;
        },
        builder: (context, _, _) => Semantics(
          expanded: !folded,
          child: InkWell(
            borderRadius: BorderRadius.circular(10),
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
                  tooltip: collapsed ? 'Expand sidebar' : 'Collapse sidebar',
                  icon: const Icon(Icons.menu, size: 20),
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
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
    );
    return Tooltip(
      message: 'New item',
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
          borderRadius: BorderRadius.circular(10),
          side: dropping
              ? BorderSide(color: scheme.primary, width: 2)
              : BorderSide.none,
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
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
