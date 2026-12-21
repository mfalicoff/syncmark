import 'package:material_ui/material_ui.dart';

import '../screens/device_screen.dart' show ago;
import '../src/rust/api/syncmark.dart';
import '../theme.dart';

/// What the card is showing, worked out from the view (see [EbookSyncCard.statusOf]).
enum EbookSyncStatus {
  /// No book in the slot: no card.
  none,

  /// A sync with BookOrbit is running.
  syncing,

  /// BookOrbit has the book on the paper page.
  inSync,

  /// The paper page waits to be sent (not synced yet, or offline).
  unsent,

  /// The ebook is behind (or has no position) and nothing is queued: "Send page".
  ebookBehind,

  /// Another device took the ebook further: "Move bookmark to page N".
  ebookAhead,

  /// BookOrbit could not be reached or refused, and the page is not confirmed.
  failed,

  /// Never checked (a new book, offline since).
  notChecked,
}

/// The paper book against the ebook in BookOrbit, always on the bookmark screen: in sync (and
/// since when), a page waiting to go, the ebook further on (with a one-tap catch-up), syncing,
/// or BookOrbit out of reach.
class EbookSyncCard extends StatelessWidget {
  const EbookSyncCard({
    super.key,
    required this.view,
    required this.syncing,
    this.justConfirmed = false,
    this.onSync,
    this.onFollow,
    this.onSendPage,
    this.now,
    this.compact = false,
  });

  final BookmarkView view;
  final bool syncing;

  /// A sync just put the ebook on this page: say so ("Ebook is now on page N").
  final bool justConfirmed;

  final VoidCallback? onSync;

  /// "Move bookmark to page N" (on-screen bookmark only; a SyncMark is turned by hand).
  final VoidCallback? onFollow;
  final VoidCallback? onSendPage;

  /// For tests.
  final DateTime? now;

  /// Little height to spare: actions stay on the same line.
  final bool compact;

  static EbookSyncStatus statusOf(BookmarkView view, {required bool syncing}) {
    final ebook = view.ebook;
    if (view.book == null || ebook.state == EbookState.noBook) return EbookSyncStatus.none;
    if (syncing) return EbookSyncStatus.syncing;
    final problem = view.problem;
    switch (ebook.state) {
      case EbookState.ebookAhead:
        return EbookSyncStatus.ebookAhead;
      case EbookState.inSync:
        // Offline does not undo a confirmed position; a refused login does.
        return problem != null && !problem.retryable ? EbookSyncStatus.failed : EbookSyncStatus.inSync;
      case EbookState.paperAhead:
        if (problem != null && !problem.retryable) return EbookSyncStatus.failed;
        return ebook.queued ? EbookSyncStatus.unsent : EbookSyncStatus.ebookBehind;
      case EbookState.notChecked:
        return problem != null ? EbookSyncStatus.failed : EbookSyncStatus.notChecked;
      case EbookState.noBook:
        return EbookSyncStatus.none;
    }
  }

  String _ago(int at) => ago(at, now: now);

  String? _where(EbookView ebook) {
    final percentage = ebook.percentage;
    return [
      if (percentage != null) '${(percentage * 100).round()} %',
      if (ebook.chapter != null) ebook.chapter!,
    ].join(' · ').ifEmpty;
  }

  @override
  Widget build(BuildContext context) {
    final status = statusOf(view, syncing: syncing);
    if (status == EbookSyncStatus.none) return const SizedBox.shrink();
    final ebook = view.ebook;
    final page = view.page;
    final ebookPage = ebook.page;
    final where = _where(ebook);
    final problem = view.problem;
    final offline = problem != null && problem.retryable;
    final checked = ebook.checkedAt;

    late final Color accent;
    late final Color tint;
    late final Widget icon;
    late final String title;
    late final String detail;
    Widget? action;
    var prominent = false;

    switch (status) {
      case EbookSyncStatus.syncing:
        accent = Palette.violet;
        tint = Palette.violetTint;
        icon = const SizedBox.square(
          dimension: 18,
          child: CircularProgressIndicator(strokeWidth: 2.4, color: Palette.violet),
        );
        title = 'Syncing with the ebook…';
        detail = ebookPage == null ? 'Sending page $page to BookOrbit' : 'Ebook was on page $ebookPage';
      case EbookSyncStatus.inSync:
        accent = Palette.lime;
        tint = Palette.limeTint;
        icon = const Icon(Icons.check_rounded, size: 20, color: Palette.lime);
        title = justConfirmed ? 'Ebook is now on page $page' : 'In sync with the ebook';
        detail = [
          if (!justConfirmed) 'Page ${ebookPage ?? page}',
          ?where,
          if (offline && checked != null)
            'offline, checked ${_ago(checked.toInt())}'
          else if (checked != null && !justConfirmed)
            _ago(checked.toInt()),
        ].join(' · ');
      case EbookSyncStatus.unsent:
        accent = Palette.orange;
        tint = Palette.orangeTint;
        icon = const Icon(Icons.arrow_upward_rounded, size: 20, color: Palette.orange);
        title = 'Page $page not sent yet';
        detail = offline
            ? "Can't reach BookOrbit · sends when it's back"
            : ebookPage == null
            ? 'Sends with the next sync'
            : 'Ebook on page $ebookPage · sends with the next sync';
        action = _TextAction(key: const Key('ebook-sync-now'), label: 'Sync', onPressed: onSync);
      case EbookSyncStatus.ebookBehind:
        accent = Palette.orange;
        tint = Palette.orangeTint;
        icon = const Icon(Icons.arrow_upward_rounded, size: 20, color: Palette.orange);
        title = ebookPage == null ? 'The ebook has no position yet' : 'Ebook is behind, on page $ebookPage';
        detail = 'Send page $page to move it here';
        action = _TextAction(key: const Key('ebook-send-page'), label: 'Send', onPressed: onSendPage);
      case EbookSyncStatus.ebookAhead:
        prominent = true;
        accent = Palette.violet;
        tint = Palette.violetTint;
        icon = const Icon(Icons.menu_book_rounded, size: 20, color: Palette.violet);
        final ahead = ebook.pagesApart;
        title = 'Ebook is at page $ebookPage';
        final by = [
          if (ebook.device != null) ebook.device!,
          if (ebook.movedAt != null) _ago(ebook.movedAt!.toInt()),
        ].join(', ');
        detail = ['$ahead ${ahead == 1 ? 'page' : 'pages'} ahead', ?where, if (by.isNotEmpty) by].join(' · ');
        // Less prominent: sending the paper page moves the ebook back (the screen confirms).
        final sendInstead = TextButton(
          key: const Key('ebook-send-instead'),
          onPressed: onSendPage,
          style: TextButton.styleFrom(
            minimumSize: const Size(44, 36),
            padding: const EdgeInsets.symmetric(horizontal: 8),
            foregroundColor: Palette.muted,
            textStyle: geist(13, weight: FontWeight.w500),
          ),
          child: Text('Send page $page instead'),
        );
        action = compact
            ? onFollow == null
                  ? _TextAction(key: const Key('ebook-send-instead'), label: 'Send $page', onPressed: onSendPage)
                  : _TextAction(key: const Key('ebook-follow'), label: 'Go to $ebookPage', onPressed: onFollow)
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (onFollow == null)
                    Text(
                      'Turn your SyncMark to page $ebookPage to carry on from there',
                      key: const Key('ebook-turn-bookmark'),
                      style: geist(13, color: Palette.violetText),
                    )
                  else
                    SizedBox(
                      height: 44,
                      child: FilledButton(
                        key: const Key('ebook-follow'),
                        onPressed: onFollow,
                        style: FilledButton.styleFrom(
                          backgroundColor: Palette.violet,
                          foregroundColor: Palette.background,
                          minimumSize: const Size.fromHeight(44),
                          textStyle: geist(15, weight: FontWeight.w600),
                        ),
                        child: Text('Move bookmark to page $ebookPage'),
                      ),
                    ),
                  Align(alignment: Alignment.center, child: sendInstead),
                ],
              );
      case EbookSyncStatus.failed:
        accent = Palette.error;
        tint = const Color(0xFF3A1A1C);
        icon = const Icon(Icons.cloud_off_rounded, size: 19, color: Palette.error);
        title = problem != null && problem.retryable ? "Can't reach BookOrbit" : 'BookOrbit refused the sync';
        detail = [
          // The cause first: it is what the reader has to fix.
          if (problem != null && !problem.retryable) problem.message,
          if (ebook.queued) 'Page $page waits on the phone',
          if (problem != null && problem.retryable && !ebook.queued) 'tried ${_ago(problem.at.toInt())}',
        ].join(' · ');
        action = _TextAction(key: const Key('ebook-retry'), label: 'Retry', onPressed: onSync);
      case EbookSyncStatus.notChecked:
        accent = Palette.muted;
        tint = Palette.surfaceHighest;
        icon = const Icon(Icons.cloud_outlined, size: 19, color: Palette.muted);
        title = 'Not checked with the ebook yet';
        detail = 'Pull down or sync to compare';
        action = _TextAction(key: const Key('ebook-check'), label: 'Check', onPressed: onSync);
      case EbookSyncStatus.none:
        return const SizedBox.shrink();
    }

    final stacked = prominent && !compact;
    final row = Row(
      children: [
        Container(
          width: 36,
          height: 36,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: prominent ? Palette.background.withValues(alpha: 0.35) : tint,
            shape: BoxShape.circle,
          ),
          child: icon,
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                title,
                key: const Key('ebook-sync-title'),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: geist(15, weight: FontWeight.w600, color: prominent ? Palette.text : null),
              ),
              if (detail.isNotEmpty) ...[
                const SizedBox(height: 2),
                Text(
                  detail,
                  key: const Key('ebook-sync-detail'),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: geist(12.5, color: prominent ? Palette.violetText : Palette.muted, height: 1.3),
                ),
              ],
            ],
          ),
        ),
        if (action != null && !stacked) ...[const SizedBox(width: 8), action],
      ],
    );

    return Semantics(
      container: true,
      liveRegion: true,
      label: [title, detail].join('. '),
      child: AnimatedContainer(
        key: Key('ebook-sync-${status.name}'),
        duration: const Duration(milliseconds: 280),
        curve: Curves.easeOut,
        padding: EdgeInsets.fromLTRB(12, 12, 12, prominent ? 12 : 12),
        decoration: BoxDecoration(
          color: prominent ? tint : Palette.surface,
          borderRadius: BorderRadius.circular(20),
          border: Border.all(
            color: justConfirmed || prominent ? accent.withValues(alpha: 0.7) : Colors.transparent,
            width: 1.5,
          ),
        ),
        child: stacked && action != null
            ? Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [row, const SizedBox(height: 12), action],
              )
            : row,
      ),
    );
  }
}

class _TextAction extends StatelessWidget {
  const _TextAction({super.key, required this.label, required this.onPressed});

  final String label;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) => TextButton(
    onPressed: onPressed,
    style: TextButton.styleFrom(
      minimumSize: const Size(44, 40),
      padding: const EdgeInsets.symmetric(horizontal: 12),
      backgroundColor: Palette.surfaceHighest,
      shape: const StadiumBorder(),
    ),
    child: Text(
      label,
      style: geist(13, weight: FontWeight.w600, color: Palette.limeText),
    ),
  );
}

extension on String {
  String? get ifEmpty => isEmpty ? null : this;
}
