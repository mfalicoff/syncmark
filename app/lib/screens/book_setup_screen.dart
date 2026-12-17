import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/syncmark.dart';
import '../theme.dart';
import '../widgets/book_cover.dart';
import '../widgets/field_tile.dart';

/// Set up a BookOrbit book for the current slot: the paper copy's page count, and where its
/// story starts and ends, lined up with the ebook's first and last chapters so different
/// editions (extra forewords, notes, appendices) still sync to the right place.
class BookSetupScreen extends StatefulWidget {
  const BookSetupScreen({super.key, required this.app, required this.entry, this.loadOutline});

  final SyncMarkApp app;
  final CatalogEntry entry;

  /// Reads the ebook's chapters; null when the ebook can't be downloaded.
  final Future<EbookOutline> Function()? loadOutline;

  @override
  State<BookSetupScreen> createState() => _BookSetupScreenState();
}

class _BookSetupScreenState extends State<BookSetupScreen> {
  final _pages = TextEditingController();
  final _current = TextEditingController();
  final _storyFirst = TextEditingController();
  final _storyLast = TextEditingController();
  EbookOutline? _outline;
  String? _outlineError;
  bool _loadingOutline = false;
  int? _firstChapter;
  int? _lastChapter;
  String? _error;

  @override
  void initState() {
    super.initState();
    final load = widget.loadOutline;
    if (load != null) {
      _loadingOutline = true;
      load()
          .then((o) {
            if (!mounted) return;
            setState(() {
              _outline = o;
              _firstChapter = o.suggestedFirst;
              _lastChapter = o.suggestedLast;
            });
          })
          .catchError((Object e) {
            if (mounted) setState(() => _outlineError = '$e');
          })
          .whenComplete(() {
            if (mounted) setState(() => _loadingOutline = false);
          });
    }
  }

  @override
  void dispose() {
    for (final c in [_pages, _current, _storyFirst, _storyLast]) {
      c.dispose();
    }
    super.dispose();
  }

  int? _int(TextEditingController c) => int.tryParse(c.text.trim());

  /// The story mapping, null if the user left it out. Throws a message if it is half filled.
  StorySetup? _story(int total) {
    final first = _int(_storyFirst);
    final last = _int(_storyLast);
    final outline = _outline;
    if (first == null && last == null) return null;
    if (first == null || last == null) throw 'Enter both story pages, or neither';
    if (first < 1 || last < first || last > total) throw 'Story pages must be between 1 and $total, start before end';
    if (outline == null || _firstChapter == null || _lastChapter == null) throw 'The ebook\'s chapters are not loaded';
    final start = outline.entries[_firstChapter!].start;
    final end = outline.entries[_lastChapter!].end;
    if (start >= end) throw 'The ebook\'s first chapter must come before its last';
    return StorySetup(paperFirst: first, paperLast: last, ebookStart: start, ebookEnd: end);
  }

  void _save() {
    final total = _int(_pages);
    if (total == null || total < 1) {
      setState(() => _error = 'Enter the number of pages in your paper copy');
      return;
    }
    try {
      var view = widget.app.assignBook(
        document: widget.entry.document!,
        title: widget.entry.title,
        totalPages: total,
        pageOffset: 0,
        story: _story(total),
      );
      final current = _int(_current);
      if (current != null && current > 0) view = widget.app.setPage(page: current);
      Navigator.pop(context, view);
    } catch (e) {
      setState(() => _error = '$e');
    }
  }

  /// Clears the story pages, so the book maps pages proportionally, and saves.
  void _skipLineUp() {
    _storyFirst.clear();
    _storyLast.clear();
    _save();
  }

  /// A number in a filled tile; [big] for the page count and current page.
  Widget _number(TextEditingController c, String label, {Key? key, bool big = false, String? hint}) => FieldTile(
    label: label,
    color: big ? Palette.surface : Palette.surfaceHigh,
    radius: big ? 20 : 16,
    child: TextField(
      key: key,
      controller: c,
      keyboardType: TextInputType.number,
      inputFormatters: [FilteringTextInputFormatter.digitsOnly],
      onChanged: (_) => setState(() {}),
      style: geist(big ? 26 : 17, weight: FontWeight.w600, spacing: big ? -0.5 : 0),
      decoration: FieldTile.bare(hint: hint),
    ),
  );

  Widget _chapterPicker(String label, int? value, ValueChanged<int?> onChanged, Key key) {
    final entries = _outline!.entries;
    return FieldTile(
      label: label,
      color: Palette.surfaceHigh,
      radius: 16,
      child: DropdownButtonFormField<int>(
        key: key,
        initialValue: value,
        isExpanded: true,
        isDense: true,
        dropdownColor: Palette.surfaceHigh,
        borderRadius: BorderRadius.circular(16),
        style: geist(16, weight: FontWeight.w600, color: Palette.text),
        decoration: FieldTile.bare(),
        items: [
          for (var i = 0; i < entries.length; i++)
            DropdownMenuItem(
              value: i,
              child: Text('${'  ' * entries[i].depth}${entries[i].title}', overflow: TextOverflow.ellipsis),
            ),
        ],
        onChanged: onChanged,
      ),
    );
  }

  /// A track with the [start]-[end] share filled: where the story sits in one edition.
  Widget _storyBar(String label, double? start, double? end, Color color) => Row(
    children: [
      SizedBox(
        width: 44,
        child: Text(
          label,
          style: geist(11, weight: FontWeight.w600, color: Palette.muted),
        ),
      ),
      Expanded(
        child: LayoutBuilder(
          builder: (context, c) {
            final s = (start ?? 0).clamp(0.0, 1.0);
            final e = (end ?? 0).clamp(s, 1.0);
            return Container(
              height: 10,
              decoration: BoxDecoration(color: Palette.surfaceHighest, borderRadius: BorderRadius.circular(5)),
              child: start == null || end == null
                  ? null
                  : Stack(
                      children: [
                        Positioned(
                          left: c.maxWidth * s,
                          width: c.maxWidth * (e - s),
                          top: 0,
                          bottom: 0,
                          child: DecoratedBox(
                            decoration: BoxDecoration(color: color, borderRadius: BorderRadius.circular(5)),
                          ),
                        ),
                      ],
                    ),
            );
          },
        ),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final slot = widget.app.view().slot + 1;
    final total = _int(_pages);
    final first = _int(_storyFirst);
    final last = _int(_storyLast);
    final outline = _outline;
    final paperBar = total != null && total > 0 && first != null && last != null && last >= first;
    final ebookBar = outline != null && _firstChapter != null && _lastChapter != null;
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
                  Container(
                    height: 32,
                    padding: const EdgeInsets.symmetric(horizontal: 12),
                    alignment: Alignment.center,
                    decoration: BoxDecoration(color: Palette.surface, borderRadius: BorderRadius.circular(16)),
                    child: Text(
                      'Slot $slot',
                      style: geist(13, weight: FontWeight.w500, color: Palette.muted),
                    ),
                  ),
                ],
              ),
            ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(20, 18, 20, 20),
                children: [
                  Row(
                    children: [
                      BookCover(title: widget.entry.title, colorKey: widget.entry.document ?? widget.entry.title),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              widget.entry.title,
                              style: geist(24, weight: FontWeight.w600, spacing: -0.7, height: 1.15),
                            ),
                            if (widget.entry.authors.isNotEmpty) ...[
                              const SizedBox(height: 4),
                              Text(widget.entry.authors.join(', '), style: geist(13, color: Palette.muted)),
                            ],
                          ],
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 18),
                  Row(
                    children: [
                      Expanded(child: _number(_pages, 'Pages on paper', key: const Key('pages'), big: true)),
                      const SizedBox(width: 8),
                      Expanded(
                        child: _number(_current, "You're on page", key: const Key('current'), big: true, hint: '1'),
                      ),
                    ],
                  ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(4, 8, 4, 0),
                    child: Text('Pages on paper: the last numbered page.', style: geist(12, color: Palette.muted)),
                  ),
                  const SizedBox(height: 18),
                  Container(
                    padding: const EdgeInsets.all(18),
                    decoration: BoxDecoration(color: Palette.surface, borderRadius: BorderRadius.circular(24)),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Row(
                          children: [
                            Expanded(child: Text('Line up with the ebook', style: theme.textTheme.titleMedium)),
                            Container(
                              height: 24,
                              padding: const EdgeInsets.symmetric(horizontal: 10),
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: Palette.orangeTint,
                                borderRadius: BorderRadius.circular(12),
                              ),
                              child: Text(
                                'Optional',
                                style: geist(11, weight: FontWeight.w600, color: Palette.orangeText),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 8),
                        Text(
                          'Editions differ: forewords, notes and appendices move things around. Mark where the story '
                          'runs in your copy and in the ebook, and pages land in the right chapter. Leave blank to map '
                          'pages proportionally.',
                          style: geist(13, color: Palette.muted, height: 1.45),
                        ),
                        const SizedBox(height: 14),
                        _storyBar(
                          'Paper',
                          paperBar ? (first - 1) / total : null,
                          paperBar ? last / total : null,
                          Palette.lime,
                        ),
                        const SizedBox(height: 8),
                        _storyBar(
                          'Ebook',
                          ebookBar ? outline.entries[_firstChapter!].start : null,
                          ebookBar ? outline.entries[_lastChapter!].end : null,
                          Palette.violet,
                        ),
                        const SizedBox(height: 14),
                        Row(
                          children: [
                            Expanded(child: _number(_storyFirst, 'Story starts, page', key: const Key('story-first'))),
                            const SizedBox(width: 8),
                            Expanded(child: _number(_storyLast, 'Story ends, page', key: const Key('story-last'))),
                          ],
                        ),
                        if (_loadingOutline) ...[const SizedBox(height: 14), const LinearProgressIndicator()],
                        if (_outlineError != null) ...[
                          const SizedBox(height: 12),
                          Text(
                            'Could not read the ebook\'s chapters: $_outlineError',
                            style: geist(13, color: theme.colorScheme.error),
                          ),
                        ],
                        if (widget.loadOutline == null) ...[
                          const SizedBox(height: 12),
                          Text(
                            'This book has no downloadable ebook to line up with.',
                            style: geist(13, color: Palette.muted),
                          ),
                        ],
                        if (outline != null) ...[
                          const SizedBox(height: 8),
                          _chapterPicker(
                            'Ebook: first chapter of the story',
                            _firstChapter,
                            (v) => setState(() => _firstChapter = v),
                            const Key('ebook-first'),
                          ),
                          const SizedBox(height: 8),
                          _chapterPicker(
                            'Ebook: last chapter of the story',
                            _lastChapter,
                            (v) => setState(() => _lastChapter = v),
                            const Key('ebook-last'),
                          ),
                          const SizedBox(height: 10),
                          Row(
                            children: [
                              const Icon(Icons.check_rounded, size: 14, color: Palette.limeText),
                              const SizedBox(width: 6),
                              Text(
                                "Chapters picked from the ebook's contents",
                                style: geist(12, weight: FontWeight.w500, color: Palette.limeText),
                              ),
                            ],
                          ),
                        ],
                      ],
                    ),
                  ),
                  if (_error != null) ...[
                    const SizedBox(height: 14),
                    Text(
                      _error!,
                      key: const Key('setup-error'),
                      style: geist(14, color: theme.colorScheme.error),
                    ),
                  ],
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 8, 20, 16),
              child: Row(
                children: [
                  SizedBox(
                    height: 60,
                    child: OutlinedButton(
                      key: const Key('skip-line-up'),
                      onPressed: _skipLineUp,
                      style: OutlinedButton.styleFrom(
                        minimumSize: const Size(0, 60),
                        padding: const EdgeInsets.symmetric(horizontal: 22),
                      ),
                      child: const Text('Skip'),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: FilledButton(key: const Key('save'), onPressed: _save, child: Text('Add to slot $slot')),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
