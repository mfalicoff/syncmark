import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../ble/bookmark_link.dart';
import '../src/rust/api/syncmark.dart';

/// Find a SyncMark in pairing mode and bond with it. Pops with the new [BookmarkView] on success.
class PairScreen extends StatefulWidget {
  const PairScreen({super.key, required this.app, required this.link});

  final SyncMarkApp app;
  final BookmarkLink link;

  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  final Map<String, FoundBookmark> _found = {};
  StreamSubscription<FoundBookmark>? _scan;
  String? _pairing;
  String? _error;

  @override
  void initState() {
    super.initState();
    _startScan();
  }

  Future<void> _startScan() async {
    setState(() => _error = null);
    try {
      await widget.link.ensurePermissions();
    } catch (e) {
      if (mounted) setState(() => _error = 'Bluetooth permission is needed: $e');
      return;
    }
    if (!mounted) return;
    unawaited(_scan?.cancel());
    _scan = widget.link.scan().listen(
      (b) => setState(() => _found[b.id] = b),
      onError: (Object e) => setState(() => _error = '$e'),
    );
  }

  Future<void> _pair(FoundBookmark bookmark) async {
    unawaited(_scan?.cancel());
    _scan = null;
    setState(() {
      _pairing = bookmark.id;
      _error = null;
    });
    try {
      await widget.link.pair(bookmark.id);
      final view = widget.app.pairDevice(id: bookmark.id, name: bookmark.name);
      if (mounted) Navigator.of(context).pop(view);
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _pairing = null;
        _error = 'Pairing failed: $e';
      });
      _startScan();
    }
  }

  @override
  void dispose() {
    _scan?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final pairing = _pairing;
    return Scaffold(
      appBar: AppBar(title: const Text('Pair a SyncMark')),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(20, 8, 20, 24),
        children: [
          Text('1. On the bookmark, hold + and − together for 5 seconds.', style: theme.textTheme.bodyLarge),
          const SizedBox(height: 4),
          Text('2. Tap it below when it appears.', style: theme.textTheme.bodyLarge),
          const SizedBox(height: 4),
          Text(
            '3. When your phone asks for a code, type the 6 digits shown on the bookmark.',
            style: theme.textTheme.bodyLarge,
          ),
          const SizedBox(height: 16),
          if (_error != null)
            Card(
              color: theme.colorScheme.errorContainer,
              child: ListTile(key: const Key('pair-error'), title: Text(_error!)),
            ),
          if (pairing != null)
            const ListTile(
              key: Key('pairing'),
              leading: CircularProgressIndicator(),
              title: Text('Pairing…'),
              subtitle: Text('Type the code shown on the bookmark when asked'),
            )
          else if (_found.isEmpty)
            const ListTile(leading: CircularProgressIndicator(), title: Text('Looking for bookmarks in pairing mode…'))
          else
            for (final b in _found.values)
              ListTile(
                key: Key('found-${b.id}'),
                leading: const Icon(Icons.bookmark),
                title: Text(b.name),
                subtitle: Text(b.id),
                trailing: const Icon(Icons.chevron_right),
                onTap: () => _pair(b),
              ),
        ],
      ),
    );
  }
}
