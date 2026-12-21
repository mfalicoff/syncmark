// The paper book against the ebook, on a simulator or emulator against a running BookOrbit:
// a page waiting to be sent, the sync confirming where the ebook is, in sync, the ebook read
// further on another device (and catching up with it), offline, and a refused login. Takes a
// screenshot of each state (see test_driver/screenshots.dart).
//
// Needs a BookOrbit with the test book (e2e/bookorbit.sh up; it moves the book's position), and
// the --dart-define values e2e/app_sim.sh passes. With screenshots, on Android:
//
//   flutter drive --driver test_driver/screenshots.dart --target integration_test/ebook_sync_test.dart \
//     -d emulator-5554 --dart-define=BOOKORBIT_URL=... (SCREENSHOT_DIR=... for where they go)
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';
import 'package:syncmark_app/account.dart';
import 'package:syncmark_app/main.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

import 'bookorbit_test.dart' show waitFor;

const serverUrl = String.fromEnvironment('BOOKORBIT_URL');
const kosyncUser = String.fromEnvironment('KOSYNC_USER');
const kosyncPassword = String.fromEnvironment('KOSYNC_PASSWORD');
const bookHash = String.fromEnvironment('BOOK_HASH');
const totalPages = 300;

String cardTitle(WidgetTester tester) => tester.widget<Text>(find.byKey(const Key('ebook-sync-title'))).data!;

/// Another reader (KOReader on an e-reader) saves a position in BookOrbit.
Future<void> readElsewhere(double percentage) async {
  final client = HttpClient();
  try {
    final request = await client.putUrl(Uri.parse('$serverUrl/api/v1/koreader/syncs/progress'));
    final body = utf8.encode(
      jsonEncode({'document': bookHash, 'percentage': percentage, 'device': 'KOReader', 'device_id': 'kobo-e2e'}),
    );
    request.headers
      ..set('accept', 'application/vnd.koreader.v1+json')
      ..set('content-type', 'application/json')
      ..set('x-auth-user', kosyncUser)
      ..set('x-auth-key', credentialKey(password: kosyncPassword));
    request.contentLength = body.length;
    request.add(body);
    final response = await request.close();
    final text = await response.transform(utf8.decoder).join();
    expect(response.statusCode, 200, reason: 'PUT progress: $text');
  } finally {
    client.close();
  }
}

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    if (serverUrl.isEmpty) fail('pass the e2e/bookorbit.sh values (BOOKORBIT_URL is not set)');
    await RustLib.init();
  });

  testWidgets('the ebook sync states', (tester) async {
    var shots = 0;
    Future<void> shot(String name) async {
      await tester.pumpAndSettle();
      if (Platform.isAndroid && shots == 0) await binding.convertFlutterSurfaceToImage();
      shots++;
      await tester.pumpAndSettle();
      await binding.takeScreenshot('$shots-$name');
    }

    // Start with the ebook near the beginning, whatever an earlier run left.
    await readElsewhere(0.01);
    final dir = await getApplicationSupportDirectory();
    final state = File('${dir.path}/ebook-sync-test.json');
    if (state.existsSync()) state.deleteSync();
    final app = SyncMarkApp.open(path: state.path);
    final store = MemoryAccountStore();
    await tester.pumpWidget(SyncMarkRoot(app: app, store: store));
    await tester.pumpAndSettle();

    // Sign in and set up the test book on page 100.
    await tester.enterText(find.byKey(const Key('server')), serverUrl);
    await tester.enterText(find.byKey(const Key('username')), kosyncUser);
    await tester.enterText(find.byKey(const Key('password')), kosyncPassword);
    await tester.tap(find.byKey(const Key('connect')));
    await waitFor(tester, find.byKey(const Key('add-book')));
    await tester.tap(find.byKey(const Key('add-book')));
    await tester.pumpAndSettle();
    await waitFor(tester, find.text('SyncMark Test Book'));
    await tester.tap(find.text('SyncMark Test Book'));
    await waitFor(tester, find.byKey(const Key('ebook-first')));
    await tester.enterText(find.byKey(const Key('pages')), '$totalPages');
    await tester.enterText(find.byKey(const Key('current')), '100');
    await tester.ensureVisible(find.byKey(const Key('save')));
    await tester.tap(find.byKey(const Key('save')));
    await tester.pumpAndSettle();

    // Page 100 waits to be sent.
    await waitFor(tester, find.text('Page 100 not sent yet'));
    await shot('unsent');

    // Sync: the card says where the ebook is now, then settles.
    await tester.tap(find.byKey(const Key('ebook-sync-now')));
    await waitFor(tester, find.text('Ebook is now on page 100'));
    await shot('confirmed');
    await waitFor(tester, find.text('In sync with the ebook'), timeout: const Duration(seconds: 10));
    await shot('in-sync');

    // Read on in the ebook elsewhere (about page 143; the test book's mapping is not linear),
    // then pull down to check.
    await readElsewhere(143 / totalPages);
    await tester.timedDrag(find.byKey(const Key('page')), const Offset(0, 300), const Duration(milliseconds: 500));
    try {
      await waitFor(tester, find.textContaining('Ebook is at page'));
    } catch (_) {
      final v = app.view();
      fail('card "${cardTitle(tester)}", ebook ${v.ebook.state} p. ${v.ebook.page}, problem ${v.problem?.message}');
    }
    final ahead = app.view().ebook.page!;
    expect(ahead, inInclusiveRange(140, 146));
    expect(app.view().ebook.pagesApart, ahead - 100);
    await shot('ebook-ahead');

    await tester.tap(find.byKey(const Key('ebook-follow')));
    await tester.pump();
    expect(tester.widget<Text>(find.byKey(const Key('page'))).data, '$ahead');
    expect(cardTitle(tester), 'In sync with the ebook');
    await waitFor(tester, find.byType(SnackBar), timeout: const Duration(seconds: 2));
    await tester.pump(const Duration(seconds: 5));
    await shot('followed');

    // Offline: same state, an unreachable server. A typed page waits.
    final offline = Account(
      serverUrl: 'http://127.0.0.1:9',
      username: kosyncUser,
      key: credentialKey(password: kosyncPassword),
    );
    await tester.pumpWidget(const SizedBox());
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(offline), account: offline));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('page')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('page-entry')), '151');
    await tester.tap(find.text('Go'));
    await waitFor(tester, find.text("Can't reach BookOrbit · sends when it's back"));
    expect(cardTitle(tester), 'Page 151 not sent yet');
    await shot('unsent-offline');

    // A login BookOrbit refuses.
    final refused = Account(
      serverUrl: serverUrl,
      username: kosyncUser,
      key: credentialKey(password: 'wrong'),
    );
    await tester.pumpWidget(const SizedBox());
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(refused), account: refused));
    await tester.pumpAndSettle();
    await waitFor(tester, find.text('BookOrbit refused the sync'));
    await shot('failed');

    // Back online with the right login: the page goes out (furthest wins: 151 is past 143).
    final account = Account(
      serverUrl: serverUrl,
      username: kosyncUser,
      key: credentialKey(password: kosyncPassword),
    );
    await tester.pumpWidget(const SizedBox());
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account));
    await waitFor(tester, find.text('Ebook is now on page 151'));
  });
}
