import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show Int64List;

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'src/rust/api/syncmark.dart';

/// Book covers by BookOrbit book id: what is cached is shown straight away, and fetching or
/// revalidating happens in the background, never blocking the UI. Listeners hear when a cover
/// arrives or changes. Widgets fall back to the generated cover when there is none.
abstract class CoverLoader extends ChangeNotifier {
  /// The cached cover's file path, if any. Never touches the network.
  String? cached(int? bookId);

  /// Check BookOrbit for [bookId]'s cover in the background (with the cached ETag), unless it
  /// was checked within [maxAge]. [Duration.zero] always checks (pull to refresh).
  void refresh(int? bookId, {Duration maxAge = const Duration(days: 1)});

  /// Drop cached covers of books not in [library] (book ids) nor in a slot.
  void prune(List<int> library);
}

/// Covers cached by Rust next to the state file (`covers/`), fetched with the KOReader login.
class BookOrbitCovers extends CoverLoader {
  BookOrbitCovers({required this.app, required this.account});

  final SyncMarkApp app;
  final Account account;

  /// Paths already looked up this run (`null`: none cached).
  final Map<int, String?> _paths = {};

  /// Checks running, and when each book was last checked this run (to skip repeated rebuilds).
  final Set<int> _running = {};
  final Map<int, DateTime> _checked = {};

  @override
  String? cached(int? bookId) {
    if (bookId == null) return null;
    return _paths.putIfAbsent(bookId, () => app.coverPath(bookId: bookId));
  }

  @override
  void refresh(int? bookId, {Duration maxAge = const Duration(days: 1)}) {
    if (bookId == null || _running.contains(bookId)) return;
    final last = _checked[bookId];
    if (maxAge > Duration.zero && last != null && DateTime.now().difference(last) < maxAge) return;
    _running.add(bookId);
    _checked[bookId] = DateTime.now();
    app
        .refreshCover(connection: account.connection(), bookId: bookId, maxAgeSeconds: maxAge.inSeconds)
        .then((path) {
          if (_paths[bookId] != path || !_paths.containsKey(bookId)) {
            _paths[bookId] = path;
            notifyListeners();
          }
        })
        // Offline or BookOrbit unreachable: keep showing what is cached.
        .catchError((Object _) {})
        .whenComplete(() => _running.remove(bookId));
  }

  @override
  void prune(List<int> library) {
    try {
      app.pruneCovers(libraryIds: Int64List.fromList(library));
      _paths.removeWhere((id, _) => !library.contains(id));
    } catch (_) {
      // A cache that could not be pruned is only a little larger.
    }
  }
}

/// No covers (signed-out flows and tests that do not care).
class NoCovers extends CoverLoader {
  @override
  String? cached(int? bookId) => null;

  @override
  void refresh(int? bookId, {Duration maxAge = const Duration(days: 1)}) {}

  @override
  void prune(List<int> library) {}
}
