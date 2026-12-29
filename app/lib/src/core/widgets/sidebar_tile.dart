import 'package:material_ui/material_ui.dart';

import '../ui/corners.dart';

/// One row of a sidebar. Collapsed, only its icon, with the label on hover.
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

  /// Before the count.
  final Widget? trailing;

  /// In place of the usual one, unless it's selected.
  final Color? color;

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
    this.trailing,
    this.color,
  }) : assert((icon == null) != (leading == null));

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final color = selected
        ? scheme.onSecondaryContainer
        : this.color ?? scheme.onSurfaceVariant;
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
                    ?trailing,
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
