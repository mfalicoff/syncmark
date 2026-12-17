import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';

import 'account.dart';
import 'ble/bookmark_link.dart';
import 'covers.dart';
import 'live/live_reading.dart';
import 'screens/bookmark_screen.dart';
import 'screens/setup_screen.dart';
import 'src/rust/api/syncmark.dart';
import 'src/rust/frb_generated.dart';
import 'theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  final dir = await getApplicationSupportDirectory();
  final path = '${dir.path}/syncmark.json';
  final app = SyncMarkApp.open(path: path);
  final store = SecureAccountStore();
  final live = LiveReadingController(app: app, store: store, platform: MethodChannelLiveReading());
  // Native lock-screen code reads and writes the same state file (through the same Rust instance).
  await live.configure(path);
  runApp(SyncMarkRoot(app: app, store: store, account: await store.load(), link: UniversalBleLink(), live: live));
}

/// Background upload of lock-screen presses, started by native code in a headless engine when
/// the app is not running (Android: LiveSyncJobService). Presses are already saved; this only
/// sends them to BookOrbit with the login from secure storage.
@pragma('vm:entry-point')
Future<void> liveReadingSync() async {
  WidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannelLiveReading.channel;
  Map<String, Object?> result;
  try {
    await RustLib.init();
    final path = await channel.invokeMethod<String>('statePath');
    if (path == null) throw StateError('no state path');
    result = await syncQueued(SyncMarkApp.open(path: path), SecureAccountStore());
  } catch (e) {
    result = {'retry': true, 'error': '$e'};
  }
  await channel.invokeMethod<void>('syncDone', result);
}

class SyncMarkRoot extends StatefulWidget {
  const SyncMarkRoot({
    super.key,
    required this.app,
    required this.store,
    this.account,
    this.link = const NoBookmarkLink(),
    this.live,
    this.covers,
  });

  final SyncMarkApp app;
  final AccountStore store;
  final Account? account;

  /// Bluetooth to the SyncMark hardware (a fake in tests).
  final BookmarkLink link;

  /// The lock-screen reading controller (none in tests unless given).
  final LiveReadingController? live;

  /// Book covers (a fake in tests); fetched from BookOrbit when null.
  final CoverLoader? covers;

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
      theme: syncMarkTheme(),
      debugShowCheckedModeBanner: false,
      home: account == null
          ? SetupScreen(app: widget.app, store: widget.store, onConnected: (a) => setState(() => _account = a))
          : BookmarkScreen(
              app: widget.app,
              account: account,
              link: widget.link,
              live: widget.live,
              covers: widget.covers,
              onSignOut: () async {
                await widget.store.clear();
                setState(() => _account = null);
              },
            ),
    );
  }
}
