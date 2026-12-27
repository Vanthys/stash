import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/actions.dart';
import '../../core/widgets/app_logo.dart';
import '../../core/widgets/title_bar.dart';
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
                    if (model.groups case final groups
                        when groups.isNotEmpty) ...[
                      if (collapsed)
                        const Divider(height: 17, indent: 8, endIndent: 8)
                      else
                        Padding(
                          padding: const EdgeInsets.fromLTRB(12, 16, 12, 6),
                          child: Text(
                            'Groups',
                            style: theme.textTheme.labelMedium?.copyWith(
                              color: theme.colorScheme.onSurfaceVariant,
                            ),
                          ),
                        ),
                      for (final MapEntry(key: id, value: members)
                          in groups.entries)
                        GroupPanelDropTarget(
                          key: ValueKey('group:$id'),
                          member: members.first,
                          builder: (drop) => SidebarTile(
                            icon: Icons.folder_outlined,
                            label: groupTitle(members),
                            count: members.length,
                            collapsed: collapsed,
                            selected: query.groupId == id,
                            dropping: drop == PanelDrop.add,
                            onTap: () => model.openGroup(id),
                          ),
                        ),
                    ],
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
  final IconData icon;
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
    required this.icon,
    required this.label,
    this.count,
    required this.collapsed,
    this.selected = false,
    this.dropping = false,
    this.busy = false,
    required this.onTap,
  });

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
              padding: const EdgeInsets.symmetric(horizontal: 10),
              child: Row(
                children: [
                  SizedBox.square(
                    dimension: 20,
                    child: busy
                        ? const Padding(
                            padding: EdgeInsets.all(2),
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : Icon(icon, size: 20, color: color),
                  ),
                  if (!collapsed) ...[
                    const SizedBox(width: 12),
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
