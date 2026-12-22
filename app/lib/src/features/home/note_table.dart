// The table of a markdown note.
import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// A table whose columns are as wide as their widest cell, its [children] in
/// rows of [columns]. Each cell is laid out at its natural width, rather
/// than asked for intrinsic widths as [IntrinsicColumnWidth] does.
class NaturalTable extends MultiChildRenderObjectWidget {
  final int columns;

  /// Leading rows drawn on [headerColor].
  final int headerRows;
  final Color border;
  final Color headerColor;

  const NaturalTable({
    super.key,
    required this.columns,
    required this.headerRows,
    required this.border,
    required this.headerColor,
    required super.children,
  });

  @override
  RenderNaturalTable createRenderObject(BuildContext context) =>
      RenderNaturalTable(
        columns: columns,
        headerRows: headerRows,
        border: border,
        headerColor: headerColor,
      );

  @override
  void updateRenderObject(
    BuildContext context,
    RenderNaturalTable renderObject,
  ) {
    renderObject
      ..columns = columns
      ..headerRows = headerRows
      ..border = border
      ..headerColor = headerColor;
  }
}

class _NaturalTableParentData extends ContainerBoxParentData<RenderBox> {}

class RenderNaturalTable extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _NaturalTableParentData>,
        RenderBoxContainerDefaultsMixin<RenderBox, _NaturalTableParentData> {
  RenderNaturalTable({
    required this._columns,
    required this._headerRows,
    required this._border,
    required this._headerColor,
  });

  static const _line = 1.0;

  int _columns;
  set columns(int value) {
    if (value == _columns) return;
    _columns = value;
    markNeedsLayout();
  }

  int _headerRows;
  set headerRows(int value) {
    if (value == _headerRows) return;
    _headerRows = value;
    markNeedsPaint();
  }

  Color _border;
  set border(Color value) {
    if (value == _border) return;
    _border = value;
    markNeedsPaint();
  }

  Color _headerColor;
  set headerColor(Color value) {
    if (value == _headerColor) return;
    _headerColor = value;
    markNeedsPaint();
  }

  /// Where each column and row starts, after the line before it, then where
  /// the table ends.
  var _xs = <double>[];
  var _ys = <double>[];

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _NaturalTableParentData) {
      child.parentData = _NaturalTableParentData();
    }
  }

  @override
  void performLayout() {
    final cells = getChildrenAsList();
    final rows = (cells.length / _columns).ceil();
    final widths = List.filled(_columns, 0.0);
    for (final (i, cell) in cells.indexed) {
      cell.layout(const BoxConstraints(), parentUsesSize: true);
      final c = i % _columns;
      widths[c] = math.max(widths[c], cell.size.width);
    }
    final heights = List.filled(rows, 0.0);
    for (final (i, cell) in cells.indexed) {
      cell.layout(
        BoxConstraints.tightFor(width: widths[i % _columns]),
        parentUsesSize: true,
      );
      final r = i ~/ _columns;
      heights[r] = math.max(heights[r], cell.size.height);
    }
    List<double> starts(List<double> lengths) {
      final result = [_line];
      for (final length in lengths) {
        result.add(result.last + length + _line);
      }
      return result;
    }

    _xs = starts(widths);
    _ys = starts(heights);
    for (final (i, cell) in cells.indexed) {
      (cell.parentData! as _NaturalTableParentData).offset = Offset(
        _xs[i % _columns],
        _ys[i ~/ _columns],
      );
    }
    size = constraints.constrain(Size(_xs.last, _ys.last));
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    final canvas = context.canvas;
    final rows = _ys.length - 1;
    final headerRows = math.min(_headerRows, rows);
    if (headerRows > 0) {
      canvas.drawRect(
        Rect.fromLTRB(0, 0, _xs.last, _ys[headerRows]).shift(offset),
        Paint()..color = _headerColor,
      );
    }
    defaultPaint(context, offset);
    // A line runs just before each column and row, and before the end.
    final line = Paint()..color = _border;
    for (final x in _xs) {
      canvas.drawRect(
        Rect.fromLTWH(offset.dx + x - _line, offset.dy, _line, _ys.last),
        line,
      );
    }
    for (final y in _ys) {
      canvas.drawRect(
        Rect.fromLTWH(offset.dx, offset.dy + y - _line, _xs.last, _line),
        line,
      );
    }
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) =>
      defaultHitTestChildren(result, position: position);
}
