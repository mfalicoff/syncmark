import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated_io.dart' show ExternalLibrary;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:syncmark_app/account.dart';
import 'package:syncmark_app/main.dart';
import 'package:syncmark_app/src/rust/api/syncmark.dart';
import 'package:syncmark_app/src/rust/frb_generated.dart';

String pageShown(WidgetTester tester) => tester.widget<Text>(find.byKey(const Key('page'))).data!;

/// `flutter test` runs the build hook but does not bundle its output where flutter_rust_bridge
/// looks outside an app, so load the host library from the hook's output directly.
ExternalLibrary hostLibrary() {
  final (dir, file) = Platform.isMacOS ? ('macos', 'libsyncmark_ffi.dylib') : ('linux', 'libsyncmark_ffi.so');
  return ExternalLibrary.open('build/native_assets/$dir/$file');
}

void main() {
  setUpAll(() async => RustLib.init(externalLibrary: hostLibrary()));

  testWidgets('virtual bookmark buttons move the page through Rust', (tester) async {
    final dir = Directory.systemTemp.createTempSync('syncmark');
    final app = SyncMarkApp.open(path: '${dir.path}/state.json');
    const account = Account(serverUrl: 'http://127.0.0.1:9', username: 'u', key: 'k');

    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore(account), account: account));
    expect(find.byKey(const Key('add-book')), findsOneWidget);
    expect(pageShown(tester), '1');

    await tester.tap(find.byKey(const Key('up')));
    await tester.tap(find.byKey(const Key('up')));
    await tester.tap(find.byKey(const Key('down')));
    await tester.pump();
    expect(pageShown(tester), '2');

    await tester.tap(find.byKey(const Key('slot-2')));
    await tester.pump();
    expect(pageShown(tester), '1', reason: 'slot 3 has its own page');
    expect(app.view().slot, 2);
  });

  testWidgets('shows setup when signed out', (tester) async {
    final dir = Directory.systemTemp.createTempSync('syncmark');
    final app = SyncMarkApp.open(path: '${dir.path}/state.json');
    await tester.pumpWidget(SyncMarkRoot(app: app, store: MemoryAccountStore()));
    expect(find.byKey(const Key('connect')), findsOneWidget);
  });
}
