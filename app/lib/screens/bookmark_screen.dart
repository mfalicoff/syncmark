import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../ble/bookmark_link.dart';
import '../ble/hardware_sync.dart';
import '../covers.dart';
import '../live/live_reading.dart';
import '../src/rust/api/syncmark.dart';
import 'book_picker_screen.dart';
import 'book_setup_screen.dart';
import 'device_screen.dart';
import '../theme.dart';
import '../widgets/book_cover.dart';
import '../widgets/ebook_sync_card.dart';

/// The bookmark: the paired SyncMark's pages, or the on-screen bookmark with the same
/// Up / Down / slot controls as the hardware.
class BookmarkScreen extends StatefulWidget {
  const BookmarkScreen({
    super.key,
    required this.app,
    required this.account,
    required this.onSignOut,
    this.link = const NoBookmarkLink(),
    this.live,
    this.covers,
  });

  final SyncMarkApp app;
  final Account account;
  final VoidCallback onSignOut;
  final BookmarkLink link;

  /// The lock-screen reading controller (iOS Live Activity / Android notification).
  final LiveReadingController? live;

  /// Book covers from BookOrbit (a fake in tests); fetched with [account] when null.
  final CoverLoader? covers;

  @override
  State<BookmarkScreen> createState() => _BookmarkScreenState();
}

class _BookmarkScreenState extends State<BookmarkScreen> with WidgetsBindingObserver {
  late BookmarkView _view = widget.app.view();
  bool _syncing = false;
  late final HardwareSyncController _hardware = HardwareSyncController(
    app: widget.app,
    link: widget.link,
    onSynced: _hardwareSynced,
    // Sync with BookOrbit while the bookmark waits for its answer, so it learns where the ebook
    // is now (and a page it read is checked against the ebook before it is pushed).
    // Never fetches ebooks for text layouts: the bookmark waits for its answer.
    beforeAnswer: () => _sync(quiet: true, layouts: false),
  );
  String? _shownHardwareError;

  /// When a sync last put the ebook on the paper page: the card says so for a moment.
  DateTime? _confirmedAt;
  Timer? _confirmTimer;
  StreamSubscription<void>? _pageEntryRequests;
  late final CoverLoader _covers = widget.covers ?? BookOrbitCovers(app: widget.app, account: widget.account);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _hardware.addListener(_hardwareChanged);
    _covers.addListener(_coversChanged);
    _refreshCovers();
    // While the app is open, keep a connection pending to the paired bookmark.
    _hardware.start();
    // Upload what is waiting, e.g. lock-screen presses that could not be sent yet (that also
    // checks where the ebook is); otherwise just check, unless that was done a minute ago.
    if (_hasPending) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _sync(quiet: true));
    } else {
      _refreshRemote(maxAge: _recheckAfter, allSlots: true);
    }
    final live = widget.live;
    if (live != null) {
      live.addListener(_liveChanged);
      _pageEntryRequests = live.pageEntryRequests.listen((_) => _editPage());
      // Opened from the Live Activity's page: ask for the page straight away.
      if (live.takePendingPageEntry()) WidgetsBinding.instance.addPostFrameCallback((_) => _editPage());
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _hardware.removeListener(_hardwareChanged);
    _covers.removeListener(_coversChanged);
    if (widget.covers == null) _covers.dispose();
    _hardware.dispose();
    _confirmTimer?.cancel();
    widget.live?.removeListener(_liveChanged);
    _pageEntryRequests?.cancel();
    super.dispose();
  }

  void _coversChanged() {
    if (!mounted) return;
    setState(() {});
    // The Android notification shows the cover too.
    widget.live?.update(sessionStarted: false);
  }

  /// Check the slots' covers in the background (at most once a day per book).
  void _refreshCovers() {
    for (final s in _view.slots) {
      _covers.refresh(s.bookId);
    }
  }

  /// "Adjust sync": reopen the book's setup to fix how its pages line up with the ebook.
  Future<void> _adjustSync() async {
    final settings = widget.app.bookSettings();
    if (settings == null) return;
    final view = await Navigator.of(context).push<BookmarkView>(
      MaterialPageRoute(
        builder: (_) => BookSetupScreen.edit(
          app: widget.app,
          settings: settings,
          covers: _covers,
          loadOutlineFrom: (url) async {
            final outline = await fetchOutline(
              connection: widget.account.connection(),
              deviceId: widget.app.deviceId(),
              downloadUrl: url,
            );
            // Kept to name the chapter the ebook is in.
            widget.app.rememberOutline(document: settings.document, entries: outline.entries);
            return outline;
          },
          findEbook: () => _findInLibrary(settings.document),
        ),
      ),
    );
    if (view == null || !mounted) return;
    final before = _view.session;
    setState(() => _view = view);
    _updateLive(before);
    _message('Sync adjusted: sending your page to BookOrbit');
    // The corrected position is queued: send it now.
    _sync(quiet: true);
  }

  /// The BookOrbit catalog entry for [document], for books added before their link was kept.
  Future<CatalogEntry?> _findInLibrary(String document) async {
    String? cursor;
    do {
      final page = await fetchCatalog(
        connection: widget.account.connection(),
        deviceId: widget.app.deviceId(),
        cursor: cursor,
      );
      for (final entry in page.items) {
        if (entry.document == document) return entry;
      }
      cursor = page.nextCursor;
    } while (cursor != null);
    return null;
  }

  /// A lock-screen press (or its upload) changed the state.
  void _liveChanged() {
    if (mounted) setState(() => _view = widget.app.view());
  }

  /// Redraw the lock-screen controller after the app changed the state. A session that just
  /// started is a good moment to check whether the ebook moved since.
  void _updateLive(SessionView? before) {
    final started = before == null && _view.session != null;
    widget.live?.update(sessionStarted: started);
    if (started) _refreshRemote(maxAge: _recheckAfter);
  }

  void _hardwareChanged() {
    if (!mounted) return;
    final error = _hardware.lastError;
    setState(() => _view = widget.app.view());
    if (error != null && error != _shownHardwareError) _message('Bookmark sync failed: $error');
    _shownHardwareError = error;
  }

  void _hardwareSynced(HardwareSyncSummary summary) {
    if (!mounted) return;
    setState(() => _view = widget.app.view());
    _message('Synced ${summary.events} page turns from the bookmark');
    // Usually sent already, before the bookmark got its answer; otherwise now.
    if (_hasPending) {
      _sync(quiet: true);
    } else {
      _addTextLayouts();
    }
  }

  Future<void> _openDevice() async {
    await Navigator.of(context).push<void>(
      MaterialPageRoute(
        builder: (_) => DeviceScreen(app: widget.app, link: widget.link, hardware: _hardware),
      ),
    );
    if (!mounted) return;
    final before = _view.session;
    setState(() => _view = widget.app.view());
    _updateLive(before);
    _hardware.start();
    _refreshRemote(maxAge: _recheckAfter, allSlots: true);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    // Send what is queued whenever the reader puts the phone away, and on coming back (the
    // lock screen may have recorded presses that could not be sent yet).
    if (state == AppLifecycleState.paused && _hasPending) _sync(quiet: true);
    if (state == AppLifecycleState.resumed) {
      setState(() => _view = widget.app.view());
      // A session may have lapsed while away: this removes the controller.
      widget.live?.update(sessionStarted: false);
      // Back from reading the ebook, perhaps: see where it is now.
      if (_hasPending) {
        _sync(quiet: true);
      } else {
        _refreshRemote(maxAge: _recheckAfter, allSlots: true);
      }
    }
  }

  /// Don't ask BookOrbit again about a book checked less than this long ago (opening the app,
  /// coming back to it, starting to read); pull to refresh and Sync always ask.
  static const _recheckAfter = 60;

  bool get _hasPending => _view.pendingStats > 0 || _view.pendingProgress > 0;

  void _apply(BookmarkView Function() action) {
    final before = _view.session;
    try {
      setState(() => _view = action());
    } catch (e) {
      _message('$e');
      return;
    }
    _updateLive(before);
  }

  void _press(Button button) {
    HapticFeedback.selectionClick();
    _apply(() => widget.app.press(button: button));
  }

  /// Send what is queued; this also checks where the ebook is (and never pushes a page over an
  /// ebook that is further on: the card then offers to catch up).
  /// With [layouts], books without a text layout get one afterwards (see [_addTextLayouts]).
  Future<void> _sync({bool quiet = false, bool layouts = true}) async {
    if (_syncing) return;
    final wasQueued = _view.ebook.queued;
    setState(() => _syncing = true);
    try {
      final r = await widget.app.syncNow(connection: widget.account.connection());
      final ebook = widget.app.view().ebook;
      if (r.error == null && wasQueued && ebook.state == EbookState.inSync) _confirm();
      if (!quiet) {
        if (r.error != null) {
          _message(r.retryable ? "Can't reach BookOrbit: saved for later" : 'Sync failed: ${r.error}');
        } else if (r.unmatched.isNotEmpty) {
          _message(
            'BookOrbit does not recognise ${r.unmatched.length} book(s). '
            'Link them under Settings > KOReader > unmatched books.',
          );
        } else {
          _message(_syncedText(r, ebook));
        }
      }
    } catch (e) {
      if (!quiet) _message('$e');
    } finally {
      if (mounted) {
        setState(() {
          _syncing = false;
          _view = widget.app.view();
        });
        _updateLive(_view.session);
      }
    }
    if (layouts) _addTextLayouts();
  }

  bool _addingLayouts = false;

  /// Books set up before pages followed the ebook's text get that mapping (their EPUB is
  /// fetched once). Runs after syncs and checks, never before one. When BookOrbit still has
  /// this phone's page for such a book, the page goes out again under the new mapping.
  Future<void> _addTextLayouts() async {
    if (_addingLayouts || !mounted) return;
    _addingLayouts = true;
    try {
      final queued = await widget.app.addTextLayouts(connection: widget.account.connection());
      if (!mounted) return;
      setState(() => _view = widget.app.view());
      if (queued) await _sync(quiet: true, layouts: false);
    } catch (_) {
      // Saving failed; tried again on the next run.
    } finally {
      _addingLayouts = false;
    }
  }

  String _syncedText(SyncResult r, EbookView ebook) {
    final turns = r.statsSent == 0 ? null : '${r.statsSent} ${r.statsSent == 1 ? 'page turn' : 'page turns'}';
    final where = switch (ebook.state) {
      EbookState.inSync => 'the ebook is on page ${ebook.page ?? _view.page}',
      EbookState.ebookAhead => 'the ebook is further on, at page ${ebook.page}',
      _ => null,
    };
    return 'Synced${turns == null ? '' : ' $turns'}${where == null ? '' : '${turns == null ? ':' : ';'} $where'}';
  }

  /// Show "Ebook is now on page N" on the card for a few seconds.
  void _confirm() {
    if (!mounted) return;
    _confirmTimer?.cancel();
    setState(() => _confirmedAt = DateTime.now());
    _confirmTimer = Timer(const Duration(seconds: 4), () {
      if (mounted) setState(() => _confirmedAt = null);
    });
  }

  /// "Move bookmark to page N": the ebook is further on.
  void _followEbook() {
    HapticFeedback.selectionClick();
    final page = _view.ebook.page;
    _apply(widget.app.followEbook);
    if (page != null) _message('Bookmark moved to page $page, where the ebook is');
  }

  /// Send the paper page to BookOrbit. When the ebook is further on this moves it back, so
  /// that is confirmed first.
  Future<void> _sendPage() async {
    final ebook = _view.ebook;
    if (ebook.state == EbookState.ebookAhead) {
      final ok = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: Text('Send page ${_view.page}?'),
          content: Text(
            'The ebook${ebook.device == null ? '' : ' (${ebook.device})'} is on page ${ebook.page}. '
            'Sending page ${_view.page} moves it back there.',
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
            TextButton(
              key: const Key('ebook-send-confirm'),
              onPressed: () => Navigator.pop(context, true),
              child: Text('Send page ${_view.page}'),
            ),
          ],
        ),
      );
      if (ok != true || !mounted) return;
    }
    _apply(widget.app.sendPage);
    await _sync();
  }

  /// Pull to refresh: send what is waiting, or just check where the ebook is.
  Future<void> _pullToRefresh() async {
    if (_hasPending) return _sync();
    await _refreshRemote(maxAge: 0, allSlots: true);
  }

  Future<void> _pickBook() async {
    final picked = await Navigator.of(context).push<BookmarkView>(
      MaterialPageRoute(
        builder: (_) => BookPickerScreen(app: widget.app, account: widget.account, covers: _covers),
      ),
    );
    if (picked == null) return;
    final before = _view.session;
    setState(() => _view = picked);
    _refreshCovers();
    _updateLive(before);
    _refreshRemote(maxAge: 0);
  }

  Future<void> _editPage() async {
    if (_editingPage || _view.hardwareSource || !mounted) return;
    _editingPage = true;
    final page = await showDialog<int>(
      context: context,
      builder: (_) => _GoToPageDialog(page: _view.page),
    );
    _editingPage = false;
    if (page != null && page > 0) {
      _apply(() => widget.app.setPage(page: page));
      // A typed page is progress: send it now rather than when the app is put away.
      if (_hasPending) _sync(quiet: true);
    }
  }

  bool _editingPage = false;

  /// The reading session: what the lock-screen controller shows.
  Widget _sessionRow() {
    final session = _view.session;
    if (session == null) {
      return Center(
        child: TextButton.icon(
          key: const Key('start-reading'),
          onPressed: () => _apply(widget.app.startSession),
          icon: const Icon(Icons.play_arrow, size: 18, color: Palette.limeText),
          label: Text(
            'Start reading',
            style: geist(13, weight: FontWeight.w600, color: Palette.limeText),
          ),
        ),
      );
    }
    final started = DateTime.fromMillisecondsSinceEpoch(session.startedAt.toInt() * 1000);
    final time = TimeOfDay.fromDateTime(started).format(context);
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        const Icon(Icons.timer_outlined, size: 16, color: Palette.muted),
        const SizedBox(width: 6),
        Text(
          'Reading since $time',
          key: const Key('session'),
          style: geist(13, color: Palette.muted),
        ),
        const SizedBox(width: 4),
        TextButton(
          key: const Key('end-reading'),
          onPressed: () => _apply(widget.app.endSession),
          child: Text(
            'End',
            style: geist(13, weight: FontWeight.w600, color: Palette.limeText),
          ),
        ),
      ],
    );
  }

  void _message(String text) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text)));
  }

  bool _checking = false;

  /// Ask BookOrbit where the books are (the current slot's, or all), unless checked within
  /// [maxAge] seconds. The last known position shows meanwhile, also offline; a network error
  /// only shows on the card.
  Future<void> _refreshRemote({required int maxAge, bool allSlots = false}) async {
    if (_view.slots.every((s) => s.document == null) || _checking || _syncing) return;
    _checking = true;
    try {
      final view = await widget.app.refreshRemote(
        connection: widget.account.connection(),
        maxAgeSeconds: maxAge,
        allSlots: allSlots,
      );
      if (mounted && view.slot == _view.slot) setState(() => _view = widget.app.view());
    } catch (_) {
      // Saving failed; the card keeps the last known state.
    } finally {
      _checking = false;
    }
    _addTextLayouts();
  }

  void _selectSlot(int slot) {
    if (slot == _view.slot) return;
    _apply(() => widget.app.selectSlot(slot: slot));
    _refreshRemote(maxAge: _recheckAfter);
  }

  Widget _deviceChip() {
    final device = _view.device;
    final (label, dot) = device == null
        ? ('Phone is the bookmark', Palette.lime)
        : _view.hardwareSource
        ? (device.name, _hardware.phase == HardwarePhase.syncing ? Palette.orange : Palette.violet)
        : ('Phone is the bookmark', Palette.lime);
    return Semantics(
      button: true,
      label: 'Bookmark device: $label',
      child: Material(
        color: Palette.surface,
        shape: const StadiumBorder(),
        child: InkWell(
          key: const Key('device'),
          customBorder: const StadiumBorder(),
          onTap: _openDevice,
          child: Container(
            height: 44,
            padding: const EdgeInsets.fromLTRB(14, 0, 16, 0),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Container(
                  width: 8,
                  height: 8,
                  decoration: BoxDecoration(color: dot, shape: BoxShape.circle),
                ),
                const SizedBox(width: 8),
                Text(label, style: geist(13, weight: FontWeight.w500)),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _slotTile(int i, SlotSummary s) {
    final selected = i == _view.slot;
    final percent = s.percentage;
    final document = s.document;
    final cover = _covers.cached(s.bookId);
    return Expanded(
      child: Padding(
        padding: EdgeInsets.only(right: i < _view.slots.length - 1 ? 8 : 0),
        child: Semantics(
          selected: selected,
          button: true,
          label: 'Slot ${i + 1}: ${s.title ?? 'empty'}',
          excludeSemantics: true,
          child: Material(
            color: selected ? Palette.surfaceHighest : Palette.surface,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(18),
              side: selected ? const BorderSide(color: Palette.lime, width: 2) : BorderSide.none,
            ),
            child: InkWell(
              key: Key('slot-$i'),
              borderRadius: BorderRadius.circular(18),
              onTap: () => _selectSlot(i),
              child: Padding(
                padding: const EdgeInsets.all(10),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (cover != null && document != null)
                      Opacity(
                        opacity: selected ? 1 : 0.55,
                        child: BookCover(
                          key: Key('slot-cover-$i'),
                          title: s.title ?? '',
                          colorKey: document,
                          path: cover,
                          width: double.infinity,
                          height: 34,
                          radius: 8,
                          initials: false,
                        ),
                      )
                    else
                      Container(
                        height: 34,
                        decoration: BoxDecoration(
                          borderRadius: BorderRadius.circular(8),
                          color: document == null
                              ? null
                              : Palette.cover(document).withValues(alpha: selected ? 1 : 0.55),
                          border: document == null ? Border.all(color: Palette.outline, width: 1.5) : null,
                        ),
                      ),
                    const SizedBox(height: 8),
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            percent == null ? 'Empty' : '${(percent * 100).round()}%',
                            style: geist(11, weight: FontWeight.w600, color: selected ? Palette.text : Palette.faint),
                          ),
                        ),
                        ?_slotSyncDot(s),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _progress(SlotBook book) {
    // Both are places in the ebook (the paper page through the book's mapping), so they line up.
    final percent = _view.percentage ?? 0;
    final remote = _view.ebook.percentage;
    final toGo = (book.totalPages - _view.page).clamp(0, book.totalPages);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        LayoutBuilder(
          builder: (context, c) {
            final width = c.maxWidth;
            return SizedBox(
              height: 16,
              child: Stack(
                alignment: Alignment.centerLeft,
                children: [
                  Container(
                    height: 6,
                    decoration: BoxDecoration(color: Palette.surfaceHigh, borderRadius: BorderRadius.circular(3)),
                  ),
                  Container(
                    width: width * percent.clamp(0, 1),
                    height: 6,
                    decoration: BoxDecoration(color: Palette.lime, borderRadius: BorderRadius.circular(3)),
                  ),
                  // The ebook's place, in violet.
                  if (remote != null)
                    AnimatedPositioned(
                      key: const Key('ebook-mark'),
                      duration: const Duration(milliseconds: 400),
                      curve: Curves.easeOutCubic,
                      left: (width * remote.clamp(0, 1) - 2).clamp(0, width - 4),
                      child: Container(
                        width: 4,
                        height: 16,
                        decoration: BoxDecoration(color: Palette.violet, borderRadius: BorderRadius.circular(2)),
                      ),
                    ),
                ],
              ),
            );
          },
        ),
        const SizedBox(height: 8),
        Row(
          children: [
            Text(
              '${(percent * 100).round()}% read',
              style: geist(13, weight: FontWeight.w500, color: Palette.lime),
            ),
            const Spacer(),
            Text(
              '$toGo ${toGo == 1 ? 'page' : 'pages'} to go',
              key: const Key('pages-to-go'),
              style: geist(13, weight: FontWeight.w500, color: Palette.muted),
            ),
          ],
        ),
      ],
    );
  }

  /// A small mark per slot: in sync (lime), page to send (orange), ebook further on (violet).
  Widget? _slotSyncDot(SlotSummary s) {
    final color = switch (s.ebook.state) {
      EbookState.inSync => Palette.lime,
      EbookState.paperAhead => Palette.orange,
      EbookState.ebookAhead => Palette.violet,
      _ => null,
    };
    if (color == null) return null;
    return Container(
      width: 6,
      height: 6,
      decoration: BoxDecoration(color: color, shape: BoxShape.circle),
    );
  }

  Widget _hardwareCard() {
    final device = _view.device!;
    final lastSync = device.lastSync;
    final syncing = _hardware.phase == HardwarePhase.syncing;
    final title = syncing ? 'Syncing…' : device.name;
    return Material(
      color: Palette.surface,
      shape: const StadiumBorder(),
      child: InkWell(
        key: const Key('hardware-source'),
        customBorder: const StadiumBorder(),
        onTap: _openDevice,
        child: SizedBox(
          height: 72,
          child: Row(
            children: [
              const SizedBox(width: 8),
              Container(
                width: 56,
                height: 56,
                decoration: const BoxDecoration(color: Palette.violetTint, shape: BoxShape.circle),
                child: syncing
                    ? const Padding(
                        padding: EdgeInsets.all(16),
                        child: CircularProgressIndicator(strokeWidth: 3, color: Palette.violet),
                      )
                    : const Icon(Icons.bookmark_rounded, color: Palette.violet),
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: geist(15, weight: FontWeight.w600),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      '${lastSync == null ? 'Press Sync on it' : 'Synced ${ago(lastSync)}'} · '
                      'battery ${batteryText(device.status?.batteryMv)}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: geist(12, color: Palette.muted),
                    ),
                  ],
                ),
              ),
              const Icon(Icons.chevron_right_rounded, color: Palette.faint),
              const SizedBox(width: 16),
            ],
          ),
        ),
      ),
    );
  }

  Widget _roundButton({
    required Key key,
    required String tooltip,
    required IconData icon,
    required VoidCallback? onPressed,
    Widget? badge,
  }) {
    return Tooltip(
      message: tooltip,
      child: Material(
        color: Palette.surfaceHighest,
        shape: const CircleBorder(),
        child: InkWell(
          key: key,
          customBorder: const CircleBorder(),
          onTap: onPressed,
          child: SizedBox(
            width: 72,
            height: 72,
            child: Stack(
              alignment: Alignment.center,
              children: [
                Icon(icon, size: 28, color: onPressed == null ? Palette.faint : Palette.text),
                if (badge != null) Positioned(top: 8, right: 8, child: badge),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _dock() {
    final pending = _view.pendingStats + _view.pendingProgress;
    final syncButton = _roundButton(
      key: const Key('sync'),
      tooltip: _syncing ? 'Syncing' : 'Sync with BookOrbit',
      icon: Icons.sync_rounded,
      onPressed: _syncing ? null : _sync,
      badge: _syncing
          ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2.5))
          : _view.pendingStats == 0 && pending > 0
          ? Container(
              width: 12,
              height: 12,
              decoration: const BoxDecoration(color: Palette.orange, shape: BoxShape.circle),
            )
          : pending > 0
          ? Container(
              constraints: const BoxConstraints(minWidth: 22),
              height: 22,
              padding: const EdgeInsets.symmetric(horizontal: 6),
              alignment: Alignment.center,
              decoration: BoxDecoration(color: Palette.orange, borderRadius: BorderRadius.circular(11)),
              child: Text(
                '${_view.pendingStats}',
                style: geist(12, weight: FontWeight.w700, color: Palette.background),
              ),
            )
          : null,
    );
    return Container(
      padding: const EdgeInsets.all(8),
      decoration: BoxDecoration(color: Palette.surface, borderRadius: BorderRadius.circular(44)),
      child: _view.hardwareSource
          ? Row(
              children: [
                Expanded(child: _hardwareCard()),
                const SizedBox(width: 8),
                syncButton,
              ],
            )
          : Row(
              children: [
                _roundButton(
                  key: const Key('down'),
                  tooltip: 'Previous page',
                  icon: Icons.remove_rounded,
                  onPressed: () => _press(Button.down),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: SizedBox(
                    height: 72,
                    child: FilledButton.icon(
                      key: const Key('up'),
                      onPressed: () => _press(Button.up),
                      style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(72)),
                      icon: const Icon(Icons.add_rounded, size: 26),
                      label: const Text('Next page'),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                syncButton,
              ],
            ),
    );
  }

  /// Reading time and positions waiting for BookOrbit; where the ebook is shows on the card.
  String get _syncLine {
    if (_syncing) return 'Syncing with BookOrbit…';
    final stats = _view.pendingStats;
    final positions = _view.pendingProgress;
    if (stats == 0 && positions == 0) return 'Up to date with BookOrbit';
    final minutes = (_view.pendingReadingSeconds / 60).round();
    final time = minutes == 0 ? '<1 min' : '$minutes min';
    final parts = [
      if (stats > 0) '$stats ${stats == 1 ? 'page turn' : 'page turns'} ($time)',
      if (positions > 0) stats > 0 ? 'the page you\'re on' : 'The page you\'re on',
    ];
    return '${parts.join(' and ')} to send';
  }

  @override
  Widget build(BuildContext context) {
    final book = _view.book;
    return Scaffold(
      // No text field here (page entry is a dialog that moves above the keyboard): the page
      // stays as it is rather than squeezing the number and sync card under the keyboard.
      resizeToAvoidBottomInset: false,
      body: SafeArea(
        // Pull down anywhere to check the ebook (and send what is waiting).
        child: LayoutBuilder(
          builder: (context, viewport) => RefreshIndicator(
            key: const Key('pull-to-refresh'),
            color: Palette.violet,
            backgroundColor: Palette.surfaceHigh,
            onRefresh: _pullToRefresh,
            child: SingleChildScrollView(
              physics: const AlwaysScrollableScrollPhysics(),
              child: SizedBox(height: viewport.maxHeight, child: _body(book)),
            ),
          ),
        ),
      ),
    );
  }

  Widget _body(SlotBook? book) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 12, 20, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              _deviceChip(),
              const Spacer(),
              PopupMenuButton<String>(
                tooltip: 'More',
                style: IconButton.styleFrom(backgroundColor: Palette.surface, minimumSize: const Size(44, 44)),
                icon: const Icon(Icons.more_horiz_rounded),
                onSelected: (v) => switch (v) {
                  'ebook' => _pullToRefresh(),
                  'adjust' => _adjustSync(),
                  'page' => _editPage(),
                  'clear' => _apply(widget.app.clearSlot),
                  'signout' => widget.onSignOut(),
                  _ => null,
                },
                itemBuilder: (_) => [
                  if (book != null) const PopupMenuItem(value: 'ebook', child: Text('Check the ebook now')),
                  if (book != null) const PopupMenuItem(value: 'adjust', child: Text('Adjust sync…')),
                  if (book != null && !_view.hardwareSource)
                    const PopupMenuItem(value: 'page', child: Text('Go to page…')),
                  if (book != null) const PopupMenuItem(value: 'clear', child: Text('Remove book from slot')),
                  const PopupMenuItem(value: 'signout', child: Text('Sign out')),
                ],
              ),
            ],
          ),
          const SizedBox(height: 20),
          Row(children: [for (var i = 0; i < _view.slots.length; i++) _slotTile(i, _view.slots[i])]),
          const SizedBox(height: 20),
          if (book != null)
            Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                Expanded(
                  // The book header opens "Adjust sync" too: it is how the book is set up.
                  child: Semantics(
                    button: true,
                    label: '${book.title}, adjust sync',
                    excludeSemantics: true,
                    child: InkWell(
                      key: const Key('book-header'),
                      borderRadius: BorderRadius.circular(16),
                      onTap: _adjustSync,
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.end,
                        children: [
                          BookCover(
                            key: const Key('book-cover'),
                            title: book.title,
                            colorKey: book.document,
                            path: _covers.cached(book.bookId),
                            width: 44,
                            height: 60,
                          ),
                          const SizedBox(width: 14),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(book.title, style: Theme.of(context).textTheme.headlineMedium),
                                const SizedBox(height: 4),
                                Text(
                                  [
                                    '${book.totalPages} pages',
                                    if (book.storyFirstPage != null) 'lined up with the ebook',
                                    if (book.checkpoints > 0)
                                      '${book.checkpoints} ${book.checkpoints == 1 ? 'checkpoint' : 'checkpoints'}',
                                  ].join(' · '),
                                  key: const Key('book-subtitle'),
                                  style: geist(14, color: Palette.muted),
                                ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                IconButton(
                  key: const Key('adjust-sync'),
                  tooltip: 'Adjust sync',
                  onPressed: _adjustSync,
                  icon: const Icon(Icons.tune_rounded),
                ),
                const SizedBox(width: 8),
                IconButton(tooltip: 'Change book', onPressed: _pickBook, icon: const Icon(Icons.swap_horiz_rounded)),
              ],
            )
          else
            Material(
              color: Palette.surface,
              borderRadius: BorderRadius.circular(24),
              child: InkWell(
                key: const Key('add-book'),
                borderRadius: BorderRadius.circular(24),
                onTap: _pickBook,
                child: Padding(
                  padding: const EdgeInsets.all(20),
                  child: Row(
                    children: [
                      Container(
                        width: 44,
                        height: 44,
                        decoration: const BoxDecoration(color: Palette.lime, shape: BoxShape.circle),
                        child: const Icon(Icons.add_rounded, color: Palette.background),
                      ),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text('Add a book to slot ${_view.slot + 1}', style: geist(16, weight: FontWeight.w600)),
                            const SizedBox(height: 2),
                            Text('From your BookOrbit library', style: geist(13, color: Palette.muted)),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          // The page number shrinks to fit on short screens.
          Expanded(
            child: LayoutBuilder(
              builder: (context, box) => Column(
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Flexible(
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: Semantics(
                        button: !_view.hardwareSource,
                        label: 'Page ${_view.page}${_view.hardwareSource ? '' : ', tap to jump to a page'}',
                        excludeSemantics: true,
                        child: GestureDetector(
                          onTap: _view.hardwareSource ? null : _editPage,
                          child: FittedBox(
                            fit: BoxFit.scaleDown,
                            alignment: Alignment.centerLeft,
                            child: Row(
                              crossAxisAlignment: CrossAxisAlignment.baseline,
                              textBaseline: TextBaseline.alphabetic,
                              children: [
                                Text(
                                  '${_view.page}',
                                  key: const Key('page'),
                                  style: geist(
                                    132,
                                    weight: FontWeight.w600,
                                    spacing: -7,
                                    height: 1,
                                    color: book == null ? Palette.surfaceHighest : Palette.text,
                                  ).copyWith(fontFeatures: const [FontFeature.tabularFigures()]),
                                ),
                                if (book != null) ...[
                                  const SizedBox(width: 10),
                                  Text(
                                    '/ ${book.totalPages}',
                                    style: geist(18, weight: FontWeight.w500, color: Palette.faint),
                                  ),
                                ],
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  if (book != null) ...[const SizedBox(height: 18), _progress(book)],
                  // The paper book against the ebook: always in view.
                  if (book != null) ...[
                    SizedBox(height: box.maxHeight >= 300 ? 18 : 10),
                    EbookSyncCard(
                      key: const Key('ebook-sync'),
                      view: _view,
                      compact: box.maxHeight < 330,
                      syncing: _syncing,
                      justConfirmed: _confirmedAt != null,
                      onSync: () => _view.pendingProgress + _view.pendingStats > 0
                          ? _sync()
                          : _refreshRemote(maxAge: 0, allSlots: true),
                      onFollow: _view.hardwareSource ? null : _followEbook,
                      onSendPage: _sendPage,
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 16),
          // The reading session the lock-screen controller shows (phone as bookmark only).
          if (!_view.hardwareSource) ...[_sessionRow(), const SizedBox(height: 8)],
          _dock(),
          const SizedBox(height: 10),
          Text(
            _syncLine,
            key: const Key('sync-status'),
            textAlign: TextAlign.center,
            style: geist(12, color: Palette.muted),
          ),
        ],
      ),
    );
  }
}

/// Asks for a page to jump to. It owns its text controller so the controller lives until the
/// dialog has finished closing.
class _GoToPageDialog extends StatefulWidget {
  const _GoToPageDialog({required this.page});

  final int page;

  @override
  State<_GoToPageDialog> createState() => _GoToPageDialogState();
}

class _GoToPageDialogState extends State<_GoToPageDialog> {
  late final _controller = TextEditingController(text: '${widget.page}');

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _go() => Navigator.pop(context, int.tryParse(_controller.text.trim()));

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Go to page'),
    content: TextField(
      key: const Key('page-entry'),
      controller: _controller,
      keyboardType: TextInputType.number,
      autofocus: true,
      onSubmitted: (_) => _go(),
      decoration: const InputDecoration(helperText: 'Jumps are not counted as reading time'),
    ),
    actions: [
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(onPressed: _go, child: const Text('Go')),
    ],
  );
}
