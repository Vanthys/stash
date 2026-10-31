import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/utils/svg.dart';

void main() {
  testWidgets('an SVG is drawn with its longer side at the given size', (
    tester,
  ) async {
    final svg = utf8.encode(
      '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">'
      '<rect width="40" height="20" fill="red"/></svg>',
    );
    final image = await tester.runAsync(() => rasterizeSvg(svg, 100));
    expect((image!.width, image.height), (100, 50));
    image.dispose();
  });

  testWidgets('a broken SVG throws', (tester) async {
    final error = await tester.runAsync(
      () => rasterizeSvg(utf8.encode('not an svg'), 100).then<Object?>((image) {
        image.dispose();
        return null;
      }, onError: (Object e) => e),
    );
    expect(error, isNotNull);
  });
}
