import 'package:material_ui/material_ui.dart';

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
  child: ListTile(
    leading: Icon(icon, color: color),
    title: Text(label, style: color == null ? null : TextStyle(color: color)),
    trailing: shortcut == null ? null : Text(shortcut),
    contentPadding: EdgeInsets.zero,
  ),
);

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
