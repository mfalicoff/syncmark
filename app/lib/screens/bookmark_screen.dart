import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../ble/bookmark_link.dart';
import '../ble/hardware_sync.dart';
import '../live/live_reading.dart';
import '../src/rust/api/syncmark.dart';
import 'book_picker_screen.dart';
import 'device_screen.dart';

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
  });

  final SyncMarkApp app;
  final Account account;
  final VoidCallback onSignOut;
  final BookmarkLink link;

  /// The lock-screen reading controller (iOS Live Activity / Android notification).
  final LiveReadingController? live;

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
  );
  String? _shownHardwareError;
  StreamSubscription<void>? _pageEntryRequests;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _hardware.addListener(_hardwareChanged);
    // While the app is open, keep a connection pending to the paired bookmark.
    _hardware.start();
    // Upload what is waiting, e.g. lock-screen presses that could not be sent yet.
    if (_hasPending) WidgetsBinding.instance.addPostFrameCallback((_) => _sync(quiet: true));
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
    _hardware.dispose();
    widget.live?.removeListener(_liveChanged);
    _pageEntryRequests?.cancel();
    super.dispose();
  }

  /// A lock-screen press (or its upload) changed the state.
  void _liveChanged() {
    if (mounted) setState(() => _view = widget.app.view());
  }

  /// Redraw the lock-screen controller after the app changed the state.
  void _updateLive(SessionView? before) {
    widget.live?.update(sessionStarted: before == null && _view.session != null);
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
    // Then on to BookOrbit with the existing upload.
    _sync(quiet: true);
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
      if (_hasPending) _sync(quiet: true);
    }
  }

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

  Future<void> _sync({bool quiet = false}) async {
    if (_syncing) return;
    setState(() => _syncing = true);
    try {
      final r = await widget.app.syncNow(connection: widget.account.connection());
      if (!quiet) {
        if (r.error != null) {
          _message(r.retryable ? 'Saved for later: ${r.error}' : 'Sync failed: ${r.error}');
        } else if (r.unmatched.isNotEmpty) {
          _message(
            'BookOrbit does not recognise ${r.unmatched.length} book(s). '
            'Link them under Settings > KOReader > unmatched books.',
          );
        } else {
          _message('Synced ${r.statsSent} page times and ${r.progressSent} positions');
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
  }

  Future<void> _whereIsEbook() async {
    try {
      final page = await widget.app.remotePage(connection: widget.account.connection());
      _message(page == null ? 'BookOrbit has no position for this book yet' : 'BookOrbit has you at about page $page');
    } catch (e) {
      _message('$e');
    }
  }

  Future<void> _pickBook() async {
    final picked = await Navigator.of(context).push<BookmarkView>(
      MaterialPageRoute(
        builder: (_) => BookPickerScreen(app: widget.app, account: widget.account),
      ),
    );
    if (picked != null) {
      final before = _view.session;
      setState(() => _view = picked);
      _updateLive(before);
    }
  }

  Future<void> _editPage() async {
    if (_editingPage || _view.hardwareSource || !mounted) return;
    _editingPage = true;
    final page = await showDialog<int>(
      context: context,
      builder: (_) => _PageDialog(page: _view.page),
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
        child: OutlinedButton.icon(
          key: const Key('start-reading'),
          onPressed: () => _apply(widget.app.startSession),
          icon: const Icon(Icons.play_arrow),
          label: const Text('Start reading'),
        ),
      );
    }
    final started = DateTime.fromMillisecondsSinceEpoch(session.startedAt.toInt() * 1000);
    final time = TimeOfDay.fromDateTime(started).format(context);
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        const Icon(Icons.timer_outlined, size: 18),
        const SizedBox(width: 4),
        Text('Reading since $time', key: const Key('session')),
        const SizedBox(width: 8),
        TextButton(
          key: const Key('end-reading'),
          onPressed: () => _apply(widget.app.endSession),
          child: const Text('End'),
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

  Widget _hardwareCard() {
    final device = _view.device!;
    final lastSync = device.lastSync;
    final syncing = _hardware.phase == HardwarePhase.syncing;
    final title = syncing
        ? 'Syncing with the bookmark…'
        : lastSync == null
        ? 'Press Sync on the bookmark to get its pages'
        : 'Pages from ${device.name} · synced ${ago(lastSync)}';
    return Card(
      child: ListTile(
        key: const Key('hardware-source'),
        leading: syncing
            ? const SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 3))
            : const Icon(Icons.bookmark),
        title: Text(title),
        subtitle: Text('Battery ${batteryText(device.status?.batteryMv)} · tap to use the phone as bookmark'),
        onTap: _openDevice,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final book = _view.book;
    final percent = _view.percentage;
    return Scaffold(
      appBar: AppBar(
        title: const Text('SyncMark'),
        actions: [
          IconButton(
            key: const Key('device'),
            tooltip: 'Bookmark device',
            onPressed: _openDevice,
            icon: Icon(_view.device == null ? Icons.bluetooth : Icons.bluetooth_connected),
          ),
          PopupMenuButton<String>(
            onSelected: (v) => switch (v) {
              'ebook' => _whereIsEbook(),
              'clear' => _apply(widget.app.clearSlot),
              'signout' => widget.onSignOut(),
              _ => null,
            },
            itemBuilder: (_) => [
              if (book != null) const PopupMenuItem(value: 'ebook', child: Text('Where is the ebook?')),
              if (book != null) const PopupMenuItem(value: 'clear', child: Text('Remove book from slot')),
              const PopupMenuItem(value: 'signout', child: Text('Sign out')),
            ],
          ),
        ],
      ),
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SegmentedButton<int>(
                segments: [for (var s = 0; s < 4; s++) ButtonSegment(value: s, label: Text('${s + 1}'))],
                selected: {_view.slot},
                onSelectionChanged: (s) => _apply(() => widget.app.selectSlot(slot: s.first)),
              ),
              const SizedBox(height: 8),
              Card(
                child: ListTile(
                  title: Text(book?.title ?? 'No book in this slot'),
                  subtitle: Text(
                    book == null
                        ? 'Choose a book from BookOrbit'
                        : '${book.totalPages} pages${percent == null ? '' : ' · ${(percent * 100).round()}%'}',
                  ),
                  trailing: const Icon(Icons.swap_horiz),
                  onTap: _pickBook,
                ),
              ),
              Expanded(
                child: Center(
                  child: GestureDetector(
                    onTap: _view.hardwareSource ? null : _editPage,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text('page', style: theme.textTheme.titleMedium),
                        Text('${_view.page}', key: const Key('page'), style: theme.textTheme.displayLarge),
                      ],
                    ),
                  ),
                ),
              ),
              if (!_view.hardwareSource) ...[_sessionRow(), const SizedBox(height: 8)],
              if (_view.hardwareSource)
                _hardwareCard()
              else
                SizedBox(
                  height: 120,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Expanded(
                        child: FilledButton.tonal(
                          key: const Key('down'),
                          onPressed: () => _press(Button.down),
                          child: const Icon(Icons.remove, size: 48),
                        ),
                      ),
                      const SizedBox(width: 16),
                      Expanded(
                        flex: 2,
                        child: FilledButton(
                          key: const Key('up'),
                          onPressed: () => _press(Button.up),
                          child: const Icon(Icons.add, size: 48),
                        ),
                      ),
                    ],
                  ),
                ),
              const SizedBox(height: 8),
              Row(
                children: [
                  Expanded(
                    child: Text(
                      _hasPending
                          ? '${_view.pendingStats} page times, ${_view.pendingProgress} positions waiting'
                          : 'Everything synced',
                      style: theme.textTheme.bodySmall,
                    ),
                  ),
                  TextButton.icon(
                    onPressed: _syncing ? null : _sync,
                    icon: const Icon(Icons.sync),
                    label: Text(_syncing ? 'Syncing…' : 'Sync'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// "Go to page". Owns its text controller, so it outlives the closing animation.
class _PageDialog extends StatefulWidget {
  const _PageDialog({required this.page});

  final int page;

  @override
  State<_PageDialog> createState() => _PageDialogState();
}

class _PageDialogState extends State<_PageDialog> {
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
