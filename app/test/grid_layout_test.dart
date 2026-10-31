import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/grid_layout.dart';

/// Entries are their own span.
List<List<int>> spans(List<int> entries, int columns) => [
  for (final row in packRows(entries, columns, (span) => span))
    row.map((cell) => cell.span).toList(),
];

void main() {
  test('single cells fill rows in order', () {
    expect(spans([1, 1, 1, 1, 1], 2), [
      [1, 1],
      [1, 1],
      [1],
    ]);
  });

  test('a wide entry shares its row with what follows', () {
    expect(spans([2, 1, 1, 1], 3), [
      [2, 1],
      [1, 1],
    ]);
  });

  test('a wide entry that does not fit starts the next row', () {
    expect(spans([1, 1, 2, 1], 3), [
      [1, 1],
      [2, 1],
    ]);
  });

  test('an entry exactly a row wide gets a row of its own', () {
    expect(spans([1, 3, 1], 3), [
      [1],
      [3],
      [1],
    ]);
  });

  test('an entry wider than a row is clamped to it', () {
    expect(spans([5, 1], 3), [
      [3],
      [1],
    ]);
    expect(spans([4], 1), [
      [1],
    ]);
  });

  test('no entries, no rows', () {
    expect(spans([], 4), isEmpty);
  });

  test('metrics match the max-extent grid rule', () {
    // 2 columns at 400 wide: ceil(400 / 232) = 2.
    final metrics = GridMetrics(400);
    expect(metrics.columns, 2);
    expect(metrics.cellWidth, 194);
    expect(metrics.spanWidth(2), 400);
    expect(GridMetrics(100).columns, 1);
  });
}
