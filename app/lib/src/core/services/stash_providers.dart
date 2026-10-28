import 'package:provider/provider.dart';
import 'package:provider/single_child_widget.dart';

import 'stash_service.dart';

/// The session and its models, so screens can watch only what they show. The
/// session owns and disposes the models.
List<SingleChildWidget> stashProviders(StashService Function() create) => [
  ChangeNotifierProvider<StashService>(create: (_) => create()),
  ListenableProvider<ItemsModel>(
    create: (context) => context.read<StashService>().items,
  ),
  ListenableProvider<SyncModel>(
    create: (context) => context.read<StashService>().sync,
  ),
  ListenableProvider<DevicesModel>(
    create: (context) => context.read<StashService>().devices,
  ),
  ListenableProvider<NearbyModel>(
    create: (context) => context.read<StashService>().nearby,
  ),
];
