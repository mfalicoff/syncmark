import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';

import 'account.dart';
import 'screens/bookmark_screen.dart';
import 'screens/setup_screen.dart';
import 'src/rust/api/syncmark.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  final dir = await getApplicationSupportDirectory();
  final app = SyncMarkApp.open(path: '${dir.path}/syncmark.json');
  final store = SecureAccountStore();
  runApp(SyncMarkRoot(app: app, store: store, account: await store.load()));
}

class SyncMarkRoot extends StatefulWidget {
  const SyncMarkRoot({super.key, required this.app, required this.store, this.account});

  final SyncMarkApp app;
  final AccountStore store;
  final Account? account;

  @override
  State<SyncMarkRoot> createState() => _SyncMarkRootState();
}

class _SyncMarkRootState extends State<SyncMarkRoot> {
  late Account? _account = widget.account;

  @override
  Widget build(BuildContext context) {
    final account = _account;
    return MaterialApp(
      title: 'SyncMark',
      theme: ThemeData(colorSchemeSeed: Colors.teal),
      darkTheme: ThemeData(colorSchemeSeed: Colors.teal, brightness: Brightness.dark),
      home: account == null
          ? SetupScreen(app: widget.app, store: widget.store, onConnected: (a) => setState(() => _account = a))
          : BookmarkScreen(
              app: widget.app,
              account: account,
              onSignOut: () async {
                await widget.store.clear();
                setState(() => _account = null);
              },
            ),
    );
  }
}
