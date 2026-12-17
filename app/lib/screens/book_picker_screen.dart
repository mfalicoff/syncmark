import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../src/rust/api/syncmark.dart';
import 'book_setup_screen.dart';

/// Pick a BookOrbit book for the current slot and enter its print page count.
class BookPickerScreen extends StatefulWidget {
  const BookPickerScreen({super.key, required this.app, required this.account});

  final SyncMarkApp app;
  final Account account;

  @override
  State<BookPickerScreen> createState() => _BookPickerScreenState();
}

class _BookPickerScreenState extends State<BookPickerScreen> {
  final List<CatalogEntry> _books = [];
  String _query = '';
  bool _loading = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      String? cursor;
      do {
        final page = await fetchCatalog(
          connection: widget.account.connection(),
          deviceId: widget.app.deviceId(),
          cursor: cursor,
        );
        if (!mounted) return;
        setState(() => _books.addAll(page.items));
        cursor = page.nextCursor;
      } while (cursor != null);
    } catch (e) {
      if (mounted) setState(() => _error = e.toString());
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Iterable<CatalogEntry> get _filtered {
    final q = _query.toLowerCase();
    if (q.isEmpty) return _books;
    return _books.where((b) => b.title.toLowerCase().contains(q) || b.authors.any((a) => a.toLowerCase().contains(q)));
  }

  Future<void> _choose(CatalogEntry entry) async {
    final url = entry.downloadUrl;
    final view = await Navigator.of(context).push<BookmarkView>(
      MaterialPageRoute(
        builder: (_) => BookSetupScreen(
          app: widget.app,
          entry: entry,
          loadOutline: url == null
              ? null
              : () => fetchOutline(
                  connection: widget.account.connection(),
                  deviceId: widget.app.deviceId(),
                  downloadUrl: url,
                ),
        ),
      ),
    );
    if (view != null && mounted) Navigator.pop(context, view);
  }

  @override
  Widget build(BuildContext context) {
    final books = _filtered.toList();
    return Scaffold(
      appBar: AppBar(title: const Text('Choose a book')),
      body: Column(
        children: [
          Padding(
            padding: const EdgeInsets.all(16),
            child: TextField(
              decoration: const InputDecoration(prefixIcon: Icon(Icons.search), hintText: 'Title or author'),
              onChanged: (q) => setState(() => _query = q),
            ),
          ),
          if (_loading) const LinearProgressIndicator(),
          if (_error != null) Padding(padding: const EdgeInsets.all(16), child: Text(_error!)),
          Expanded(
            child: ListView.builder(
              itemCount: books.length,
              itemBuilder: (context, i) {
                final b = books[i];
                return ListTile(
                  title: Text(b.title),
                  subtitle: Text([b.authors.join(', '), b.formats.join(' · ')].where((s) => s.isNotEmpty).join('\n')),
                  enabled: b.document != null,
                  onTap: () => _choose(b),
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
