import 'dart:math';

import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/widgets/title_bar.dart';
import 'item_search_bar.dart';

/// The desktop layout's title bar, with search in the middle. The space around
/// it drags the window.
class HomeTopBar extends StatelessWidget {
  final FocusNode searchFocus;

  /// Goes from the search to the cards it found.
  final VoidCallback onLeaveSearch;

  /// How much of the window's start the sidebar takes.
  final double sidebarWidth;

  const HomeTopBar({
    super.key,
    required this.searchFocus,
    required this.onLeaveSearch,
    required this.sidebarWidth,
  });

  static const _maxWidth = 560.0;

  @override
  Widget build(BuildContext context) {
    final buttons = windowButtonInsets(context);
    final searching = context.select<ItemsModel, bool>(
      (model) => model.query.text.isNotEmpty,
    );
    final scheme = Theme.of(context).colorScheme;
    void clear() {
      final model = context.read<ItemsModel>();
      model.setQuery(model.query.copyWith(text: ''));
    }

    // The same room on both sides, so search is centred over the cards.
    final side = max(max(0.0, buttons.left - sidebarWidth), buttons.right) + 12;
    return SizedBox(
      height: titleBarHeight,
      child: Stack(
        fit: StackFit.expand,
        children: [
          const WindowDragArea(),
          Padding(
            padding: EdgeInsets.symmetric(horizontal: side, vertical: 6),
            child: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  maxWidth: _maxWidth,
                  minHeight: double.infinity,
                ),
                child: Material(
                  color: scheme.surfaceContainerHigh,
                  borderRadius: BorderRadius.circular(18),
                  clipBehavior: Clip.antiAlias,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTap: searchFocus.requestFocus,
                    child: Row(
                      children: [
                        const SizedBox(width: 12),
                        Icon(
                          Icons.search,
                          size: 20,
                          color: scheme.onSurfaceVariant,
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: SearchField(
                            focusNode: searchFocus,
                            inBar: true,
                            onLeave: onLeaveSearch,
                            onClose: () {
                              clear();
                              searchFocus.unfocus();
                            },
                          ),
                        ),
                        if (searching)
                          IconButton(
                            tooltip: 'Clear search',
                            icon: const Icon(Icons.close, size: 18),
                            onPressed: () {
                              clear();
                              searchFocus.requestFocus();
                            },
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
