import 'package:material_ui/material_ui.dart';

import '../../core/widgets/title_bar.dart';

/// What a viewer puts in its header, wherever it's shown.
class ViewerBar {
  final Widget title;

  /// How the item is doing: whether it's synced, its age and size.
  final Widget? status;
  final List<Widget> actions;

  /// Whether an edit is going on, to be left before the viewer.
  final bool editing;

  /// Leaves the edit. Null while it can't be, as it's being saved.
  final VoidCallback? onCancel;

  const ViewerBar({
    required this.title,
    this.status,
    this.actions = const [],
    this.editing = false,
    this.onCancel,
  });
}

/// Puts a viewer's header and content in what holds it, such as a page.
typedef ViewerFrame = Widget Function(
  BuildContext context,
  ViewerBar bar,
  Widget body,
);

/// The frame of a viewer that is a page of its own.
Widget viewerPageFrame(BuildContext context, ViewerBar bar, Widget body) =>
    Scaffold(
      appBar: StashAppBar(
        leading: bar.editing
            ? IconButton(
                tooltip: 'Cancel',
                icon: const Icon(Icons.close),
                onPressed: bar.onCancel,
              )
            : null,
        title: bar.title,
        actions: bar.actions,
      ),
      body: ViewerStatusRow(status: bar.status, body: body),
    );

/// [status] in a row above [body], where the header has no room for it.
class ViewerStatusRow extends StatelessWidget {
  final Widget? status;
  final Widget body;
  final EdgeInsets padding;
  final bool divided;

  const ViewerStatusRow({
    super.key,
    required this.status,
    required this.body,
    this.padding = const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
    this.divided = true,
  });

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      if (status case final status?) ...[
        Padding(
          padding: padding,
          child: Align(alignment: Alignment.centerLeft, child: status),
        ),
        if (divided) const Divider(height: 1),
      ],
      Expanded(
        // Keeps its state as the status comes and goes.
        key: const ValueKey('body'),
        child: body,
      ),
    ],
  );
}
