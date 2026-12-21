import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/syncmark.dart';
import 'bookmark_link.dart';

enum HardwarePhase {
  /// No bookmark paired, or not started.
  idle,

  /// A connection to the bonded bookmark is pending: press Sync on it.
  waiting,

  /// Connected, receiving frames.
  syncing,
}

/// Keeps a pending connection to the bonded bookmark while the app runs; when the bookmark
/// advertises after a Sync press, receives its frames into Rust, writes the Rust-encoded answer
/// (Ack once the state is saved, or SyncFailed) to `control` and disconnects.
class HardwareSyncController extends ChangeNotifier {
  HardwareSyncController({
    required this.app,
    required this.link,
    this.onSynced,
    this.beforeAnswer,
    this.beforeAnswerTimeout = const Duration(seconds: 8),
    this.retryDelay = const Duration(seconds: 5),
    this.frameTimeout = const Duration(seconds: 30),
  });

  final SyncMarkApp app;
  final BookmarkLink link;

  /// Called after each saved sync (e.g. to upload to BookOrbit).
  final void Function(HardwareSyncSummary summary)? onSynced;
  final Duration retryDelay;

  /// Run once a sync is saved, before answering the bookmark: a sync with BookOrbit, so the
  /// pages just read are checked against the ebook and the bookmark is told where the ebook is
  /// now ([SyncMarkApp.remotePageControls]). The bookmark waits 30 s for the answer, so this
  /// gets [beforeAnswerTimeout]; past that (or offline) the last known positions go.
  final Future<void> Function()? beforeAnswer;
  final Duration beforeAnswerTimeout;

  /// Longest gap between notifications before the app gives up on a sync.
  final Duration frameTimeout;

  HardwarePhase _phase = HardwarePhase.idle;
  HardwarePhase get phase => _phase;

  String? _lastError;

  /// Why the last sync failed; cleared by a successful one.
  String? get lastError => _lastError;

  HardwareSyncSummary? _lastSummary;
  HardwareSyncSummary? get lastSummary => _lastSummary;

  bool _running = false;
  int _generation = 0;
  BookmarkConnection? _connection;

  bool get running => _running;

  /// Start (or restart) waiting for the paired bookmark. Does nothing if none is paired.
  void start() {
    if (_running || app.view().device == null) return;
    _running = true;
    unawaited(_loop(++_generation));
  }

  /// Stop waiting (app closed, device unpaired). A sync in progress is cut off; the bookmark
  /// keeps its events.
  Future<void> stop() async {
    _running = false;
    _generation++;
    _setPhase(HardwarePhase.idle);
    final connection = _connection;
    _connection = null;
    await connection?.disconnect().catchError((_) {});
  }

  Future<void> _loop(int generation) async {
    bool current() => _running && generation == _generation;
    while (current()) {
      final device = app.view().device;
      if (device == null) break;
      _setPhase(HardwarePhase.waiting);
      try {
        final connection = await link.connect(device.id);
        if (!current()) {
          await connection.disconnect();
          break;
        }
        _connection = connection;
        _setPhase(HardwarePhase.syncing);
        await _syncOver(connection);
      } catch (e) {
        if (!current()) break;
        // A connect timeout just means the bookmark was not woken up; not worth reporting.
        if (_phase == HardwarePhase.syncing) _lastError = '$e';
        notifyListeners();
        await Future<void>.delayed(retryDelay);
      } finally {
        _connection = null;
      }
    }
    if (generation == _generation) {
      _running = false;
      _setPhase(HardwarePhase.idle);
    }
  }

  /// One sync over an open connection.
  Future<void> _syncOver(BookmarkConnection connection) async {
    app.beginHardwareSync();
    final done = Completer<FrameOutcome>();
    late StreamSubscription<Uint8List> sub;
    sub = connection
        .frames()
        .timeout(frameTimeout)
        .listen(
          (frame) {
            if (done.isCompleted) return;
            final outcome = app.receiveFrame(frame: frame);
            if (outcome.control != null) done.complete(outcome);
          },
          onError: (Object e) {
            if (!done.isCompleted) {
              done.complete(
                FrameOutcome(
                  control: syncFailedControl(),
                  titles: const [],
                  error: e is TimeoutException ? 'The bookmark stopped sending' : '$e',
                ),
              );
            }
          },
          onDone: () {
            if (!done.isCompleted) done.completeError(StateError('The bookmark disconnected during the sync'));
          },
        );
    try {
      final outcome = await done.future;
      // Not awaited: cancelling may wait for the platform; the answer should go out first.
      unawaited(sub.cancel());
      final saved = outcome.error == null && outcome.summary != null;
      final before = beforeAnswer;
      if (saved && before != null) {
        try {
          await before().timeout(beforeAnswerTimeout);
        } catch (_) {
          // Offline or slow: the bookmark gets the last known ebook positions.
        }
      }
      // The book titles first, for the bookmark's screen, then where the ebook is for each
      // slot. Firmware from before these rejects them; that must not cost the sync, so stop
      // sending them and answer as usual.
      final extras = [...outcome.titles, if (saved) ...app.remotePageControls()];
      for (final message in extras) {
        try {
          await connection.writeControl(message);
        } catch (_) {
          break;
        }
      }
      try {
        await connection.writeControl(outcome.control!);
      } catch (e) {
        // The Ack did not arrive: the bookmark keeps the events and sends them again next time
        // (BookOrbit de-duplicates reading time).
        if (outcome.error == null) throw StateError('Could not confirm the sync to the bookmark: $e');
      }
      final summary = outcome.summary;
      if (outcome.error != null || summary == null) {
        _lastError = outcome.error ?? 'Sync failed';
      } else {
        _lastError = null;
        _lastSummary = summary;
        onSynced?.call(summary);
      }
    } finally {
      unawaited(sub.cancel());
      await connection.disconnect().catchError((_) {});
      notifyListeners();
    }
  }

  void _setPhase(HardwarePhase phase) {
    if (_phase == phase) return;
    _phase = phase;
    notifyListeners();
  }

  @override
  void dispose() {
    _running = false;
    _generation++;
    final connection = _connection;
    _connection = null;
    connection?.disconnect().catchError((_) {});
    super.dispose();
  }
}
