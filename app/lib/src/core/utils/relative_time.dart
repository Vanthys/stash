// Small, dependency-free "x ago" formatting for item timestamps. Deliberately
// not the `timeago` package — this is the only place we need it, and a
// handful of buckets is simpler than pulling in (and localizing) a whole
// dependency for it.
import 'package:intl/intl.dart';

/// "just now" / "5m ago" / "3h ago" / "12d ago" / falls back to an absolute
/// date once it's more than ~a month old, where "ago" stops being useful.
String formatRelative(DateTime time, {DateTime? now}) {
  final reference = now ?? DateTime.now();
  final diff = reference.difference(time);

  if (diff.isNegative || diff.inSeconds < 60) return 'just now';
  if (diff.inMinutes < 60) return '${diff.inMinutes}m ago';
  if (diff.inHours < 24) return '${diff.inHours}h ago';
  if (diff.inDays < 30) return '${diff.inDays}d ago';
  return DateFormat.yMMMd().format(time);
}

/// Full absolute date + time, for a tooltip/long-press over the relative
/// label above.
String formatAbsolute(DateTime time) => DateFormat.yMMMd().add_jm().format(time);
