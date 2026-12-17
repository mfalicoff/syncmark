// Drives the real app on a simulator or emulator against a running BookOrbit:
// sign in, pick the test book, read a few pages, sync, and check BookOrbit got it.
//
// Run through e2e/app_sim.sh, which starts BookOrbit and passes these --dart-define values:
// BOOKORBIT_URL, KOSYNC_USER, KOSYNC_PASSWORD, BOOK_HASH, BOOK_BOOK_ID, BOOKORBIT_ADMIN_USER,
// BOOKORBIT_ADMIN_PASSWORD.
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

const serverUrl = String.fromEnvironment('BOOKORBIT_URL');
const kosyncUser = String.fromEnvironment('KOSYNC_USER');
const kosyncPassword = String.fromEnvironment('KOSYNC_PASSWORD');
const bookHash = String.fromEnvironment('BOOK_HASH');
const bookId = String.fromEnvironment('BOOK_BOOK_ID');
const adminUser = String.fromEnvironment('BOOKORBIT_ADMIN_USER');
const adminPassword = String.fromEnvironment('BOOKORBIT_ADMIN_PASSWORD');

const totalPages = 300;
const pagesRead = 3;

/// Pump until [finder] shows up: these steps wait on real network calls.
Future<void> waitFor(WidgetTester tester, Finder finder, {Duration timeout = const Duration(seconds: 30)}) async {
  final end = DateTime.now().add(timeout);
  while (finder.evaluate().isEmpty) {
    if (DateTime.now().isAfter(end)) fail('timed out waiting for $finder');
    await tester.pump(const Duration(milliseconds: 200));
  }
}

Future<Object?> getJson(String path, Map<String, String> headers) async {
  final client = HttpClient();
  try {
    final request = await client.getUrl(Uri.parse('$serverUrl/api/v1$path'));
    headers.forEach(request.headers.set);
    final response = await request.close();
    final body = await response.transform(utf8.decoder).join();
    expect(response.statusCode, 200, reason: 'GET $path: $body');
    return jsonDecode(body);
  } finally {
    client.close();
  }
}

/// The position BookOrbit stores for the book, read straight from its kosync API.
Future<double?> remotePercentage() async {
  final key = credentialKey(password: kosyncPassword);
  final json = await getJson('/koreader/syncs/progress/$bookHash', {
    'accept': 'application/vnd.koreader.v1+json',
    'x-auth-user': kosyncUser,
    'x-auth-key': key,
  }) as Map<String, dynamic>;
  return (json['percentage'] as num?)?.toDouble();
}

String? _adminToken;

/// Total reading time BookOrbit has recorded for the test book (admin API).
Future<int> totalReadingSeconds() async {
  _adminToken ??= await () async {
    final client = HttpClient();
    try {
      final request = await client.postUrl(Uri.parse('$serverUrl/api/v1/auth/login'));
      // A plain JSON body with a length: BookOrbit does not parse Dart's chunked default.
      final body = utf8.encode(jsonEncode({'username': adminUser, 'password': adminPassword}));
      request.headers.set('content-type', 'application/json');
      request.contentLength = body.length;
      request.add(body);
      final response = await request.close();
      final text = await response.transform(utf8.decoder).join();
      final token = (jsonDecode(text) as Map<String, dynamic>)['accessToken'] as String?;
      if (token == null) fail('admin login: HTTP ${response.statusCode} $text');
      return token;
    } finally {
      client.close();
    }
  }();
  final json = await getJson('/books/$bookId/sessions', {'authorization': 'Bearer $_adminToken'}) as Map<String, dynamic>;
  return (json['stats']['totalSeconds'] as num).toInt();
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    if (serverUrl.isEmpty) fail('run through e2e/app_sim.sh (BOOKORBIT_URL is not set)');
    // No externalLibrary: this checks the Rust library bundled into the app loads on the device.
    await RustLib.init();
  });

  testWidgets('sign in, read three pages, sync to BookOrbit', (tester) async {
    final dir = await getApplicationSupportDirectory();
    final state = File('${dir.path}/integration-test.json');
    if (state.existsSync()) state.deleteSync();
    final app = SyncMarkApp.open(path: state.path);
    final secondsBefore = await totalReadingSeconds();

    // The app's own root; no keychain (MemoryAccountStore) and no Bluetooth: the simulator has
    // no radio.
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore()));
    await tester.pumpAndSettle();

    // Sign in with the KOReader sync user.
    expect(find.text('Connect to BookOrbit'), findsOneWidget);
    await tester.enterText(find.widgetWithText(TextField, 'Server'), serverUrl);
    await tester.enterText(find.widgetWithText(TextField, 'KOReader username'), kosyncUser);
    await tester.enterText(find.widgetWithText(TextField, 'KOReader password'), kosyncPassword);
    await tester.tap(find.text('Connect'));
    await waitFor(tester, find.text('No book in this slot'));

    // Choose the test book from BookOrbit's catalog, 300 pages, starting on page 100.
    await tester.tap(find.text('No book in this slot'));
    await tester.pumpAndSettle();
    await waitFor(tester, find.text('SyncMark Test Book'));
    await tester.tap(find.text('SyncMark Test Book'));
    // The setup screen downloads the ebook to read its chapters; wait for that to finish.
    await waitFor(tester, find.byKey(const Key('pages')));
    await waitFor(tester, find.byKey(const Key('ebook-first')));
    await tester.enterText(find.byKey(const Key('pages')), '$totalPages');
    await tester.enterText(find.byKey(const Key('current')), '100');
    // No story pages: plain page ratio, so the expected position is page / total.
    await tester.ensureVisible(find.byKey(const Key('save')));
    await tester.tap(find.byKey(const Key('save')));
    await tester.pumpAndSettle();
    expect(find.text('SyncMark Test Book'), findsOneWidget);
    expect(tester.widget<Text>(find.byKey(const Key('page'))).data, '100');

    // Read: page turns in real time, more than 3 s apart so each counts as reading.
    for (var i = 0; i < pagesRead; i++) {
      await Future<void>.delayed(const Duration(seconds: 4));
      await tester.tap(find.byKey(const Key('up')));
      await tester.pump();
    }
    final page = 100 + pagesRead;
    expect(tester.widget<Text>(find.byKey(const Key('page'))).data, '$page');
    expect(app.view().pendingStats, greaterThan(0), reason: 'page turns queued as reading time');

    // Sync, and wait for the app to say it went through.
    await tester.tap(find.text('Sync'));
    await waitFor(tester, find.textContaining('Synced '));
    expect(find.text('Everything synced'), findsOneWidget);

    // BookOrbit has the new position and more reading time.
    final percentage = await remotePercentage();
    expect(percentage, isNotNull);
    expect(percentage!, closeTo(page / totalPages, 0.01));
    expect(await totalReadingSeconds(), greaterThan(secondsBefore), reason: 'BookOrbit recorded reading time');
  });
}
