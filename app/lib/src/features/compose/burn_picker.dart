import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/utils/relative_time.dart';
import 'compose_draft.dart';

enum _Unit {
  minutes(Duration(minutes: 1)),
  hours(Duration(hours: 1)),
  days(Duration(days: 1)),
  weeks(Duration(days: 7));

  const _Unit(this.length);

  final Duration length;

  /// The largest unit [ttl] is a whole number of.
  static _Unit of(Duration ttl) => values.lastWhere(
    (unit) => ttl.inMinutes % unit.length.inMinutes == 0,
    orElse: () => minutes,
  );
}

/// As "1 day" or "90 minutes".
String formatTtl(Duration ttl) {
  final unit = _Unit.of(ttl);
  final count = ttl.inMinutes ~/ unit.length.inMinutes;
  final name = unit.name;
  return '$count ${count == 1 ? name.substring(0, name.length - 1) : name}';
}

/// Asks for any other time than the presets. Null if cancelled.
Future<Duration?> askTtl(BuildContext context, {Duration? initial}) =>
    showDialog<Duration>(
      context: context,
      builder: (_) => _TtlDialog(initial: initial ?? const Duration(days: 3)),
    );

class _TtlDialog extends StatefulWidget {
  final Duration initial;

  const _TtlDialog({required this.initial});

  @override
  State<_TtlDialog> createState() => _TtlDialogState();
}

class _TtlDialogState extends State<_TtlDialog> {
  late _Unit _unit = _Unit.of(widget.initial);
  late final _count = TextEditingController(
    text: '${widget.initial.inMinutes ~/ _unit.length.inMinutes}',
  );

  @override
  void initState() {
    super.initState();
    _count.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _count.text.length,
    );
  }

  @override
  void dispose() {
    _count.dispose();
    super.dispose();
  }

  /// Null while there is no usable number.
  Duration? get _ttl {
    final count = int.tryParse(_count.text) ?? 0;
    return count == 0 ? null : _unit.length * count;
  }

  void _submit() {
    if (_ttl case final ttl?) Navigator.pop(context, ttl);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final ttl = _ttl;
    return AlertDialog(
      title: const Text('Burn after'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              SizedBox(
                width: 88,
                child: TextField(
                  controller: _count,
                  autofocus: true,
                  keyboardType: TextInputType.number,
                  inputFormatters: [
                    FilteringTextInputFormatter.digitsOnly,
                    LengthLimitingTextInputFormatter(3),
                  ],
                  onChanged: (_) => setState(() {}),
                  // Keeps the focus when there is nothing to set yet.
                  onEditingComplete: _submit,
                ),
              ),
              const SizedBox(width: 16),
              DropdownButton<_Unit>(
                value: _unit,
                onChanged: (unit) => setState(() => _unit = unit!),
                items: [
                  for (final unit in _Unit.values)
                    DropdownMenuItem(value: unit, child: Text(unit.name)),
                ],
              ),
            ],
          ),
          const SizedBox(height: 16),
          Text(
            ttl == null
                ? 'Enter a number'
                : 'Added now, it disappears from every device on '
                      '${formatAbsolute(DateTime.now().add(ttl))}.',
            style: theme.textTheme.bodySmall?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        TextButton(
          onPressed: ttl == null ? null : _submit,
          child: const Text('Set'),
        ),
      ],
    );
  }
}

/// Whether the item disappears again, and when. Stands out once it does.
class BurnChip extends StatelessWidget {
  final ComposeDraft draft;

  const BurnChip({super.key, required this.draft});

  Future<void> _custom(BuildContext context) async {
    final ttl = await askTtl(context, initial: draft.ttl);
    if (ttl != null && context.mounted) draft.ttl = ttl;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final ttl = draft.ttl;
    final color = ttl == null ? scheme.onSurface : scheme.onTertiaryContainer;
    final custom = ttl != null && !ttlPresets.contains(ttl);
    Widget choice(String label, bool chosen, VoidCallback onPressed) =>
        MenuItemButton(
          trailingIcon: Icon(chosen ? Icons.check : null, size: 18),
          onPressed: onPressed,
          child: Text(label),
        );
    return MenuAnchor(
      style: MenuStyle(
        shape: WidgetStatePropertyAll(
          RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
        ),
      ),
      alignmentOffset: const Offset(0, 4),
      menuChildren: [
        Padding(
          padding: const EdgeInsets.fromLTRB(8, 4, 8, 8),
          child: Text(
            'Disappears from every device after',
            style: theme.textTheme.bodySmall?.copyWith(
              color: scheme.onSurfaceVariant,
            ),
          ),
        ),
        for (final preset in ttlPresets)
          choice(formatTtl(preset), preset == ttl, () => draft.ttl = preset),
        choice(
          custom ? '${formatTtl(ttl)}…' : 'Custom…',
          custom,
          () => _custom(context),
        ),
      ],
      builder: (context, menu, _) => InputChip(
        avatar: Icon(
          Icons.local_fire_department_outlined,
          size: 18,
          color: color,
        ),
        label: Text(
          ttl == null ? 'Burn after a while' : 'Burns after ${formatTtl(ttl)}',
          style: TextStyle(color: color),
        ),
        backgroundColor: ttl == null
            ? scheme.surfaceContainerHigh
            : scheme.tertiaryContainer,
        deleteIconColor: color,
        deleteButtonTooltipMessage: 'Keep it',
        onDeleted: ttl == null || draft.busy ? null : () => draft.ttl = null,
        onPressed: draft.busy
            ? null
            : () => menu.isOpen ? menu.close() : menu.open(),
      ),
    );
  }
}
