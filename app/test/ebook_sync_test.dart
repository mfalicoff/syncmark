// The paper book against the ebook on the bookmark screen, through the real Rust client and a
// fake kosync server on localhost.
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:syncmark_app/account.dart';
import 'package:syncmark_app/main.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

import 'bookmark_screen_test.dart' show hostLibrary, pageShown;
import 'fake_kosync.dart';
import 'hardware_test.dart' show FakeLink, eventsFrame, statusFrame;

const doc = '0123456789abcdef0123456789abcdef';

String cardTitle(WidgetTester tester) => tester.widget<Text>(find.byKey(const Key('ebook-sync-title'))).data!;
String cardDetail(WidgetTester tester) => tester.widget<Text>(find.byKey(const Key('ebook-sync-detail'))).data!;

/// Let real network calls (Rust threads, the fake server) finish, pumping frames meanwhile.
/// Pull down on the screen: a slow drag from the top, past the refresh trigger.
Future<void> pullToRefresh(WidgetTester tester) async {
  await tester.timedDrag(find.byKey(const Key('page')), const Offset(0, 300), const Duration(milliseconds: 400));
  await tester.pump();
}

Future<void> settle(WidgetTester tester, {int rounds = 6}) async {
  for (var i = 0; i < rounds; i++) {
    await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
    await tester.pump();
  }
}

void main() {
  setUpAll(() async => RustLib.init(externalLibrary: hostLibrary()));

  late FakeKosync server;
  late SyncMarkApp app;

  setUp(() {
    final dir = Directory.systemTemp.createTempSync('syncmark');
    app = SyncMarkApp.open(path: '${dir.path}/state.json');
    app.assignBook(document: doc, title: 'Dune', totalPages: 400, pageOffset: 0);
  });

  Future<void> open(WidgetTester tester, {FakeLink? link}) async {
    // A phone-sized screen (a large iPhone), not the test default 800 x 600.
    tester.view.physicalSize = const Size(1290, 2796);
    tester.view.devicePixelRatio = 3;
    addTearDown(tester.view.reset);
    server = (await tester.runAsync(FakeKosync.start))!;
    addTearDown(() => tester.runAsync(server.close));
    final Account account = server.account;
    await tester.pumpWidget(
      SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account, link: link ?? FakeLink()),
    );
  }

  testWidgets('a sync confirms where the ebook is now, then settles on "in sync"', (tester) async {
    app.setPage(page: 120);
    await open(tester);
    expect(cardTitle(tester), 'Page 120 not sent yet', reason: 'known at once, before any network');
    await settle(tester);

    // Opening the app sent the waiting page; the card says where the ebook is now.
    expect(server.pushes.single['percentage'], 120 / 400);
    expect(cardTitle(tester), 'Ebook is now on page 120');
    expect(cardDetail(tester), '30 %');
    await tester.pump(const Duration(seconds: 5));
    expect(cardTitle(tester), 'In sync with the ebook');
    expect(cardDetail(tester), 'Page 120 · 30 % · just now');
    expect(find.byKey(const Key('ebook-mark')), findsOneWidget);
    expect(app.view().slots[0].ebook.state, EbookState.inSync);
  });

  testWidgets('the ebook further on: shown with a one-tap catch-up, never pushed over', (tester) async {
    app.setPage(page: 120);
    await open(tester);
    server.readElsewhere(doc, 143 / 400);
    await settle(tester);

    expect(server.pushes, isEmpty, reason: 'page 120 must not pull the ebook back from 143');
    expect(cardTitle(tester), 'Ebook is at page 143');
    expect(cardDetail(tester), '23 pages ahead · 36 % · KOReader, 2 h ago');
    expect(find.byKey(const Key('ebook-sync-ebookAhead')), findsOneWidget);

    await tester.tap(find.byKey(const Key('ebook-follow')));
    await tester.pump();
    expect(pageShown(tester), '143');
    expect(cardTitle(tester), 'In sync with the ebook');
    expect(app.view().pendingProgress, 0, reason: 'nothing to send: BookOrbit is already there');
    await settle(tester, rounds: 2);
    expect(server.pushes, isEmpty);

    // Reading on from there (a jump: page turns within a second are not reading) goes out as
    // usual, straight away.
    await tester.tap(find.byKey(const Key('page')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('page-entry')), '150');
    await tester.tap(find.text('Go'));
    await tester.pump();
    expect(pageShown(tester), '150');
    expect(cardTitle(tester), 'Syncing with the ebook…');
    await settle(tester);
    expect(server.pushes.single['percentage'], 150 / 400);
    expect(cardTitle(tester), 'Ebook is now on page 150');
    await tester.pump(const Duration(seconds: 5));
  });

  testWidgets('the ebook further on: the paper page can still be sent, after a confirmation', (tester) async {
    app.setPage(page: 100);
    await open(tester);
    // Someone skimmed the ebook to the end.
    server.readElsewhere(doc, 300 / 400);
    await settle(tester);
    expect(cardTitle(tester), 'Ebook is at page 300');
    expect(server.pushes, isEmpty);

    await tester.tap(find.byKey(const Key('ebook-send-instead')));
    await tester.pumpAndSettle();
    expect(find.textContaining('moves it back there'), findsOneWidget);
    // Cancel keeps it where it is.
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    await settle(tester, rounds: 2);
    expect(server.pushes, isEmpty);

    await tester.tap(find.byKey(const Key('ebook-send-instead')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('ebook-send-confirm')));
    await tester.pump();
    await settle(tester);
    expect(server.pushes.single['percentage'], 100 / 400);
    expect(cardTitle(tester), 'Ebook is now on page 100');
    await tester.pump(const Duration(seconds: 5));
  });

  testWidgets('offline: the page waits, the card says why, pull to refresh retries', (tester) async {
    await open(tester);
    server.down = true;
    await settle(tester);
    expect(cardTitle(tester), "Can't reach BookOrbit", reason: 'never checked, and offline');

    // Typing a page sends it at once; offline, it waits.
    await tester.tap(find.byKey(const Key('page')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('page-entry')), '12');
    await tester.tap(find.text('Go'));
    await settle(tester);
    expect(cardTitle(tester), 'Page 12 not sent yet');
    expect(cardDetail(tester), "Can't reach BookOrbit · sends when it's back");
    await tester.tap(find.byKey(const Key('ebook-sync-now')));
    await settle(tester);
    expect(cardTitle(tester), 'Page 12 not sent yet');
    expect(find.textContaining('saved for later'), findsOneWidget);

    server.down = false;
    await pullToRefresh(tester);
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    await settle(tester);
    expect(server.pushes.single['percentage'], 12 / 400);
    expect(cardTitle(tester), 'Ebook is now on page 12');
    await tester.pump(const Duration(seconds: 5));
  });

  testWidgets('the ebook behind with nothing queued: "Send" moves it to the paper page', (tester) async {
    app.setPage(page: 90);
    await open(tester);
    // Page 90 is sent on opening; then the ebook goes back to page 50 elsewhere.
    await settle(tester);
    expect(server.pushes.single['percentage'], 90 / 400);
    await tester.pump(const Duration(seconds: 5));
    server.readElsewhere(doc, 50 / 400);
    await pullToRefresh(tester);
    await tester.pump(const Duration(seconds: 1));
    await settle(tester);
    expect(cardTitle(tester), 'Ebook is behind, on page 50');
    await tester.tap(find.byKey(const Key('ebook-send-page')));
    await settle(tester);
    expect(server.pushes.last['percentage'], 90 / 400);
    expect(cardTitle(tester), 'Ebook is now on page 90');
    await tester.pump(const Duration(seconds: 5));
  });

  testWidgets('the bookmark hears where the ebook is; its older page is not pushed over it', (tester) async {
    app.pairDevice(id: 'bookmark-1', name: 'SyncMark');
    final link = FakeLink();
    await open(tester, link: link);
    server.readElsewhere(doc, 150 / 400);
    await settle(tester, rounds: 2);

    final connection = link.wake();
    await tester.pump();
    connection.frames$.add(statusFrame(pages: [42, 1, 1, 1], pending: 2));
    connection.frames$.add(eventsFrame([(0, 40, 100, 300), (0, 41, 400, 500)]));
    await settle(tester);

    expect(connection.written.sublist(4), [
      [2, 6, 0, 150, 0],
      [2, 6, 1, 0, 0],
      [2, 6, 2, 0, 0],
      [2, 6, 3, 0, 0],
      [2, 3, 2, 0],
    ], reason: 'after the titles: the ebook page per slot, then the Ack');
    expect(server.pushes, isEmpty, reason: 'page 42 is behind the ebook');
    expect(cardTitle(tester), 'Ebook is at page 150');
    expect(find.byKey(const Key('ebook-turn-bookmark')), findsOneWidget, reason: 'the bookmark is turned by hand');
    expect(find.byKey(const Key('ebook-follow')), findsNothing);
    expect(find.byKey(const Key('ebook-send-instead')), findsOneWidget, reason: 'also with the hardware bookmark');
  });
}
