import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:syncmark_app/screens/book_setup_screen.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

import 'bookmark_screen_test.dart' show hostLibrary;

const doc = '0123456789abcdef0123456789abcdef';

/// Foreword, 3 chapters, notes: the story is 12.5 %..75 % of the ebook.
final outline = EbookOutline(
  entries: const [
    OutlineItem(title: 'Foreword', depth: 0, start: 0, end: 0.125),
    OutlineItem(title: 'Chapter 1', depth: 0, start: 0.125, end: 0.33),
    OutlineItem(title: 'Chapter 2', depth: 0, start: 0.33, end: 0.54),
    OutlineItem(title: 'Chapter 3', depth: 0, start: 0.54, end: 0.75),
    OutlineItem(title: 'Notes', depth: 0, start: 0.75, end: 1),
  ],
  suggestedFirst: 1,
  suggestedLast: 3,
);

/// Scrolls the field into view first: typing into an off-screen field types into the focused one.
Future<void> enter(WidgetTester tester, String key, String text) async {
  await tester.ensureVisible(find.byKey(Key(key)));
  await tester.enterText(find.byKey(Key(key)), text);
}

SyncMarkApp freshApp() => SyncMarkApp.open(path: '${Directory.systemTemp.createTempSync('syncmark').path}/s.json');

/// Pushes the setup screen from a placeholder and returns what it popped.
Future<Future<BookmarkView?> Function()> pumpSetup(
  WidgetTester tester,
  SyncMarkApp app, {
  Future<EbookOutline> Function()? loadOutline,
}) async {
  BookmarkView? result;
  // Tall enough for the whole form, so taps land on the fields and button.
  tester.view.physicalSize = const Size(800, 2000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () async => result = await Navigator.of(context).push<BookmarkView>(
            MaterialPageRoute(
              builder: (_) => BookSetupScreen(
                app: app,
                entry: const CatalogEntry(
                  id: 7,
                  title: 'Dune',
                  authors: [],
                  formats: ['epub'],
                  document: doc,
                  downloadUrl: '/d',
                ),
                loadOutline: loadOutline,
              ),
            ),
          ),
          child: const Text('open'),
        ),
      ),
    ),
  );
  return () async => result;
}

void main() {
  setUpAll(() async => RustLib.init(externalLibrary: hostLibrary()));

  testWidgets('lines the paper story up with the suggested ebook chapters', (tester) async {
    final app = freshApp();
    final result = await pumpSetup(tester, app, loadOutline: () async => outline);
    await tester.pump();
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();

    expect(find.text('Chapter 1'), findsOneWidget, reason: 'suggested first chapter pre-selected');
    expect(find.text('Chapter 3'), findsOneWidget, reason: 'suggested last chapter pre-selected');
    await enter(tester, 'pages', '320');
    await enter(tester, 'story-first', '11');
    await enter(tester, 'story-last', '250');
    await enter(tester, 'current', '251');
    await tester.ensureVisible(find.byKey(const Key('save')));
    await tester.tap(find.byKey(const Key('save')));
    await tester.pumpAndSettle();

    final view = await result();
    expect(view?.book?.storyFirstPage, 11);
    expect(view?.book?.storyLastPage, 250);
    expect(view?.page, 251);
    expect(view?.percentage, 0.75, reason: 'first page after the story = end of the ebook story');
  });

  testWidgets('rejects a half-filled story and works without one', (tester) async {
    final app = freshApp();
    final result = await pumpSetup(tester, app, loadOutline: () async => outline);
    await tester.pump();
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();

    await enter(tester, 'pages', '320');
    await enter(tester, 'story-first', '11');
    await tester.ensureVisible(find.byKey(const Key('save')));
    await tester.tap(find.byKey(const Key('save')));
    await tester.pumpAndSettle();
    expect(find.text('Enter both story pages, or neither'), findsOneWidget);

    await enter(tester, 'story-first', '');
    await tester.tap(find.byKey(const Key('save')));
    await tester.pumpAndSettle();
    final view = await result();
    expect(view?.book?.totalPages, 320);
    expect(view?.book?.storyFirstPage, isNull);
  });

  testWidgets('still works when the ebook cannot be read', (tester) async {
    final app = freshApp();
    final result = await pumpSetup(tester, app, loadOutline: () async => throw 'offline');
    await tester.pump();
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Could not read the ebook'), findsOneWidget);

    await enter(tester, 'pages', '200');
    await tester.ensureVisible(find.byKey(const Key('save')));
    await tester.tap(find.byKey(const Key('save')));
    await tester.pumpAndSettle();
    expect((await result())?.book?.totalPages, 200);
  });
}
