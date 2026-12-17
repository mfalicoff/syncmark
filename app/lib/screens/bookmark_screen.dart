import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../ble/bookmark_link.dart';
import '../ble/hardware_sync.dart';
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
  });

  final SyncMarkApp app;
  final Account account;
  final VoidCallback onSignOut;
  final BookmarkLink link;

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

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _hardware.addListener(_hardwareChanged);
    // While the app is open, keep a connection pending to the paired bookmark.
    _hardware.start();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _hardware.removeListener(_hardwareChanged);
    _hardware.dispose();
    super.dispose();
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
    setState(() => _view = widget.app.view());
    _hardware.start();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    // Send what is queued whenever the reader puts the phone away.
    if (state == AppLifecycleState.paused && _hasPending) _sync(quiet: true);
  }

  bool get _hasPending => _view.pendingStats > 0 || _view.pendingProgress > 0;

  void _apply(BookmarkView Function() action) {
    try {
      setState(() => _view = action());
    } catch (e) {
      _message('$e');
    }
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
    if (picked != null) setState(() => _view = picked);
  }

  Future<void> _editPage() async {
    final page = await showDialog<int>(
      context: context,
      builder: (context) => _GoToPageDialog(page: _view.page),
    );
    if (page != null && page > 0) _apply(() => widget.app.setPage(page: page));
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

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Go to page'),
      content: TextField(
        controller: _controller,
        keyboardType: TextInputType.number,
        autofocus: true,
        decoration: const InputDecoration(helperText: 'Jumps are not counted as reading time'),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(onPressed: () => Navigator.pop(context, int.tryParse(_controller.text)), child: const Text('Go')),
      ],
    );
  }
}
