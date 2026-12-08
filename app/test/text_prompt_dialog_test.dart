import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/widgets/text_prompt_dialog.dart';

/// An empty app, for its context.
Future<BuildContext> _host(WidgetTester tester) async {
  late BuildContext context;
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (c) {
          context = c;
          return const SizedBox();
        },
      ),
    ),
  );
  return context;
}

void main() {
  testWidgets('confirm returns the text and closes cleanly', (tester) async {
    final result = showTextPrompt(
      await _host(tester),
      title: 'Rename',
      confirmLabel: 'Save',
      initial: 'old',
    );
    await tester.pumpAndSettle();
    expect(find.text('old'), findsOneWidget);

    await tester.enterText(find.byType(TextField), 'new');
    await tester.tap(find.text('Save'));
    // Runs the exit animation, where a disposed controller would throw.
    await tester.pumpAndSettle();

    expect(await result, 'new');
    expect(find.byType(AlertDialog), findsNothing);
  });

  testWidgets('cancel returns null', (tester) async {
    final result = showTextPrompt(
      await _host(tester),
      title: 'Rename',
      confirmLabel: 'Save',
    );
    await tester.pumpAndSettle();

    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();

    expect(await result, isNull);
  });
}
