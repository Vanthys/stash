import 'dart:math';

import 'package:flutter/widgets.dart';

/// One entry of a grid row, spanning [span] columns.
class GridCell<T> {
  const GridCell(this.entry, this.span);

  final T entry;
  final int span;
}

/// Packs [entries] into rows of [columns], in order. An entry wider than the
/// row is clamped to it. One that doesn't fit what is left of a row starts the
/// next, leaving the rest of that row empty.
List<List<GridCell<T>>> packRows<T>(
  List<T> entries,
  int columns,
  int Function(T entry) spanOf,
) {
  final rows = <List<GridCell<T>>>[];
  var row = <GridCell<T>>[];
  var used = 0;
  for (final entry in entries) {
    final span = spanOf(entry).clamp(1, columns);
    if (used + span > columns) {
      rows.add(row);
      row = [];
      used = 0;
    }
    row.add(GridCell(entry, span));
    used += span;
  }
  if (row.isNotEmpty) rows.add(row);
  return rows;
}

/// Column count and cell size for a width, by the same rule as
/// [SliverGridDelegateWithMaxCrossAxisExtent], so cards keep their size.
class GridMetrics {
  static const maxCellWidth = 220.0;
  static const gap = 12.0;
  static const aspectRatio = 0.85;

  final int columns;
  final double cellWidth;
  final double cellHeight;

  const GridMetrics._(this.columns, this.cellWidth, this.cellHeight);

  factory GridMetrics(double width) {
    final columns = max(1, (width / (maxCellWidth + gap)).ceil());
    final cellWidth = (width - gap * (columns - 1)) / columns;
    return GridMetrics._(columns, cellWidth, cellWidth / aspectRatio);
  }

  /// The same columns with shorter or taller cells.
  GridMetrics withCellHeight(double cellHeight) =>
      GridMetrics._(columns, cellWidth, cellHeight);

  /// Height of [rows] rows, gaps between them included.
  double rowsHeight(int rows) => rows * cellHeight + (rows - 1) * gap;

  /// Width of a cell spanning [span] columns, gaps between them included.
  double spanWidth(int span) => span * cellWidth + (span - 1) * gap;
}

/// One packed row. Cells get the cell size, except those [sizesItself]
/// accepts, which pick their own size. Cells align at the bottom, so a
/// panel shrinking back into a card ends level with its neighbours.
class GridRowView<T> extends StatelessWidget {
  const GridRowView({
    super.key,
    required this.cells,
    required this.metrics,
    required this.cellBuilder,
    this.sizesItself = _never,
  });

  final List<GridCell<T>> cells;
  final GridMetrics metrics;
  final Widget Function(T entry, int span) cellBuilder;
  final bool Function(T entry) sizesItself;

  static bool _never(Object? _) => false;

  // Takes the child's key, so a cell keeps its state when the cells before it change.
  Widget _sized(GridCell<T> cell, Widget child) => SizedBox(
    key: child.key,
    width: sizesItself(cell.entry) ? null : metrics.spanWidth(cell.span),
    height: sizesItself(cell.entry) ? null : metrics.cellHeight,
    child: child,
  );

  @override
  Widget build(BuildContext context) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        for (final (index, cell) in cells.indexed) ...[
          if (index > 0) const SizedBox(width: GridMetrics.gap),
          _sized(cell, cellBuilder(cell.entry, cell.span)),
        ],
      ],
    );
  }
}
