import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:syncmark_app/account.dart';
import 'package:syncmark_app/live/live_reading.dart';
import 'package:syncmark_app/main.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

import 'bookmark_screen_test.dart' show hostLibrary, pageShown;

/// Records what Dart asks of the native lock-screen code.
class FakeLivePlatform implements LiveReadingPlatform {
  final calls = <String>[];
  LiveReadingHandler? current;
  bool granted = false;

  LiveStatus get _status => LiveStatus(supported: true, notificationsAllowed: granted);

  @override
  Future<LiveStatus> configure(String statePath) async {
    calls.add('configure');
    return _status;
  }

  @override
  Future<LiveStatus> refresh() async {
    calls.add('refresh');
    return _status;
  }

  @override
  Future<LiveStatus> requestPermission() async {
    calls.add('requestPermission');
    granted = true;
    return _status;
  }

  @override
  set handler(LiveReadingHandler? handler) => current = handler;
}

const account = Account(serverUrl: 'http://127.0.0.1:9', username: 'u', key: 'k');
const doc = '0123456789abcdef0123456789abcdef';

void main() {
  setUpAll(() async => RustLib.init(externalLibrary: hostLibrary()));

  late SyncMarkApp app;
  late String path;
  late FakeLivePlatform platform;
  late LiveReadingController live;

  setUp(() {
    final dir = Directory.systemTemp.createTempSync('syncmark');
    path = '${dir.path}/state.json';
    app = SyncMarkApp.open(path: path);
    app.assignBook(document: doc, title: 'Dune', totalPages: 400, pageOffset: 0);
    platform = FakeLivePlatform();
    live = LiveReadingController(app: app, store: MemoryAccountStore(account), platform: platform);
  });

  Future<void> pumpApp(WidgetTester tester) =>
      tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account, live: live));

  testWidgets('the first page press starts a session and asks to show the controller', (tester) async {
    await pumpApp(tester);
    expect(find.byKey(const Key('start-reading')), findsOneWidget);

    await tester.tap(find.byKey(const Key('up')));
    await tester.pump();
    expect(app.view().session, isNotNull);
    expect(find.byKey(const Key('session')), findsOneWidget);
    expect(platform.calls, ['requestPermission', 'refresh']);

    await tester.tap(find.byKey(const Key('up')));
    await tester.pump();
    expect(platform.calls, ['requestPermission', 'refresh', 'refresh'], reason: 'asked once');

    await tester.tap(find.byKey(const Key('end-reading')));
    await tester.pump();
    expect(app.view().session, isNull);
    expect(find.byKey(const Key('start-reading')), findsOneWidget);
    expect(platform.calls.last, 'refresh', reason: 'native removes the controller');
  });

  testWidgets('Start reading starts a session without turning a page', (tester) async {
    await pumpApp(tester);
    await tester.tap(find.byKey(const Key('start-reading')));
    await tester.pump();
    expect(app.view().session, isNotNull);
    expect(pageShown(tester), '1');
    expect(platform.calls, ['requestPermission', 'refresh']);
  });

  testWidgets('a lock-screen press shows up in the open app', (tester) async {
    await pumpApp(tester);
    // Native code changes the shared Rust state, then tells Dart.
    final other = SyncMarkApp.open(path: path);
    other.press(button: Button.up);
    other.press(button: Button.up);
    platform.current!.stateChanged();
    await tester.pump();
    expect(pageShown(tester), '3');
    expect(find.byKey(const Key('session')), findsOneWidget);
  });

  testWidgets('tapping the page in the Live Activity opens page entry', (tester) async {
    await pumpApp(tester);
    platform.current!.pageEntryRequested();
    await tester.pumpAndSettle();
    expect(find.text('Go to page'), findsOneWidget);
    await tester.enterText(find.byType(TextField), '120');
    await tester.tap(find.text('Go'));
    // The typed page starts a sync whose indicator animates until the (unreachable) server answers,
    // so pump a fixed time instead of waiting for the screen to settle.
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(pageShown(tester), '120');
    expect(app.view().pendingProgress, 1, reason: 'a typed page is queued for BookOrbit');
    expect(app.view().session, isNotNull);
  });

  testWidgets('a page entry asked for before the app was up opens once it is', (tester) async {
    live.pageEntryRequested();
    await pumpApp(tester);
    await tester.pumpAndSettle();
    expect(find.text('Go to page'), findsOneWidget);
  });

  test('native sync requests upload with the stored login and report retry', () async {
    app.setPage(page: 120);
    final result = await platform.current!.sync();
    expect(result['retry'], isTrue, reason: 'BookOrbit unreachable: try again later');
    expect(app.view().pendingProgress, 1, reason: 'nothing lost');

    final signedOut = LiveReadingController(app: app, store: MemoryAccountStore(), platform: FakeLivePlatform());
    expect(await signedOut.sync(), containsPair('retry', false));
  });

  test('the method channel decodes native calls and survives a missing plugin', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    final channelLive = MethodChannelLiveReading();
    expect((await channelLive.refresh()).supported, isFalse, reason: 'no native side in tests');

    var changed = 0;
    final controller = LiveReadingController(app: app, store: MemoryAccountStore(account), platform: channelLive)
      ..addListener(() => changed++);
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    const codec = StandardMethodCodec();
    await messenger.handlePlatformMessage(
      MethodChannelLiveReading.channel.name,
      codec.encodeMethodCall(const MethodCall('changed')),
      (_) {},
    );
    expect(changed, 1);
    controller.dispose();
  });
}
