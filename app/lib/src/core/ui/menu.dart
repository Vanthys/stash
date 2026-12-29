import 'package:material_ui/material_ui.dart';

import 'platform.dart';

/// Rows are denser with a mouse than for a finger.
double get menuItemHeight => isDesktop ? 40 : 48;

/// One action of a menu that returns what to run. [shortcut] is the key that
/// does the same.
PopupMenuItem<VoidCallback> actionMenuItem({
  required IconData icon,
  required String label,
  required VoidCallback onSelected,
  String? shortcut,
  Color? color,
}) => PopupMenuItem(
  value: onSelected,
  height: menuItemHeight,
  child: ListTile(
    leading: Icon(icon, size: isDesktop ? 20 : null, color: color),
    title: Text(label, style: color == null ? null : TextStyle(color: color)),
    trailing: shortcut == null ? null : Text(shortcut),
    contentPadding: EdgeInsets.zero,
    minTileHeight: menuItemHeight,
    horizontalTitleGap: isDesktop ? 8 : null,
  ),
);

/// One of several values to choose from.
PopupMenuItem<T> choiceMenuItem<T>({
  required T value,
  required String label,
  required bool chosen,
}) => PopupMenuItem(
  value: value,
  height: menuItemHeight,
  child: Semantics(
    selected: chosen,
    child: Row(
      children: [
        Expanded(child: Text(label)),
        const SizedBox(width: 12),
        Icon(chosen ? Icons.check : null, size: 18),
      ],
    ),
  ),
);

/// Says what the entries under it are about.
class MenuHeading extends StatelessWidget {
  final String text;

  const MenuHeading(this.text, {super.key});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Text(
      text,
      style: theme.textTheme.labelMedium?.copyWith(
        color: theme.colorScheme.onSurfaceVariant,
      ),
    );
  }
}

/// Shows [items] at [position] on the screen, and runs the chosen action.
Future<void> showActionMenu(
  BuildContext context,
  Offset position,
  List<PopupMenuEntry<VoidCallback>> items,
) async {
  final overlay = Overlay.of(context).context.findRenderObject()! as RenderBox;
  final action = await showMenu<VoidCallback>(
    context: context,
    position: RelativeRect.fromRect(
      overlay.globalToLocal(position) & Size.zero,
      Offset.zero & overlay.size,
    ),
    items: items,
  );
  // The actions use the context the menu was opened from.
  if (context.mounted) action?.call();
}
