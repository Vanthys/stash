import 'package:material_ui/material_ui.dart';

import 'corners.dart';

/// A short message in a tinted box: an error, or neutral information.
class Notice extends StatelessWidget {
  final String text;
  final bool isError;
  final TextAlign textAlign;

  /// Merged into the text style, after the tint's text color.
  final TextStyle? style;

  const Notice(
    this.text, {
    super.key,
    this.isError = false,
    this.textAlign = TextAlign.center,
    this.style,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: isError ? scheme.errorContainer : scheme.secondaryContainer,
        borderRadius: Corners.surface,
      ),
      child: Text(
        text,
        textAlign: textAlign,
        style: TextStyle(
          color: isError
              ? scheme.onErrorContainer
              : scheme.onSecondaryContainer,
        ).merge(style),
      ),
    );
  }
}
