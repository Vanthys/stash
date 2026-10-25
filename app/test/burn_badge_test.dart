import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/burn_badge.dart';

void main() {
  testWidgets('the badge shows when the item disappears', (tester) async {
    final at = DateTime(2030, 1, 2, 15, 30).millisecondsSinceEpoch;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(body: BurnBadge(expiresAtMs: BigInt.from(at))),
      ),
    );
    expect(find.byIcon(Icons.local_fire_department_outlined), findsOneWidget);
    final tooltip = tester.widget<Tooltip>(find.byType(Tooltip));
    expect(tooltip.message, startsWith('Disappears Jan 2, 2030'));
  });
}
