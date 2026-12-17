import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:syncmark_app/account.dart';
import 'package:syncmark_app/covers.dart';
import 'package:syncmark_app/main.dart';
import 'package:syncmark_app/screens/book_setup_screen.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

import 'book_setup_test.dart' show doc, enter, freshApp, outline;
import 'bookmark_screen_test.dart' show hostLibrary;

/// Covers from a map instead of BookOrbit; records what was asked.
class FakeCovers extends CoverLoader {
  FakeCovers([Map<int, String>? paths]) : paths = paths ?? {};

  final Map<int, String> paths;
  final List<int> refreshed = [];
  final List<List<int>> pruned = [];

  @override
  String? cached(int? bookId) => bookId == null ? null : paths[bookId];

  @override
  void refresh(int? bookId, {Duration maxAge = const Duration(days: 1)}) {
    if (bookId != null) refreshed.add(bookId);
  }

  @override
  void prune(List<int> library) => pruned.add(library);

  /// A cover arrives in the background.
  void arrive(int bookId, String path) {
    paths[bookId] = path;
    notifyListeners();
  }
}

/// Story on pages 11-250 of 320 = Chapter 1 to Chapter 3 of [outline] (12.5 %..75 %).
const story = StorySetup(paperFirst: 11, paperLast: 250, ebookStart: 0.125, ebookEnd: 0.75);

/// A book in slot 1 on page 131 (turned to with two presses), its page queued as progress.
SyncMarkApp appWithBook({String? downloadUrl = '/d', StorySetup? withStory = story}) {
  final app = freshApp();
  app.assignBook(
    document: doc,
    title: 'Dune',
    totalPages: 320,
    pageOffset: 0,
    story: withStory,
    downloadUrl: downloadUrl,
    bookId: downloadUrl == null ? null : 7,
  );
  app.setPage(page: 129);
  app.press(button: Button.up);
  app.press(button: Button.up);
  return app;
}

/// Pushes the edit screen from a placeholder and returns what it popped.
Future<Future<BookmarkView?> Function()> pumpEdit(
  WidgetTester tester,
  SyncMarkApp app, {
  Future<EbookOutline> Function(String url)? loadOutlineFrom,
  Future<CatalogEntry?> Function()? findEbook,
  CoverLoader? covers,
}) async {
  BookmarkView? result;
  tester.view.physicalSize = const Size(800, 2600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () async => result = await Navigator.of(context).push<BookmarkView>(
            MaterialPageRoute(
              builder: (_) => BookSetupScreen.edit(
                app: app,
                settings: app.bookSettings()!,
                loadOutlineFrom: loadOutlineFrom,
                findEbook: findEbook,
                covers: covers,
              ),
            ),
          ),
          child: const Text('open'),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
  return () async => result;
}

String fieldText(WidgetTester tester, String key) => tester.widget<TextField>(find.byKey(Key(key))).controller!.text;

Future<void> pickFrom(WidgetTester tester, String dropdown, String item) async {
  await tester.ensureVisible(find.byKey(Key(dropdown)));
  await tester.tap(find.byKey(Key(dropdown)));
  await tester.pumpAndSettle();
  await tester.tap(find.text(item).last);
  await tester.pumpAndSettle();
}

Future<void> tapKey(WidgetTester tester, String key) async {
  await tester.ensureVisible(find.byKey(Key(key)));
  await tester.tap(find.byKey(Key(key)));
  await tester.pumpAndSettle();
}

void main() {
  setUpAll(() async => RustLib.init(externalLibrary: hostLibrary()));

  testWidgets('edit mode is prefilled from the saved book and its ebook chapters', (tester) async {
    final app = appWithBook();
    String? asked;
    await pumpEdit(
      tester,
      app,
      loadOutlineFrom: (url) async {
        asked = url;
        return outline;
      },
    );
    expect(asked, '/d', reason: 'the outline comes from the download URL kept with the book');
    expect(find.text('Adjust sync · slot 1'), findsOneWidget);
    expect(fieldText(tester, 'pages'), '320');
    expect(fieldText(tester, 'story-first'), '11');
    expect(fieldText(tester, 'story-last'), '250');
    expect(find.byKey(const Key('current')), findsNothing, reason: 'the page is kept, not re-entered');
    expect(find.text('Chapter 1'), findsOneWidget, reason: 'first chapter matched from the saved mapping');
    expect(find.text('Chapter 3'), findsOneWidget, reason: 'last chapter matched from the saved mapping');
    // A checkpoint for the current page, in the chapter the mapping puts it in (43.75 %).
    expect(fieldText(tester, 'checkpoint-page'), '131');
    expect(find.text('Chapter 2'), findsOneWidget);
    expect(find.byKey(const Key('no-ebook-link')), findsNothing);
  });

  testWidgets('adds and removes checkpoints, with errors inline', (tester) async {
    final app = appWithBook();
    await pumpEdit(tester, app, loadOutlineFrom: (_) async => outline);

    await pickFrom(tester, 'checkpoint-chapter', 'Chapter 3');
    await tapKey(tester, 'add-checkpoint');
    expect(find.text('Page 131 · start of Chapter 3'), findsOneWidget);
    expect(find.byKey(const Key('checkpoint-error')), findsNothing);

    // Outside the story: rejected by the same rules the core uses.
    await enter(tester, 'checkpoint-page', '300');
    await pumpAndPick(tester, 'Chapter 2');
    await tapKey(tester, 'add-checkpoint');
    expect(tester.widget<Text>(find.byKey(const Key('checkpoint-error'))).data, contains('page from 12 to 250'));
    // Later in paper but earlier in the ebook than page 131's checkpoint.
    await enter(tester, 'checkpoint-page', '200');
    await pumpAndPick(tester, 'Chapter 2');
    await tapKey(tester, 'add-checkpoint');
    expect(tester.widget<Text>(find.byKey(const Key('checkpoint-error'))).data, contains('same order'));

    await tapKey(tester, 'remove-checkpoint-131');
    expect(find.text('Page 131 · start of Chapter 3'), findsNothing);
    expect(app.bookSettings()!.checkpoints, isEmpty, reason: 'nothing is saved before Save');
  });

  testWidgets('saving keeps the page and reading time and queues the corrected position', (tester) async {
    final app = appWithBook();
    final before = app.view();
    expect((before.page, before.pendingProgress), (131, 1));
    final result = await pumpEdit(tester, app, loadOutlineFrom: (_) async => outline);

    await pickFrom(tester, 'checkpoint-chapter', 'Chapter 3');
    await tapKey(tester, 'add-checkpoint');
    await tapKey(tester, 'save');

    final view = await result();
    expect(view, isNotNull);
    expect(
      (view!.page, view.pendingStats, view.pendingReadingSeconds, view.pendingProgress),
      (131, before.pendingStats, before.pendingReadingSeconds, 1),
    );
    expect(view.percentage, 0.54, reason: 'page 131 is now the start of Chapter 3');
    expect(view.book!.checkpoints, 1);
    final settings = app.bookSettings()!;
    expect(settings.checkpoints.single.paperPage, 131);
    expect(settings.story, story);
    expect(settings.downloadUrl, '/d');
  });

  testWidgets('a book saved without its ebook link: percentages, or find the ebook again', (tester) async {
    final app = appWithBook(downloadUrl: null);
    String? asked;
    final result = await pumpEdit(
      tester,
      app,
      loadOutlineFrom: (url) async {
        asked = url;
        return outline;
      },
      findEbook: () async => const CatalogEntry(
        id: 9,
        title: 'Dune',
        authors: [],
        formats: ['epub'],
        document: doc,
        downloadUrl: '/found',
      ),
    );
    expect(asked, isNull);
    expect(find.byKey(const Key('no-ebook-link')), findsOneWidget);
    expect(find.textContaining('kept from before: 12.5 % to 75.0 %'), findsOneWidget);

    // Without chapter names, a checkpoint is a percentage of the ebook.
    await enter(tester, 'checkpoint-page', '100');
    await enter(tester, 'checkpoint-percent', '30');
    await tapKey(tester, 'add-checkpoint');
    expect(find.text('Page 100 · 30.0 % into the ebook'), findsOneWidget);

    await tapKey(tester, 'find-ebook');
    expect(asked, '/found');
    expect(find.byKey(const Key('no-ebook-link')), findsNothing);
    expect(
      tester.widget<DropdownButton<int>>(find.byKey(const Key('ebook-first'))).value,
      1,
      reason: 'the saved story still matches Chapter 1',
    );

    await tapKey(tester, 'save');
    final view = await result();
    expect(view!.page, 131);
    final settings = app.bookSettings()!;
    expect((settings.downloadUrl, settings.bookId), ('/found', 9));
    expect(settings.checkpoints.single.ebook, 0.3);
  });

  testWidgets('the bookmark screen opens Adjust sync from the book and shows covers', (tester) async {
    final app = appWithBook();
    final cover = File('${Directory.systemTemp.createTempSync('cover').path}/7-1.png')
      ..writeAsBytesSync(const [0x89, 0x50, 0x4e, 0x47]);
    final covers = FakeCovers();
    const account = Account(serverUrl: 'http://127.0.0.1:9', username: 'u', key: 'k');
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account, covers: covers),
    );
    await tester.pump();

    // No cover cached yet: the generated one, and the slot's cover is checked in the background.
    expect(covers.refreshed, contains(7));
    expect(
      find.descendant(of: find.byKey(const Key('book-cover')), matching: find.byKey(const Key('generated-cover'))),
      findsOneWidget,
    );
    expect(find.byKey(const Key('slot-cover-0')), findsNothing);
    expect(tester.widget<Text>(find.byKey(const Key('book-subtitle'))).data, '320 pages · lined up with the ebook');

    // It arrives: shown in the header and the slot strip.
    covers.arrive(7, cover.path);
    await tester.pump();
    expect(
      find.descendant(of: find.byKey(const Key('book-cover')), matching: find.byKey(const Key('cover-image'))),
      findsOneWidget,
    );
    expect(find.byKey(const Key('slot-cover-0')), findsOneWidget);

    await tester.tap(find.byKey(const Key('adjust-sync')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Adjust sync · slot 1'), findsOneWidget);
    expect(find.byKey(const Key('cover-image')), findsOneWidget, reason: 'the edit screen shows the cover too');
    Navigator.of(tester.element(find.text('Adjust sync · slot 1'))).pop();
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));

    // The book header opens it too.
    await tester.tap(find.byKey(const Key('book-header')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Adjust sync · slot 1'), findsOneWidget);
  });
}

/// Re-pick the checkpoint chapter after the page changed (the suggestion follows the page).
Future<void> pumpAndPick(WidgetTester tester, String chapter) async {
  await tester.pumpAndSettle();
  await pickFrom(tester, 'checkpoint-chapter', chapter);
}
