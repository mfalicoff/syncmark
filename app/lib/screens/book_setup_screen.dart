import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../src/rust/api/syncmark.dart';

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

  Widget _number(TextEditingController c, String label, {String? helper, Key? key}) => TextField(
    key: key,
    controller: c,
    keyboardType: TextInputType.number,
    inputFormatters: [FilteringTextInputFormatter.digitsOnly],
    decoration: InputDecoration(labelText: label, helperText: helper),
  );

  Widget _chapterPicker(String label, int? value, ValueChanged<int?> onChanged, Key key) {
    final entries = _outline!.entries;
    return DropdownButtonFormField<int>(
      key: key,
      initialValue: value,
      isExpanded: true,
      decoration: InputDecoration(labelText: label),
      items: [
        for (var i = 0; i < entries.length; i++)
          DropdownMenuItem(
            value: i,
            child: Text('${'  ' * entries[i].depth}${entries[i].title}', overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: onChanged,
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      appBar: AppBar(title: Text(widget.entry.title)),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          _number(_pages, 'Pages in your paper copy', helper: 'The last numbered page', key: const Key('pages')),
          _number(_current, 'Page you are on (optional)', key: const Key('current')),
          const SizedBox(height: 24),
          Text('Line up with the ebook', style: theme.textTheme.titleMedium),
          const SizedBox(height: 4),
          Text(
            'Editions differ: forewords, notes and appendices move things around. Tell SyncMark where the '
            'story is in your paper copy, and it maps that onto the same chapters in the ebook. '
            'Leave blank to map pages proportionally.',
            style: theme.textTheme.bodySmall,
          ),
          _number(_storyFirst, 'Page where the first chapter starts', key: const Key('story-first')),
          _number(_storyLast, 'Last page of the last chapter', key: const Key('story-last')),
          const SizedBox(height: 8),
          if (_loadingOutline) const LinearProgressIndicator(),
          if (_outlineError != null)
            Text(
              'Could not read the ebook\'s chapters: $_outlineError',
              style: TextStyle(color: theme.colorScheme.error),
            ),
          if (widget.loadOutline == null) const Text('This book has no downloadable ebook to line up with.'),
          if (_outline != null) ...[
            _chapterPicker(
              'Ebook: first chapter of the story',
              _firstChapter,
              (v) => setState(() => _firstChapter = v),
              const Key('ebook-first'),
            ),
            _chapterPicker(
              'Ebook: last chapter of the story',
              _lastChapter,
              (v) => setState(() => _lastChapter = v),
              const Key('ebook-last'),
            ),
          ],
          const SizedBox(height: 24),
          FilledButton(key: const Key('save'), onPressed: _save, child: const Text('Use this book')),
          if (_error != null) ...[
            const SizedBox(height: 12),
            Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
          ],
        ],
      ),
    );
  }
}
