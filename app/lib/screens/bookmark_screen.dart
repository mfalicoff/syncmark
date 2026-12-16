import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../src/rust/api/syncmark.dart';
import 'book_picker_screen.dart';

/// The virtual bookmark: the same Up / Down / slot controls as the hardware.
class BookmarkScreen extends StatefulWidget {
  const BookmarkScreen({super.key, required this.app, required this.account, required this.onSignOut});

  final SyncMarkApp app;
  final Account account;
  final VoidCallback onSignOut;

  @override
  State<BookmarkScreen> createState() => _BookmarkScreenState();
}

class _BookmarkScreenState extends State<BookmarkScreen> with WidgetsBindingObserver {
  late BookmarkView _view = widget.app.view();
  bool _syncing = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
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
    final controller = TextEditingController(text: '${_view.page}');
    final page = await showDialog<int>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Go to page'),
        content: TextField(
          controller: controller,
          keyboardType: TextInputType.number,
          autofocus: true,
          decoration: const InputDecoration(helperText: 'Jumps are not counted as reading time'),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, int.tryParse(controller.text)), child: const Text('Go')),
        ],
      ),
    );
    controller.dispose();
    if (page != null && page > 0) _apply(() => widget.app.setPage(page: page));
  }

  void _message(String text) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text)));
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
                    onTap: _editPage,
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
