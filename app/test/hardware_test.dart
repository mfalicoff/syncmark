import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:syncmark_app/account.dart';
import 'package:syncmark_app/ble/bookmark_link.dart';
import 'package:syncmark_app/main.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

import 'bookmark_screen_test.dart' show hostLibrary, pageShown;

// --- Frames as the bookmark sends them (protocol v2, little endian) ---------------------------

void _u16(BytesBuilder b, int v) => b.add([v & 0xff, v >> 8]);
void _u32(BytesBuilder b, int v) => b.add([v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, v >> 24]);

Uint8List statusFrame({
  required List<int> pages,
  int slot = 0,
  int nowS = 1000,
  required int pending,
  int batteryMv = 0,
}) {
  final b = BytesBuilder()..add([2, 1, slot]);
  for (final p in pages) {
    _u16(b, p);
  }
  _u32(b, nowS);
  _u16(b, pending);
  _u16(b, 0); // dropped
  b.addByte(0); // resets
  _u16(b, batteryMv);
  return b.toBytes();
}

/// (slot, page, startS, durationS) events.
Uint8List eventsFrame(List<(int, int, int, int)> events) {
  final b = BytesBuilder()..add([2, 2, events.length]);
  for (final (slot, page, start, duration) in events) {
    b.addByte(slot);
    _u16(b, page);
    _u32(b, start);
    _u32(b, duration);
  }
  return b.toBytes();
}

// --- A radio-free BookmarkLink ------------------------------------------------------------------

class FakeConnection implements BookmarkConnection {
  final frames$ = StreamController<Uint8List>();
  final written = <List<int>>[];
  bool disconnected = false;

  @override
  Stream<Uint8List> frames() => frames$.stream;

  @override
  Future<void> writeControl(Uint8List bytes) async => written.add(bytes.toList());

  @override
  Future<void> disconnect() async {
    disconnected = true;
    if (!frames$.isClosed) unawaited(frames$.close());
  }
}

class FakeLink implements BookmarkLink {
  final scan$ = StreamController<FoundBookmark>.broadcast();
  final paired = <String>[];
  Completer<void>? pairing;
  Completer<BookmarkConnection>? pendingConnect;

  @override
  Future<void> ensurePermissions() async {}

  @override
  Stream<FoundBookmark> scan() => scan$.stream;

  @override
  Future<void> pair(String deviceId) async {
    pairing = Completer<void>();
    await pairing!.future;
    paired.add(deviceId);
  }

  @override
  Future<void> unpair(String deviceId) async {}

  @override
  Future<BookmarkConnection> connect(String deviceId, {Duration timeout = const Duration(minutes: 10)}) {
    pendingConnect = Completer<BookmarkConnection>();
    return pendingConnect!.future;
  }

  /// The bookmark advertised after a Sync press and the pending connection completed.
  FakeConnection wake() {
    final connection = FakeConnection();
    pendingConnect!.complete(connection);
    return connection;
  }
}

const doc = '0123456789abcdef0123456789abcdef';
const account = Account(serverUrl: 'http://127.0.0.1:9', username: 'u', key: 'k');

SyncMarkApp freshApp() {
  final dir = Directory.systemTemp.createTempSync('syncmark');
  return SyncMarkApp.open(path: '${dir.path}/state.json');
}

void main() {
  setUpAll(() async => RustLib.init(externalLibrary: hostLibrary()));

  testWidgets('pairing: scan, pick the bookmark, bond, remember it', (tester) async {
    final app = freshApp();
    final link = FakeLink();
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account, link: link));

    await tester.tap(find.byKey(const Key('device')));
    await tester.pumpAndSettle();
    expect(find.text('No bookmark paired'), findsOneWidget);
    await tester.tap(find.byKey(const Key('pair')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));

    link.scan$.add(const FoundBookmark(id: 'AA:BB:CC:DD:EE:FF', name: 'SyncMark'));
    await tester.pump();
    await tester.tap(find.byKey(const Key('found-AA:BB:CC:DD:EE:FF')));
    await tester.pump();
    expect(find.byKey(const Key('pairing')), findsOneWidget, reason: 'the OS passkey prompt is up');

    link.pairing!.complete();
    await tester.pumpAndSettle();
    expect(link.paired, ['AA:BB:CC:DD:EE:FF']);
    expect(app.view().device?.id, 'AA:BB:CC:DD:EE:FF');
    expect(app.view().hardwareSource, isTrue);
    expect(find.text('Waiting: press Sync on the bookmark'), findsOneWidget);
    expect(link.pendingConnect, isNotNull, reason: 'a connection to the bonded bookmark is pending');

    // Back on the bookmark screen the on-screen buttons give way to the hardware.
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('up')), findsNothing);
    expect(find.byKey(const Key('hardware-source')), findsOneWidget);
  });

  testWidgets('a hardware sync acks, shows the pages and battery, and queues stats', (tester) async {
    final app = freshApp();
    app.assignBook(document: doc, title: 'Dune', totalPages: 400, pageOffset: 0);
    app.pairDevice(id: 'bookmark-1', name: 'SyncMark');
    final link = FakeLink();
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account, link: link));
    await tester.pump();

    final connection = link.wake();
    await tester.pump();
    connection.frames$.add(statusFrame(pages: [42, 1, 1, 1], pending: 2, batteryMv: 3870));
    await tester.pump();
    expect(connection.written, isEmpty, reason: 'nothing to answer before all events arrived');
    connection.frames$.add(eventsFrame([(0, 40, 100, 300), (0, 41, 400, 500)]));
    for (var i = 0; i < 5; i++) {
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
      await tester.pump();
    }
    await tester.pump();

    expect(connection.written, [
      [2, 5, 0, ...'Dune'.codeUnits],
      [2, 5, 1],
      [2, 5, 2],
      [2, 5, 3],
      // Where the ebook is, per slot: unknown here (BookOrbit is unreachable in this test).
      [2, 6, 0, 0, 0],
      [2, 6, 1, 0, 0],
      [2, 6, 2, 0, 0],
      [2, 6, 3, 0, 0],
      [2, 3, 2, 0],
    ], reason: 'every slot\'s title and ebook page, then Ack 2, encoded by Rust');
    expect(connection.disconnected, isTrue);
    expect(pageShown(tester), '42', reason: "the hardware's page");
    final view = app.view();
    expect(view.pendingStats, 2);
    expect(view.device!.status!.batteryMv, 3870);

    await tester.tap(find.byKey(const Key('device')));
    await tester.pumpAndSettle();
    expect(tester.widget<Text>(find.byKey(const Key('battery'))).data, '3.87 V');
    expect(tester.widget<Text>(find.byKey(const Key('last-sync'))).data, 'just now');
    expect(tester.widget<Text>(find.byKey(const Key('pending'))).data, startsWith('2 page times'));

    // The toggle brings the on-screen bookmark back.
    await tester.tap(find.byKey(const Key('use-phone')));
    await tester.pump();
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('up')), findsOneWidget);
    expect(pageShown(tester), '1', reason: 'the on-screen bookmark has its own pages');
  });

  testWidgets('a broken sync answers SyncFailed and keeps nothing', (tester) async {
    final app = freshApp();
    app.pairDevice(id: 'bookmark-1', name: 'SyncMark');
    final link = FakeLink();
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account, link: link));
    await tester.pump();

    final connection = link.wake();
    await tester.pump();
    // Events before any Status frame: the receiver rejects it.
    connection.frames$.add(eventsFrame([(0, 40, 100, 300)]));
    await tester.pump();
    await tester.pump();

    expect(connection.written, [
      [2, 4],
    ], reason: 'SyncFailed: the bookmark keeps its events');
    expect(connection.disconnected, isTrue);
    expect(app.view().pendingStats, 0);
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.textContaining('Bookmark sync failed'), findsOneWidget);

    await tester.tap(find.byKey(const Key('device')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('sync-error')), findsOneWidget);
    expect(tester.widget<Text>(find.byKey(const Key('last-sync'))).data, 'never');
  });
}
