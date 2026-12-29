import 'dart:math';

import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';

/// A card the cursor can be on: an item, or a group of them.
class CursorCard {
  final String key;
  final int column;

  /// The item, or the group's items, oldest first.
  final List<ItemView> items;
  final bool isGroup;

  CursorCard.item(ItemView item, this.column)
    : key = itemKey(item.id),
      items = [item],
      isGroup = false;

  CursorCard.group(this.items, this.column)
    : key = groupKey(items.first.groupId!),
      isGroup = true;

  static String itemKey(String id) => 'item:$id';
  static String groupKey(String id) => 'group:$id';
}

/// Where the keyboard is among the cards. Not the focus: most cards don't
/// exist until they are scrolled to.
class CardCursor extends ChangeNotifier {
  List<List<CursorCard>> _rows = const [];
  String? _groupId;
  bool _flat = false;

  /// Kept while hidden, so the next key goes on from there.
  String? _key;
  bool _visible = false;

  /// The cards that exist, on screen or close to it.
  final Map<String, BuildContext> _cards = {};

  bool isAt(String key) => _visible && _key == key;

  /// The card a key acts on, if it's in view, and its context.
  (CursorCard, BuildContext)? get current {
    final key = _key;
    if (!_visible || key == null) return null;
    final card = _find(key);
    final context = _cards[key];
    if (card == null || context == null || !_inView(context)) return null;
    return (card, context);
  }

  /// The cards as they are now laid out. Keeps the cursor near where it was:
  /// on what takes a removed card's place, or on the group just left.
  void layOut(
    List<List<CursorCard>> rows, {
    required String? groupId,
    required bool flat,
  }) {
    final left = _groupId;
    final samePlace = groupId == left && flat == _flat;
    final index = _key == null ? -1 : _flatten(_rows).indexWhere(_isKey);
    _rows = rows;
    _groupId = groupId;
    _flat = flat;
    final cards = _flatten(rows);
    if (_key == null || (samePlace && cards.any(_isKey))) return;
    if (!_visible || cards.isEmpty) {
      _key = null;
    } else if (samePlace) {
      _key = cards[max(0, min(index, cards.length - 1))].key;
    } else {
      final group = left == null ? null : CursorCard.groupKey(left);
      _key = cards.any((card) => card.key == group) ? group : cards.first.key;
    }
    // Called while building.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (!hasListeners) return;
      notifyListeners();
      _reveal();
    });
  }

  /// Shows the cursor where it was, or on the first card in view.
  void show() {
    if (current != null) return;
    final key = _key;
    final context = key == null ? null : _cards[key];
    if (context == null || !_inView(context)) _key = _firstInView();
    _visible = _key != null;
    notifyListeners();
    _reveal();
  }

  void hide() {
    if (!_visible) return;
    _visible = false;
    notifyListeners();
  }

  /// Goes to the first card, as after a search.
  void toFirst() {
    final first = _flatten(_rows).firstOrNull;
    if (first == null) return;
    _to(first.key);
  }

  /// Goes on from an item opened some other way.
  void follow(String itemId) {
    final key = CursorCard.itemKey(itemId);
    if (key == _key || _find(key) == null) return;
    _key = key;
    notifyListeners();
    _reveal();
  }

  void moveBy(int step) {
    if (!_canMove()) return;
    final cards = _flatten(_rows);
    final index = cards.indexWhere(_isKey) + step;
    if (index >= 0 && index < cards.length) _to(cards[index].key);
  }

  void moveByRow(int step) {
    if (!_canMove()) return;
    final row = _rows.indexWhere((row) => row.any(_isKey));
    final column = _rows[row].firstWhere(_isKey).column;
    final next = row + step;
    if (next < 0 || next >= _rows.length) return;
    var closest = _rows[next].first;
    for (final card in _rows[next]) {
      if ((card.column - column).abs() < (closest.column - column).abs()) {
        closest = card;
      }
    }
    _to(closest.key);
  }

  /// The item [step] items after this one, passing over groups.
  ItemView? itemFrom(String itemId, int step) {
    final items = [
      for (final card in _flatten(_rows))
        if (!card.isGroup) card.items.single,
    ];
    final index = items.indexWhere((item) => item.id == itemId);
    final next = index + step;
    return index < 0 || next < 0 ? null : items.elementAtOrNull(next);
  }

  /// False if the cursor was out of sight: the key only brings it back.
  bool _canMove() {
    final key = _key;
    final context = key == null ? null : _cards[key];
    if (context != null && _inView(context)) return true;
    _visible = false;
    show();
    return false;
  }

  void _to(String key) {
    _key = key;
    _visible = true;
    notifyListeners();
    _reveal();
  }

  bool _isKey(CursorCard card) => card.key == _key;

  CursorCard? _find(String key) {
    for (final row in _rows) {
      for (final card in row) {
        if (card.key == key) return card;
      }
    }
    return null;
  }

  static List<CursorCard> _flatten(List<List<CursorCard>> rows) => [
    for (final row in rows) ...row,
  ];

  String? _firstInView() {
    String? partly;
    for (final card in _flatten(_rows)) {
      final context = _cards[card.key];
      if (context == null) continue;
      if (_inView(context, wholly: true)) return card.key;
      if (partly == null && _inView(context)) partly = card.key;
    }
    return partly;
  }

  /// The scroll offsets between which [context]'s card is wholly in view.
  static (double, double, ScrollPosition)? _range(BuildContext context) {
    final box = context.findRenderObject();
    final position = Scrollable.maybeOf(context)?.position;
    if (box == null || !box.attached || position == null) return null;
    final viewport = RenderAbstractViewport.of(box);
    return (
      viewport.getOffsetToReveal(box, 1).offset,
      viewport.getOffsetToReveal(box, 0).offset,
      position,
    );
  }

  static bool _inView(BuildContext context, {bool wholly = false}) {
    final range = _range(context);
    if (range == null) return false;
    final (first, last, position) = range;
    final height = wholly ? 0 : context.size!.height;
    return position.pixels > first - height - 1 &&
        position.pixels < last + height + 1;
  }

  /// Scrolls as little as needed to have the card wholly in view.
  void _reveal() {
    final context = _cards[_key];
    final range = context == null ? null : _range(context);
    if (range == null) return;
    final (first, last, position) = range;
    const margin = 12.0;
    final double target;
    if (position.pixels < first + margin) {
      target = first + margin;
    } else if (position.pixels > last - margin) {
      target = last - margin;
    } else {
      return;
    }
    position.animateTo(
      target.clamp(position.minScrollExtent, position.maxScrollExtent),
      duration: Motion.short,
      curve: Motion.curve,
    );
  }
}

/// A card the cursor can be on, outlined while it is.
class CursorTarget extends StatefulWidget {
  final String cursorKey;

  /// Around the card itself, as a group's is on top of a stack.
  final EdgeInsets inset;
  final Widget child;

  const CursorTarget({
    super.key,
    required this.cursorKey,
    this.inset = EdgeInsets.zero,
    required this.child,
  });

  @override
  State<CursorTarget> createState() => _CursorTargetState();
}

class _CursorTargetState extends State<CursorTarget> {
  late final CardCursor? _cursor = context.read<CardCursor?>();

  @override
  void initState() {
    super.initState();
    _cursor?._cards[widget.cursorKey] = context;
  }

  @override
  void didUpdateWidget(CursorTarget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.cursorKey == oldWidget.cursorKey) return;
    _forget(oldWidget.cursorKey);
    _cursor?._cards[widget.cursorKey] = context;
  }

  @override
  void dispose() {
    _forget(widget.cursorKey);
    super.dispose();
  }

  /// Unless a newer card has the key by now.
  void _forget(String key) {
    if (_cursor?._cards[key] == context) _cursor?._cards.remove(key);
  }

  @override
  Widget build(BuildContext context) {
    final cursor = _cursor;
    if (cursor == null) return widget.child;
    final color = Theme.of(context).colorScheme.primary;
    return Stack(
      fit: StackFit.passthrough,
      children: [
        widget.child,
        Positioned.fill(
          child: IgnorePointer(
            child: Padding(
              padding: widget.inset,
              child: ListenableBuilder(
                listenable: cursor,
                builder: (context, _) => cursor.isAt(widget.cursorKey)
                    ? DecoratedBox(
                        key: const ValueKey('cursor'),
                        decoration: BoxDecoration(
                          border: Border.all(color: color, width: 2),
                          borderRadius: Corners.aroundCard,
                        ),
                      )
                    : const SizedBox.shrink(),
              ),
            ),
          ),
        ),
      ],
    );
  }
}
