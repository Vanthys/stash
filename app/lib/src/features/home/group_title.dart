import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';
import 'group_card.dart';

/// The open group's name. The pencil or a double-click turns it into a field in
/// the same place. Enter or a click elsewhere saves, Escape doesn't.
class GroupTitle extends StatefulWidget {
  final List<ItemView> members;
  final TextStyle? style;
  final bool editing;
  final ValueChanged<bool> onEditing;

  const GroupTitle({
    super.key,
    required this.members,
    required this.style,
    required this.editing,
    required this.onEditing,
  });

  @override
  State<GroupTitle> createState() => _GroupTitleState();
}

class _GroupTitleState extends State<GroupTitle> {
  final _controller = TextEditingController();
  late final _focus = FocusNode()..addListener(_onFocus);

  /// Until the edit is saved or dropped. Ends before [GroupTitle.editing]
  /// does, so losing the focus on the way out doesn't save again.
  bool _active = false;

  /// What the edit started from. The group shown can change before it ends.
  String? _groupId;
  String _oldName = '';

  /// The name on its way to being stored, so the old one doesn't flash up.
  String? _saving;

  static const _padding = EdgeInsets.symmetric(horizontal: 8, vertical: 2);

  @override
  void initState() {
    super.initState();
    if (widget.editing) _start();
  }

  @override
  void didUpdateWidget(GroupTitle oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.members.first.groupId != oldWidget.members.first.groupId) {
      _saving = null;
      if (_active) {
        // Tells the parent, which is building right now.
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) _finish(save: true);
        });
      }
    }
    if (widget.editing && !oldWidget.editing) _start();
  }

  @override
  void dispose() {
    _focus.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _start() {
    _active = true;
    final first = widget.members.first;
    final name = _oldName = first.groupName ?? '';
    _groupId = first.groupId;
    _controller.value = TextEditingValue(
      text: name,
      selection: TextSelection(baseOffset: 0, extentOffset: name.length),
    );
    // Not autofocus, which leaves the focus where it was after a menu.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  void _onFocus() {
    if (!_focus.hasFocus) _finish(save: true);
  }

  void _finish({required bool save}) {
    if (!_active) return;
    _active = false;
    final name = _controller.text.trim();
    if (save && name != _oldName) unawaited(_store(_groupId!, name));
    widget.onEditing(false);
    // Back to the page, for its shortcuts.
    _focus.unfocus();
  }

  Future<void> _store(String groupId, String name) async {
    if (widget.members.first.groupId == groupId) {
      setState(() => _saving = name);
    }
    await renameGroup(context, groupId, name);
    if (mounted) setState(() => _saving = null);
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final unnamed = firstItemTitle(widget.members);
    if (!widget.editing) {
      final title = switch (_saving) {
        null => groupTitle(widget.members),
        '' => unnamed,
        final name => name,
      };
      void edit() => widget.onEditing(true);
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Flexible(
            // Not on a single click: next to a way back, that would look like
            // it leads somewhere.
            child: GestureDetector(
              onDoubleTap: edit,
              child: Padding(
                padding: _padding,
                child: Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: widget.style,
                ),
              ),
            ),
          ),
          IconButton(
            tooltip: 'Rename group',
            icon: const Icon(Icons.edit_outlined, size: 16),
            color: scheme.onSurfaceVariant,
            style: IconButton.styleFrom(
              fixedSize: const Size.square(32),
              minimumSize: Size.zero,
              padding: EdgeInsets.zero,
              visualDensity: VisualDensity.standard,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            ),
            onPressed: edit,
          ),
        ],
      );
    }
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.escape): () =>
            _finish(save: false),
      },
      child: IntrinsicWidth(
        child: Container(
          constraints: const BoxConstraints(minWidth: 160),
          padding: _padding,
          decoration: BoxDecoration(
            color: scheme.surfaceContainerHighest,
            borderRadius: Corners.control,
          ),
          child: TextField(
            controller: _controller,
            focusNode: _focus,
            style: widget.style,
            decoration: InputDecoration.collapsed(
              // What it's called without a name.
              hintText: unnamed,
              hintStyle: widget.style?.copyWith(
                color: scheme.onSurfaceVariant.withValues(alpha: 0.6),
              ),
            ),
            onEditingComplete: () => _finish(save: true),
          ),
        ),
      ),
    );
  }
}
