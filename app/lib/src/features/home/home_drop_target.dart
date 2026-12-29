import 'package:desktop_drop/desktop_drop.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/platform.dart';
import '../../core/ui/snack.dart';

/// Adds files dropped on the cards. Everything dropped at once becomes one item.
class HomeDropTarget extends StatelessWidget {
  /// Off while a new item is open, which takes the files itself.
  final bool enabled;
  final Widget child;

  const HomeDropTarget({super.key, this.enabled = true, required this.child});

  @override
  Widget build(BuildContext context) => FileDropTarget(
    label: 'Drop to add to stash',
    enabled: enabled,
    onDrop: (files) async {
      final service = context.read<ItemsModel>();
      try {
        await service.addItem(groupId: service.query.groupId, files: files);
      } catch (e) {
        if (context.mounted) {
          context.showSnack('Failed to add the dropped files: $e');
        }
      }
    },
    child: child,
  );
}

/// Takes files dragged in from other apps, and says so with [label].
class FileDropTarget extends StatefulWidget {
  final String label;
  final bool enabled;
  final ValueChanged<List<NewAttachment>> onDrop;
  final Widget child;

  const FileDropTarget({
    super.key,
    required this.label,
    this.enabled = true,
    required this.onDrop,
    required this.child,
  });

  @override
  State<FileDropTarget> createState() => _FileDropTargetState();
}

class _FileDropTargetState extends State<FileDropTarget> {
  bool _dragging = false;

  bool get _supportsDrop => hostIsDesktop;

  void _onDrop(DropDoneDetails details) {
    if (details.files.isEmpty) return;
    widget.onDrop([
      for (final file in details.files)
        NewAttachment.fromFile(
          name: file.name,
          readBytes: file.readAsBytes,
          path: file.path,
        ),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    if (!_supportsDrop) return widget.child;
    return DropTarget(
      enable: widget.enabled,
      onDragEntered: (_) => setState(() => _dragging = true),
      onDragExited: (_) => setState(() => _dragging = false),
      onDragDone: (details) {
        setState(() => _dragging = false);
        _onDrop(details);
      },
      child: Stack(
        children: [
          widget.child,
          if (_dragging && widget.enabled)
            Positioned.fill(
              child: IgnorePointer(
                child: ColoredBox(
                  color: Theme.of(context).colorScheme.primary
                      .withValues(alpha: 0.08),
                  child: Center(
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: Theme.of(context).colorScheme.surface,
                        borderRadius: Corners.surface,
                        border: Border.all(
                          color: Theme.of(context).colorScheme.primary,
                          width: 2,
                        ),
                      ),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 24,
                          vertical: 16,
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.upload_file,
                              color: Theme.of(context).colorScheme.primary,
                            ),
                            const SizedBox(width: 12),
                            Text(widget.label),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
