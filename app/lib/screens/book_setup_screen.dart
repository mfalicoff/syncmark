import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../covers.dart';
import '../src/rust/api/syncmark.dart';
import '../theme.dart';
import '../widgets/book_cover.dart';
import '../widgets/field_tile.dart';

/// Set up a BookOrbit book for the current slot: the paper copy's page count, and where its
/// story starts and ends, lined up with the ebook's first and last chapters so different
/// editions (extra forewords, notes, appendices) still sync to the right place.
///
/// [BookSetupScreen.edit] reopens it for the book already in the slot ("Adjust sync"), with
/// checkpoints to correct drift in the middle of the book: "page 187 is where chapter 12
/// starts". Saving keeps the page and reading history and queues the corrected position.
class BookSetupScreen extends StatefulWidget {
  const BookSetupScreen({super.key, required this.app, required CatalogEntry this.entry, this.loadOutline, this.covers})
    : settings = null,
      loadOutlineFrom = null,
      findEbook = null;

  const BookSetupScreen.edit({
    super.key,
    required this.app,
    required BookSettings this.settings,
    this.loadOutlineFrom,
    this.findEbook,
    this.covers,
  }) : entry = null,
       loadOutline = null;

  final SyncMarkApp app;

  /// The book being added (add mode).
  final CatalogEntry? entry;

  /// Reads the ebook's chapters (add mode); null when the ebook can't be downloaded.
  final Future<EbookOutline> Function()? loadOutline;

  /// The book in the slot (edit mode).
  final BookSettings? settings;

  /// Reads the ebook's chapters from its download URL (edit mode).
  final Future<EbookOutline> Function(String downloadUrl)? loadOutlineFrom;

  /// Finds the book in the BookOrbit library again, for books added before SyncMark kept their
  /// download link (edit mode). Null result: not found.
  final Future<CatalogEntry?> Function()? findEbook;

  final CoverLoader? covers;

  @override
  State<BookSetupScreen> createState() => _BookSetupScreenState();
}

class _BookSetupScreenState extends State<BookSetupScreen> {
  final _pages = TextEditingController();
  final _current = TextEditingController();
  final _storyFirst = TextEditingController();
  final _storyLast = TextEditingController();
  final _checkpointPage = TextEditingController();
  final _checkpointPercent = TextEditingController();
  EbookOutline? _outline;
  String? _outlineError;
  bool _loadingOutline = false;
  int? _firstChapter;
  int? _lastChapter;

  /// The ebook's story extent kept from the saved mapping, when no chapter is picked for it.
  double? _ebookStart;
  double? _ebookEnd;
  String? _error;

  // Edit mode.
  List<Checkpoint> _checkpoints = [];
  String? _downloadUrl;
  int? _bookId;
  int? _checkpointChapter;
  bool _checkpointChapterPicked = false;
  String? _checkpointError;
  bool _finding = false;
  String? _findMessage;

  bool get _editing => widget.settings != null;

  /// Whether pages follow the ebook's text: the book already maps by it, or its EPUB was just
  /// read (a PDF or audiobook is not, and keeps the proportional wording).
  bool get _byText => (widget.settings?.textLayout ?? false) || _outline != null;
  String get _title => widget.settings?.title ?? widget.entry!.title;
  String get _document => widget.settings?.document ?? widget.entry!.document!;
  int? get _coverId => widget.settings?.bookId ?? _bookId ?? widget.entry?.id;

  @override
  void initState() {
    super.initState();
    final settings = widget.settings;
    if (settings != null) {
      _pages.text = '${settings.totalPages}';
      final story = settings.story;
      if (story != null) {
        _storyFirst.text = '${story.paperFirst}';
        _storyLast.text = '${story.paperLast}';
        _ebookStart = story.ebookStart;
        _ebookEnd = story.ebookEnd;
      }
      _checkpoints = [...settings.checkpoints];
      _downloadUrl = settings.downloadUrl;
      _bookId = settings.bookId;
      _checkpointPage.text = '${widget.app.view().page}';
      final url = _downloadUrl;
      final load = widget.loadOutlineFrom;
      if (url != null && load != null) _load(() => load(url));
      _suggestCheckpointChapter();
    } else {
      final load = widget.loadOutline;
      if (load != null) _load(load);
    }
    widget.covers?.addListener(_coversChanged);
    widget.covers?.refresh(_coverId);
  }

  void _coversChanged() {
    if (mounted) setState(() {});
  }

  void _load(Future<EbookOutline> Function() load) {
    _loadingOutline = true;
    _outlineError = null;
    load()
        .then((o) {
          if (!mounted) return;
          setState(() => _outlineLoaded(o));
        })
        .catchError((Object e) {
          if (mounted) setState(() => _outlineError = '$e');
        })
        .whenComplete(() {
          if (mounted) setState(() => _loadingOutline = false);
        });
  }

  void _outlineLoaded(EbookOutline o) {
    _outline = o;
    final start = _ebookStart;
    final end = _ebookEnd;
    if (start == null || end == null) {
      _firstChapter = o.suggestedFirst;
      _lastChapter = o.suggestedLast;
    } else {
      // The chapters the saved mapping was made from, if they still match the ebook.
      _firstChapter = _indexWhere(o, (e) => _same(e.start, start));
      _lastChapter = _indexWhere(o, (e) => _same(e.end, end));
    }
    _suggestCheckpointChapter();
  }

  static bool _same(double a, double b) => (a - b).abs() < 1e-9;

  static int? _indexWhere(EbookOutline o, bool Function(OutlineItem) test) {
    final i = o.entries.indexWhere(test);
    return i < 0 ? null : i;
  }

  @override
  void dispose() {
    widget.covers?.removeListener(_coversChanged);
    for (final c in [_pages, _current, _storyFirst, _storyLast, _checkpointPage, _checkpointPercent]) {
      c.dispose();
    }
    super.dispose();
  }

  int? _int(TextEditingController c) => int.tryParse(c.text.trim());

  /// The story mapping, null if the user left it out. Throws a message if it is half filled.
  StorySetup? _story(int total) {
    final first = _int(_storyFirst);
    final last = _int(_storyLast);
    if (first == null && last == null) return null;
    if (first == null || last == null) throw 'Enter both story pages, or neither';
    if (first < 1 || last < first || last > total) throw 'Story pages must be between 1 and $total, start before end';
    final (start, end) = _ebookStory();
    if (start == null || end == null) throw 'The ebook\'s chapters are not loaded';
    if (start >= end) throw 'The ebook\'s first chapter must come before its last';
    return StorySetup(paperFirst: first, paperLast: last, ebookStart: start, ebookEnd: end);
  }

  /// Where the story starts and ends in the ebook: the picked chapters, else the saved values.
  (double?, double?) _ebookStory() {
    final outline = _outline;
    final first = _firstChapter;
    final last = _lastChapter;
    return (
      outline != null && first != null ? outline.entries[first].start : _ebookStart,
      outline != null && last != null ? outline.entries[last].end : _ebookEnd,
    );
  }

  void _save() {
    final total = _int(_pages);
    if (total == null || total < 1) {
      setState(() => _error = 'Enter the number of pages in your paper copy');
      return;
    }
    try {
      final BookmarkView view;
      final settings = widget.settings;
      if (settings != null) {
        view = widget.app.updateBookSettings(
          totalPages: total,
          pageOffset: settings.pageOffset,
          story: _story(total),
          checkpoints: _checkpoints,
          downloadUrl: _downloadUrl,
          bookId: _bookId,
        );
      } else {
        final entry = widget.entry!;
        var added = widget.app.assignBook(
          document: _document,
          title: entry.title,
          totalPages: total,
          pageOffset: 0,
          story: _story(total),
          downloadUrl: entry.downloadUrl,
          bookId: entry.id,
        );
        final current = _int(_current);
        if (current != null && current > 0) added = widget.app.setPage(page: current);
        view = added;
      }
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

  // --- Checkpoints (edit mode) -----------------------------------------------------------------

  /// Where [page] lands in the ebook with the settings on screen; null while they are invalid.
  double? _preview(int page, List<Checkpoint> checkpoints) {
    final total = _int(_pages);
    if (total == null || total < 1) return null;
    try {
      return previewPercentage(
        totalPages: total,
        pageOffset: widget.settings?.pageOffset ?? 0,
        story: _story(total),
        checkpoints: checkpoints,
        page: page,
        downloadUrl: _downloadUrl ?? widget.entry?.downloadUrl,
      );
    } catch (_) {
      return null;
    }
  }

  /// Pre-selects the chapter the current mapping puts the checkpoint's page in, until the reader
  /// picks one.
  void _suggestCheckpointChapter() {
    final outline = _outline;
    final page = _int(_checkpointPage);
    if (outline == null || page == null || _checkpointChapterPicked) return;
    final at = _preview(page, _checkpoints);
    if (at == null) return;
    int? found;
    for (var i = 0; i < outline.entries.length; i++) {
      if (outline.entries[i].start <= at + 1e-12) found = i;
    }
    _checkpointChapter = found;
  }

  void _addCheckpoint() {
    final page = _int(_checkpointPage);
    final outline = _outline;
    double? ebook;
    if (outline != null) {
      final chapter = _checkpointChapter;
      if (chapter != null) ebook = outline.entries[chapter].start;
    } else {
      final percent = double.tryParse(_checkpointPercent.text.trim().replaceAll(',', '.'));
      if (percent != null) ebook = percent / 100;
    }
    if (page == null || page < 1) {
      setState(() => _checkpointError = 'Enter the page where it starts in your copy');
      return;
    }
    if (ebook == null) {
      setState(
        () =>
            _checkpointError = outline != null ? 'Pick the chapter it starts' : 'Enter where it is in the ebook, in %',
      );
      return;
    }
    final total = _int(_pages);
    if (total == null || total < 1) {
      setState(() => _checkpointError = 'Enter the number of pages in your paper copy first');
      return;
    }
    final next = [..._checkpoints.where((c) => c.paperPage != page), Checkpoint(paperPage: page, ebook: ebook)]
      ..sort((a, b) => a.paperPage.compareTo(b.paperPage));
    if (_checkpoints.any((c) => c.paperPage == page)) {
      setState(() => _checkpointError = 'There is already a checkpoint on page $page');
      return;
    }
    try {
      previewPercentage(
        totalPages: total,
        pageOffset: widget.settings!.pageOffset,
        story: _story(total),
        checkpoints: next,
        page: page,
        downloadUrl: _downloadUrl ?? widget.entry?.downloadUrl,
      );
    } catch (e) {
      setState(() => _checkpointError = '$e');
      return;
    }
    setState(() {
      _checkpoints = next;
      _checkpointError = null;
      _checkpointPercent.clear();
      _checkpointChapterPicked = false;
    });
  }

  void _removeCheckpoint(Checkpoint c) => setState(() {
    _checkpoints = _checkpoints.where((x) => x.paperPage != c.paperPage).toList();
    _checkpointChapterPicked = false;
    _suggestCheckpointChapter();
  });

  String _checkpointLabel(Checkpoint c) {
    final outline = _outline;
    final entry = outline?.entries.where((e) => _same(e.start, c.ebook)).firstOrNull;
    final where = entry != null ? 'start of ${entry.title}' : '${(c.ebook * 100).toStringAsFixed(1)} % into the ebook';
    return 'Page ${c.paperPage} · $where';
  }

  Future<void> _findEbook() async {
    final find = widget.findEbook;
    if (find == null) return;
    setState(() {
      _finding = true;
      _findMessage = null;
    });
    try {
      final entry = await find();
      if (!mounted) return;
      final url = entry?.downloadUrl;
      final load = widget.loadOutlineFrom;
      if (entry == null || url == null) {
        setState(
          () => _findMessage = 'Not found in your BookOrbit library. You can still set checkpoints as a percentage.',
        );
      } else {
        setState(() {
          _downloadUrl = url;
          _bookId = entry.id;
        });
        widget.covers?.refresh(entry.id);
        if (load != null) _load(() => load(url));
      }
    } catch (e) {
      if (mounted) setState(() => _findMessage = 'Could not search BookOrbit: $e');
    } finally {
      if (mounted) setState(() => _finding = false);
    }
  }

  // --- Widgets --------------------------------------------------------------------------------

  /// A number in a filled tile; [big] for the page count and current page.
  Widget _number(
    TextEditingController c,
    String label, {
    Key? key,
    bool big = false,
    String? hint,
    ValueChanged<String>? onChanged,
  }) => FieldTile(
    label: label,
    color: big ? Palette.surface : Palette.surfaceHigh,
    radius: big ? 20 : 16,
    child: TextField(
      key: key,
      controller: c,
      keyboardType: TextInputType.number,
      inputFormatters: [FilteringTextInputFormatter.digitsOnly],
      onChanged: (v) => setState(() {
        onChanged?.call(v);
        _suggestCheckpointChapter();
      }),
      style: geist(big ? 26 : 17, weight: FontWeight.w600, spacing: big ? -0.5 : 0),
      decoration: FieldTile.bare(hint: hint),
    ),
  );

  Widget _chapterPicker(String label, int? value, ValueChanged<int?> onChanged, Key key, {String? hint}) {
    final entries = _outline!.entries;
    return FieldTile(
      label: label,
      color: Palette.surfaceHigh,
      radius: 16,
      child: DropdownButton<int>(
        key: key,
        value: value,
        isExpanded: true,
        isDense: true,
        underline: const SizedBox.shrink(),
        dropdownColor: Palette.surfaceHigh,
        borderRadius: BorderRadius.circular(16),
        style: geist(16, weight: FontWeight.w600, color: Palette.text),
        hint: hint == null ? null : Text(hint, style: geist(16, color: Palette.faint)),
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

  /// A track with the [start]-[end] share filled: where the story sits in one edition, with a
  /// tick at each checkpoint.
  Widget _storyBar(String label, double? start, double? end, Color color, {List<double> ticks = const []}) => Row(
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
              child: Stack(
                clipBehavior: Clip.none,
                children: [
                  if (start != null && end != null)
                    Positioned(
                      left: c.maxWidth * s,
                      width: c.maxWidth * (e - s),
                      top: 0,
                      bottom: 0,
                      child: DecoratedBox(
                        decoration: BoxDecoration(color: color, borderRadius: BorderRadius.circular(5)),
                      ),
                    ),
                  for (final t in ticks)
                    Positioned(
                      left: (c.maxWidth * t.clamp(0.0, 1.0) - 1.5).clamp(0.0, c.maxWidth - 3),
                      width: 3,
                      top: -3,
                      bottom: -3,
                      child: DecoratedBox(
                        decoration: BoxDecoration(color: Palette.text, borderRadius: BorderRadius.circular(1.5)),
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

  Widget _pill(String text, {required Color background, required Color color}) => Container(
    height: 24,
    padding: const EdgeInsets.symmetric(horizontal: 10),
    alignment: Alignment.center,
    decoration: BoxDecoration(color: background, borderRadius: BorderRadius.circular(12)),
    child: Text(
      text,
      style: geist(11, weight: FontWeight.w600, color: color),
    ),
  );

  Widget _card({required List<Widget> children}) => Container(
    padding: const EdgeInsets.all(18),
    decoration: BoxDecoration(color: Palette.surface, borderRadius: BorderRadius.circular(24)),
    child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: children),
  );

  /// Edit mode, no download link kept: find the ebook again, or carry on without chapter names.
  Widget _noEbookLink() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const SizedBox(height: 12),
      Text(
        'This book was added before SyncMark kept a link to its ebook, so chapter names are not '
        'available. Find it in your BookOrbit library to pick chapters, or set checkpoints as a percentage.',
        key: const Key('no-ebook-link'),
        style: geist(13, color: Palette.muted, height: 1.45),
      ),
      if (widget.findEbook != null) ...[
        const SizedBox(height: 10),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            key: const Key('find-ebook'),
            onPressed: _finding ? null : _findEbook,
            icon: _finding
                ? const SizedBox.square(dimension: 16, child: CircularProgressIndicator(strokeWidth: 2))
                : const Icon(Icons.search_rounded, size: 18, color: Palette.limeText),
            label: const Text('Find the ebook in BookOrbit'),
          ),
        ),
      ],
      if (_findMessage != null) ...[
        const SizedBox(height: 6),
        Text(_findMessage!, style: geist(13, color: Palette.orangeText)),
      ],
    ],
  );

  Widget _checkpointsCard(ThemeData theme) {
    final outline = _outline;
    return _card(
      children: [
        Row(
          children: [
            Expanded(child: Text('Checkpoints', style: theme.textTheme.titleMedium)),
            _pill(
              _checkpoints.isEmpty ? 'None yet' : '${_checkpoints.length}',
              background: Palette.limeTint,
              color: Palette.limeText,
            ),
          ],
        ),
        const SizedBox(height: 8),
        Text(
          _byText
              ? 'Only if the ebook drifts from your page in places: pin a page to where its chapter starts in '
                    'the ebook.'
              : 'Chapters are not the same length in every edition. If the ebook drifts from your page, pin a '
                    'page to where its chapter starts in the ebook.',
          style: geist(13, color: Palette.muted, height: 1.45),
        ),
        for (final c in _checkpoints) ...[
          const SizedBox(height: 8),
          Container(
            key: Key('checkpoint-${c.paperPage}'),
            padding: const EdgeInsets.fromLTRB(16, 6, 6, 6),
            decoration: BoxDecoration(color: Palette.surfaceHigh, borderRadius: BorderRadius.circular(16)),
            child: Row(
              children: [
                const Icon(Icons.flag_rounded, size: 18, color: Palette.violet),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(_checkpointLabel(c), style: geist(14, weight: FontWeight.w500)),
                ),
                IconButton(
                  key: Key('remove-checkpoint-${c.paperPage}'),
                  tooltip: 'Remove checkpoint',
                  style: IconButton.styleFrom(backgroundColor: Colors.transparent),
                  onPressed: () => _removeCheckpoint(c),
                  icon: const Icon(Icons.close_rounded, size: 20, color: Palette.muted),
                ),
              ],
            ),
          ),
        ],
        const SizedBox(height: 14),
        Text(
          'Add checkpoint',
          style: geist(13, weight: FontWeight.w600, color: Palette.text),
        ),
        const SizedBox(height: 8),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              width: 112,
              child: _number(
                _checkpointPage,
                'Your page',
                key: const Key('checkpoint-page'),
                onChanged: (_) => _checkpointChapterPicked = false,
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: outline != null
                  ? _chapterPicker(
                      'Starts this chapter',
                      _checkpointChapter,
                      (v) => setState(() {
                        _checkpointChapter = v;
                        _checkpointChapterPicked = true;
                      }),
                      const Key('checkpoint-chapter'),
                      hint: 'Pick a chapter',
                    )
                  : FieldTile(
                      label: 'Where in the ebook, %',
                      color: Palette.surfaceHigh,
                      radius: 16,
                      child: TextField(
                        key: const Key('checkpoint-percent'),
                        controller: _checkpointPercent,
                        keyboardType: const TextInputType.numberWithOptions(decimal: true),
                        style: geist(17, weight: FontWeight.w600),
                        decoration: FieldTile.bare(hint: 'e.g. 42.5'),
                      ),
                    ),
            ),
          ],
        ),
        const SizedBox(height: 10),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            key: const Key('add-checkpoint'),
            onPressed: _addCheckpoint,
            icon: const Icon(Icons.add_rounded, size: 18, color: Palette.limeText),
            label: const Text('Add checkpoint'),
          ),
        ),
        if (_checkpointError != null)
          Text(
            _checkpointError!,
            key: const Key('checkpoint-error'),
            style: geist(13, color: theme.colorScheme.error),
          ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final slot = widget.app.view().slot + 1;
    final total = _int(_pages);
    final first = _int(_storyFirst);
    final last = _int(_storyLast);
    final outline = _outline;
    final paperBar = total != null && total > 0 && first != null && last != null && last >= first;
    final (ebookStart, ebookEnd) = _ebookStory();
    final authors = widget.entry?.authors ?? const [];
    final noEbookLink = _editing && _downloadUrl == null && outline == null && !_loadingOutline;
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
                      _editing ? 'Adjust sync · slot $slot' : 'Slot $slot',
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
                      BookCover(title: _title, colorKey: _document, path: widget.covers?.cached(_coverId)),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(_title, style: geist(24, weight: FontWeight.w600, spacing: -0.7, height: 1.15)),
                            if (authors.isNotEmpty) ...[
                              const SizedBox(height: 4),
                              Text(authors.join(', '), style: geist(13, color: Palette.muted)),
                            ],
                            if (_editing) ...[
                              const SizedBox(height: 4),
                              Text(
                                "You're on page ${widget.app.view().page}: it stays, and BookOrbit gets the corrected position.",
                                style: geist(13, color: Palette.muted),
                              ),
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
                      if (!_editing) ...[
                        const SizedBox(width: 8),
                        Expanded(
                          child: _number(_current, "You're on page", key: const Key('current'), big: true, hint: '1'),
                        ),
                      ],
                    ],
                  ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(4, 8, 4, 0),
                    child: Text('Pages on paper: the last numbered page.', style: geist(12, color: Palette.muted)),
                  ),
                  const SizedBox(height: 18),
                  _card(
                    children: [
                      Row(
                        children: [
                          Expanded(child: Text('Fine-tune with the ebook', style: theme.textTheme.titleMedium)),
                          _pill('Optional', background: Palette.surfaceHighest, color: Palette.muted),
                        ],
                      ),
                      const SizedBox(height: 8),
                      Text(
                        _byText
                            ? 'The page count is usually enough: pages follow the ebook\'s text. If your edition '
                                  'has a long foreword, notes or appendices the ebook does not, mark where the story '
                                  'runs in each.'
                            : 'Editions differ: forewords, notes and appendices move things around. Mark where the '
                                  'story runs in your copy and in the ebook, and pages land in the right chapter. '
                                  'Leave blank to map pages proportionally.',
                        style: geist(13, color: Palette.muted, height: 1.45),
                      ),
                      const SizedBox(height: 14),
                      _storyBar(
                        'Paper',
                        paperBar ? (first - 1) / total : null,
                        paperBar ? last / total : null,
                        Palette.lime,
                        ticks: [
                          if (total != null && total > 0)
                            for (final c in _checkpoints) (c.paperPage - 1) / total,
                        ],
                      ),
                      const SizedBox(height: 8),
                      _storyBar(
                        'Ebook',
                        ebookStart,
                        ebookEnd,
                        Palette.violet,
                        ticks: [for (final c in _checkpoints) c.ebook],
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
                      if (!_editing && widget.loadOutline == null) ...[
                        const SizedBox(height: 12),
                        Text(
                          'This book has no downloadable ebook to line up with.',
                          style: geist(13, color: Palette.muted),
                        ),
                      ],
                      if (noEbookLink) _noEbookLink(),
                      if (outline == null && _ebookStart != null && _ebookEnd != null) ...[
                        const SizedBox(height: 12),
                        Text(
                          'Ebook story kept from before: ${(_ebookStart! * 100).toStringAsFixed(1)} % to '
                          '${(_ebookEnd! * 100).toStringAsFixed(1)} %.',
                          style: geist(13, color: Palette.muted),
                        ),
                      ],
                      if (outline != null) ...[
                        const SizedBox(height: 8),
                        _chapterPicker(
                          'Ebook: first chapter of the story',
                          _firstChapter,
                          (v) => setState(() {
                            _firstChapter = v;
                            _suggestCheckpointChapter();
                          }),
                          const Key('ebook-first'),
                          hint: _ebookStart == null ? null : 'Kept from before',
                        ),
                        const SizedBox(height: 8),
                        _chapterPicker(
                          'Ebook: last chapter of the story',
                          _lastChapter,
                          (v) => setState(() {
                            _lastChapter = v;
                            _suggestCheckpointChapter();
                          }),
                          const Key('ebook-last'),
                          hint: _ebookEnd == null ? null : 'Kept from before',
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
                  if (_editing) ...[const SizedBox(height: 12), _checkpointsCard(theme)],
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
              child: _editing
                  ? FilledButton(key: const Key('save'), onPressed: _save, child: const Text('Save and sync'))
                  : Row(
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
                          child: FilledButton(
                            key: const Key('save'),
                            onPressed: _save,
                            child: Text('Add to slot $slot'),
                          ),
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
