import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../account.dart';
import '../src/rust/api/syncmark.dart';

/// What the platform can show on the lock screen.
class LiveStatus {
  const LiveStatus({this.supported = false, this.notificationsAllowed = false, this.liveUpdates = false});

  factory LiveStatus.fromMap(Object? raw) {
    final m = raw is Map ? raw : const {};
    return LiveStatus(
      supported: m['supported'] == true,
      notificationsAllowed: m['notificationsAllowed'] == true,
      liveUpdates: m['liveUpdates'] == true,
    );
  }

  /// The platform has a lock-screen controller (iOS 16.1+ Live Activity, Android notification).
  final bool supported;

  /// Android: notifications allowed. iOS: Live Activities allowed in Settings.
  final bool notificationsAllowed;

  /// Android 16+: promoted to a Live Update. iOS: interactive buttons (iOS 17+).
  final bool liveUpdates;
}

/// Calls from the native lock-screen code into Dart.
abstract class LiveReadingHandler {
  /// A lock-screen press changed the state (already saved by Rust).
  void stateChanged();

  /// Upload what is queued. Returns `{'retry': bool, ...}`.
  Future<Map<String, Object?>> sync();

  /// iOS: the reader tapped the page in the Live Activity; ask for the page number.
  void pageEntryRequested();
}

/// The native side of the lock-screen controller (a fake in tests).
abstract class LiveReadingPlatform {
  /// Tell native code where the state file is and redraw.
  Future<LiveStatus> configure(String statePath);

  /// Redraw from the state file: show, update or remove the controller.
  Future<LiveStatus> refresh();

  /// Ask for permission to show it (Android 13+ notifications).
  Future<LiveStatus> requestPermission();

  set handler(LiveReadingHandler? handler);
}

/// No lock-screen controller (tests, desktop).
class NoLiveReading implements LiveReadingPlatform {
  const NoLiveReading();

  @override
  Future<LiveStatus> configure(String statePath) async => const LiveStatus();

  @override
  Future<LiveStatus> refresh() async => const LiveStatus();

  @override
  Future<LiveStatus> requestPermission() async => const LiveStatus();

  @override
  set handler(LiveReadingHandler? handler) {}
}

/// `dev.syncmark/live_reading`: LiveReadingPlugin.kt on Android, LiveReadingPlugin.swift on iOS.
class MethodChannelLiveReading implements LiveReadingPlatform {
  static const channel = MethodChannel('dev.syncmark/live_reading');

  LiveReadingHandler? _handler;

  @override
  set handler(LiveReadingHandler? handler) {
    _handler = handler;
    channel.setMethodCallHandler(handler == null ? null : _onCall);
  }

  Future<Object?> _onCall(MethodCall call) async {
    final handler = _handler;
    if (handler == null) return null;
    switch (call.method) {
      case 'changed':
        handler.stateChanged();
        return null;
      case 'sync':
        return handler.sync();
      case 'openPageEntry':
        handler.pageEntryRequested();
        return null;
    }
    throw MissingPluginException(call.method);
  }

  Future<LiveStatus> _call(String method, [Object? args]) async {
    try {
      return LiveStatus.fromMap(await channel.invokeMethod<Object?>(method, args));
    } on MissingPluginException {
      return const LiveStatus();
    } on PlatformException catch (e) {
      debugPrint('live reading $method: $e');
      return const LiveStatus();
    }
  }

  @override
  Future<LiveStatus> configure(String statePath) => _call('configure', {'statePath': statePath});

  @override
  Future<LiveStatus> refresh() => _call('refresh');

  @override
  Future<LiveStatus> requestPermission() => _call('requestPermission');
}

/// Upload what is queued with the stored login. Used by the app, by native code through
/// [LiveReadingController.sync], and by the background entrypoint.
Future<Map<String, Object?>> syncQueued(SyncMarkApp app, AccountStore store) async {
  final account = await store.load();
  if (account == null) return {'retry': false, 'error': 'signed out'};
  try {
    final r = await app.syncNow(connection: account.connection());
    return {
      'retry': r.error != null && r.retryable,
      'statsSent': r.statsSent,
      'progressSent': r.progressSent,
      'error': r.error,
    };
  } catch (e) {
    // e.g. a sync already running from the app: try again a little later.
    return {'retry': true, 'error': '$e'};
  }
}

/// Keeps the lock-screen controller in step with the app and answers native calls.
class LiveReadingController extends ChangeNotifier implements LiveReadingHandler {
  LiveReadingController({required this.app, required this.store, required this.platform}) {
    platform.handler = this;
  }

  final SyncMarkApp app;
  final AccountStore store;
  final LiveReadingPlatform platform;

  LiveStatus status = const LiveStatus();
  final _pageEntry = StreamController<void>.broadcast();
  bool _pageEntryPending = false;

  /// Fires when the reader asked (from the lock screen) to type a page.
  Stream<void> get pageEntryRequests => _pageEntry.stream;

  /// A page entry asked for before anything listened (cold start from the Live Activity).
  bool takePendingPageEntry() {
    final pending = _pageEntryPending;
    _pageEntryPending = false;
    return pending;
  }

  Future<void> configure(String statePath) async => status = await platform.configure(statePath);

  /// Redraw after the app changed the state. The first time a session starts, ask for
  /// permission to show the controller.
  Future<void> update({required bool sessionStarted}) async {
    if (sessionStarted && !status.notificationsAllowed) {
      status = await platform.requestPermission();
    }
    status = await platform.refresh();
  }

  @override
  void stateChanged() => notifyListeners();

  @override
  Future<Map<String, Object?>> sync() async {
    final result = await syncQueued(app, store);
    notifyListeners();
    return result;
  }

  @override
  void pageEntryRequested() {
    if (_pageEntry.hasListener) {
      _pageEntry.add(null);
    } else {
      _pageEntryPending = true;
    }
  }

  @override
  void dispose() {
    platform.handler = null;
    _pageEntry.close();
    super.dispose();
  }
}
