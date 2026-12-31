// Selecting and copying formulas in a note.
import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// While set, formulas copy as LaTeX instead of as written.
var _copyAsLatex = false;

/// Runs [copy], a copy action of a selection, with formulas copied as LaTeX.
void copyMathAsLatex(VoidCallback copy) {
  _copyAsLatex = true;
  try {
    copy();
  } finally {
    _copyAsLatex = false;
  }
}

/// A formula that selects as a whole and copies as its source, or as [latex]
/// under [copyMathAsLatex].
class MathSelection extends SingleChildRenderObjectWidget {
  final String source;
  final String? latex;

  MathSelection({
    super.key,
    required this.source,
    this.latex,
    required Widget child,
  }) : super(child: SelectionContainer.disabled(child: child));

  @override
  RenderMathSelection createRenderObject(BuildContext context) =>
      RenderMathSelection(
        source: source,
        latex: latex,
        registrar: SelectionContainer.maybeOf(context),
        color: _selectionColor(context),
      );

  @override
  void updateRenderObject(
    BuildContext context,
    RenderMathSelection renderObject,
  ) {
    renderObject
      ..source = source
      ..latex = latex
      ..registrar = SelectionContainer.maybeOf(context)
      ..color = _selectionColor(context);
  }

  static Color _selectionColor(BuildContext context) =>
      DefaultSelectionStyle.of(context).selectionColor ??
      Theme.of(context).colorScheme.primary.withValues(alpha: 0.4);
}

class RenderMathSelection extends RenderProxyBox
    with Selectable, SelectionRegistrant {
  RenderMathSelection({
    required this.source,
    required this.latex,
    required SelectionRegistrar? registrar,
    required this._color,
  }) {
    this.registrar = registrar;
  }

  String source;
  String? latex;

  Color _color;
  set color(Color value) {
    if (value == _color) return;
    _color = value;
    markNeedsPaint();
  }

  Offset? _start;
  Offset? _end;
  LayerLink? _startHandle;
  LayerLink? _endHandle;
  final _listeners = <VoidCallback>[];
  SelectionGeometry _geometry = const SelectionGeometry(
    status: SelectionStatus.none,
    hasContent: true,
  );

  @override
  SelectionGeometry get value => _geometry;

  @override
  void addListener(VoidCallback listener) => _listeners.add(listener);

  @override
  void removeListener(VoidCallback listener) => _listeners.remove(listener);

  @override
  int get contentLength => source.length;

  @override
  List<Rect> get boundingBoxes => [Offset.zero & size];

  @override
  SelectedContent? getSelectedContent() => _geometry.hasSelection
      ? SelectedContent(
          plainText: _copyAsLatex && latex != null ? latex! : source,
        )
      : null;

  @override
  SelectedContentRange? getSelection() => _geometry.hasSelection
      ? SelectedContentRange(startOffset: 0, endOffset: source.length)
      : null;

  @override
  void pushHandleLayers(LayerLink? startHandle, LayerLink? endHandle) {
    if (_startHandle == startHandle && _endHandle == endHandle) return;
    _startHandle = startHandle;
    _endHandle = endHandle;
    // Flutter may clear the handles of a formula that was already removed.
    if (attached) markNeedsPaint();
  }

  @override
  SelectionResult dispatchSelectionEvent(SelectionEvent event) {
    final rect = Offset.zero & size;
    var result = SelectionResult.none;
    switch (event) {
      case SelectionEdgeUpdateEvent(:final globalPosition):
        final point = globalToLocal(globalPosition);
        final adjusted = SelectionUtils.adjustDragOffset(rect, point);
        if (event.type == SelectionEventType.startEdgeUpdate) {
          _start = adjusted;
        } else {
          _end = adjusted;
        }
        result = SelectionUtils.getResultBasedOnRect(rect, point);
      case ClearSelectionEvent():
        _start = _end = null;
      case SelectAllSelectionEvent():
        _start = Offset.zero;
        _end = rect.bottomRight;
      // A paragraph selected around an inline formula takes it in whole, then
      // moves on to the text after it.
      case SelectParagraphSelectionEvent(absorb: true):
        _start = Offset.zero;
        _end = rect.bottomRight;
        result = SelectionResult.next;
      // Flutter asks a formula for the word at a tap on it or, when nothing
      // is under the tap, the nearest one, and expects a selection either way.
      case SelectWordSelectionEvent() || SelectParagraphSelectionEvent():
        _start = Offset.zero;
        _end = rect.bottomRight;
        result = SelectionResult.end;
      case GranularlyExtendSelectionEvent(:final forward, :final isEnd):
        result = _extend(forward: forward, isEnd: isEnd, rect: rect);
      case DirectionallyExtendSelectionEvent(:final direction, :final isEnd):
        final forward =
            direction == SelectionExtendDirection.forward ||
            direction == SelectionExtendDirection.nextLine;
        result = _extend(forward: forward, isEnd: isEnd, rect: rect);
      default:
        break;
    }
    _updateGeometry();
    return result;
  }

  SelectionResult _extend({
    required bool forward,
    required bool isEnd,
    required Rect rect,
  }) {
    if (_start == null || _end == null) {
      _start = _end = forward ? Offset.zero : rect.bottomRight;
    }
    final target = forward ? rect.bottomRight : Offset.zero;
    final current = isEnd ? _end : _start;
    if (isEnd) {
      _end = target;
    } else {
      _start = target;
    }
    if (current == target) {
      return forward ? SelectionResult.next : SelectionResult.previous;
    }
    return SelectionResult.end;
  }

  void _updateGeometry() {
    final rect = Offset.zero & size;
    final selected =
        _start != null &&
        _end != null &&
        !Rect.fromPoints(_start!, _end!).intersect(rect).isEmpty;
    final next = selected
        ? SelectionGeometry(
            status: SelectionStatus.uncollapsed,
            hasContent: true,
            startSelectionPoint: SelectionPoint(
              localPosition: rect.bottomLeft,
              lineHeight: size.height,
              handleType: TextSelectionHandleType.left,
            ),
            endSelectionPoint: SelectionPoint(
              localPosition: rect.bottomRight,
              lineHeight: size.height,
              handleType: TextSelectionHandleType.right,
            ),
            selectionRects: [rect],
          )
        : const SelectionGeometry(
            status: SelectionStatus.none,
            hasContent: true,
          );
    if (next == _geometry) return;
    _geometry = next;
    for (final listener in List.of(_listeners)) {
      listener();
    }
    if (attached) markNeedsPaint();
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    super.paint(context, offset);
    if (!_geometry.hasSelection) return;
    context.canvas.drawRect(offset & size, Paint()..color = _color);
    if (_startHandle case final link?) {
      context.pushLayer(
        LeaderLayer(
          link: link,
          offset: offset + _geometry.startSelectionPoint!.localPosition,
        ),
        (context, offset) {},
        Offset.zero,
      );
    }
    if (_endHandle case final link?) {
      context.pushLayer(
        LeaderLayer(
          link: link,
          offset: offset + _geometry.endSelectionPoint!.localPosition,
        ),
        (context, offset) {},
        Offset.zero,
      );
    }
  }

  @override
  void dispose() {
    _listeners.clear();
    super.dispose();
  }
}
