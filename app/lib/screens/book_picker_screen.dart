import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../src/rust/api/syncmark.dart';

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
    final result = await showDialog<(int, int?)>(
      context: context,
      builder: (context) => _PagesDialog(title: entry.title),
    );
    if (result == null || !mounted) return;
    try {
      var view = widget.app.assignBook(
        document: entry.document!,
        title: entry.title,
        totalPages: result.$1,
        pageOffset: 0,
      );
      final startPage = result.$2;
      if (startPage != null && startPage > 0) view = widget.app.setPage(page: startPage);
      if (mounted) Navigator.pop(context, view);
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
    }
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

/// Asks for the paper copy's page count and, optionally, the current page. It owns its text
/// controllers so they live until the dialog has finished closing.
class _PagesDialog extends StatefulWidget {
  const _PagesDialog({required this.title});

  final String title;

  @override
  State<_PagesDialog> createState() => _PagesDialogState();
}

class _PagesDialogState extends State<_PagesDialog> {
  final _pages = TextEditingController();
  final _current = TextEditingController();

  @override
  void dispose() {
    _pages.dispose();
    _current.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          TextField(
            controller: _pages,
            autofocus: true,
            keyboardType: TextInputType.number,
            decoration: const InputDecoration(
              labelText: 'Pages in your paper copy',
              helperText: 'The last numbered page',
            ),
          ),
          TextField(
            controller: _current,
            keyboardType: TextInputType.number,
            decoration: const InputDecoration(labelText: 'Page you are on (optional)'),
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          onPressed: () {
            final total = int.tryParse(_pages.text);
            if (total == null || total < 1) return;
            Navigator.pop(context, (total, int.tryParse(_current.text)));
          },
          child: const Text('Use this book'),
        ),
      ],
    );
  }
}
