import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../covers.dart';
import '../src/rust/api/syncmark.dart';
import '../theme.dart';
import '../widgets/book_cover.dart';
import 'book_setup_screen.dart';

/// Pick a BookOrbit book for the current slot and enter its print page count.
class BookPickerScreen extends StatefulWidget {
  const BookPickerScreen({super.key, required this.app, required this.account, this.covers});

  final SyncMarkApp app;
  final Account account;

  /// Book covers; the generated ones when null.
  final CoverLoader? covers;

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
    widget.covers?.addListener(_coversChanged);
    _load();
  }

  @override
  void dispose() {
    widget.covers?.removeListener(_coversChanged);
    super.dispose();
  }

  void _coversChanged() {
    if (mounted) setState(() {});
  }

  /// How stale a cover may be before it is checked again: an hour when the picker opens, not at
  /// all after pull to refresh.
  Duration _coverAge = const Duration(hours: 1);

  Future<void> _reload() async {
    setState(() {
      _books.clear();
      _error = null;
      _loading = true;
      _coverAge = Duration.zero;
    });
    await _load();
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
      // The whole library is known: drop covers of books that left it.
      widget.covers?.prune([for (final b in _books) b.id]);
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
          covers: widget.covers,
          loadOutline: url == null
              ? null
              : () async {
                  final outline = await fetchOutline(
                    connection: widget.account.connection(),
                    deviceId: widget.app.deviceId(),
                    downloadUrl: url,
                  );
                  // Kept to name the chapter the ebook is in.
                  final document = entry.document;
                  if (document != null) widget.app.rememberOutline(document: document, entries: outline.entries);
                  return outline;
                },
        ),
      ),
    );
    if (view != null && mounted) Navigator.pop(context, view);
  }

  @override
  Widget build(BuildContext context) {
    final books = _filtered.toList();
    final view = widget.app.view();
    final slotOf = {
      for (var i = 0; i < view.slots.length; i++)
        if (view.slots[i].document != null) view.slots[i].document!: i,
    };
    return Scaffold(
      body: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 12, 20, 0),
              child: Row(
                children: [
                  IconButton(
                    tooltip: 'Back',
                    onPressed: () => Navigator.of(context).maybePop(),
                    icon: const Icon(Icons.arrow_back_rounded),
                  ),
                  const Spacer(),
                  _Tag('For slot ${view.slot + 1}', background: Palette.surface, color: Palette.muted),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 16, 20, 0),
              child: Text('Choose a book', style: Theme.of(context).textTheme.headlineLarge),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 14, 20, 8),
              child: TextField(
                key: const Key('search'),
                decoration: InputDecoration(
                  hintText: 'Title or author',
                  prefixIcon: const Icon(Icons.search_rounded, color: Palette.muted),
                  border: OutlineInputBorder(borderRadius: BorderRadius.circular(26), borderSide: BorderSide.none),
                  enabledBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(26),
                    borderSide: BorderSide.none,
                  ),
                  focusedBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(26),
                    borderSide: const BorderSide(color: Palette.lime, width: 1.5),
                  ),
                ),
                onChanged: (q) => setState(() => _query = q),
              ),
            ),
            if (_loading)
              const Padding(padding: EdgeInsets.symmetric(horizontal: 20), child: LinearProgressIndicator()),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.all(20),
                child: Text(_error!, style: geist(14, color: Theme.of(context).colorScheme.error)),
              ),
            Expanded(
              child: RefreshIndicator(
                onRefresh: _reload,
                child: ListView.builder(
                  physics: const AlwaysScrollableScrollPhysics(),
                  padding: const EdgeInsets.fromLTRB(12, 4, 12, 24),
                  itemCount: books.length,
                  itemBuilder: (context, i) {
                    final b = books[i];
                    final document = b.document;
                    final slot = document == null ? null : slotOf[document];
                    widget.covers?.refresh(b.id, maxAge: _coverAge);
                    return Opacity(
                      opacity: document == null ? 0.5 : 1,
                      child: InkWell(
                        borderRadius: BorderRadius.circular(20),
                        onTap: document == null ? null : () => _choose(b),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 10),
                          child: Row(
                            children: [
                              BookCover(
                                title: b.title,
                                colorKey: document ?? b.title,
                                path: widget.covers?.cached(b.id),
                              ),
                              const SizedBox(width: 14),
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      b.title,
                                      style: geist(16, weight: FontWeight.w600, spacing: -0.2, height: 1.3),
                                    ),
                                    if (b.authors.isNotEmpty) ...[
                                      const SizedBox(height: 3),
                                      Text(b.authors.join(', '), style: geist(13, color: Palette.muted)),
                                    ],
                                  ],
                                ),
                              ),
                              if (slot != null)
                                _Tag('Slot ${slot + 1}', background: Palette.limeTint, color: Palette.limeText)
                              else if (document == null)
                                _Tag(
                                  b.formats.isEmpty ? "Can't sync" : '${b.formats.join(' · ').toUpperCase()} only',
                                  background: Palette.surfaceHigh,
                                  color: Palette.muted,
                                ),
                            ],
                          ),
                        ),
                      ),
                    );
                  },
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Tag extends StatelessWidget {
  const _Tag(this.text, {required this.background, required this.color});

  final String text;
  final Color background;
  final Color color;

  @override
  Widget build(BuildContext context) => Container(
    height: 28,
    padding: const EdgeInsets.symmetric(horizontal: 10),
    alignment: Alignment.center,
    decoration: BoxDecoration(color: background, borderRadius: BorderRadius.circular(14)),
    child: Text(
      text,
      style: geist(12, weight: FontWeight.w600, color: color),
    ),
  );
}
