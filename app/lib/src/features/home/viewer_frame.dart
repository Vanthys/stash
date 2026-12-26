import 'package:material_ui/material_ui.dart';

import '../../core/widgets/title_bar.dart';

/// What a viewer puts in its header, wherever it's shown.
class ViewerBar {
  /// Null leaves the place to the frame, for its own way back.
  final Widget? leading;
  final Widget title;
  final List<Widget> actions;

  const ViewerBar({this.leading, required this.title, this.actions = const []});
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
        leading: bar.leading,
        title: bar.title,
        actions: bar.actions,
      ),
      body: body,
    );
