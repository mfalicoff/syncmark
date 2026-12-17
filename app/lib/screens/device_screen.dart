import 'dart:io' show Platform;

import 'package:material_ui/material_ui.dart';

import '../ble/bookmark_link.dart';
import '../ble/hardware_sync.dart';
import '../src/rust/api/syncmark.dart';
import '../theme.dart';
import 'pair_screen.dart';

/// The SyncMark hardware: pair / unpair, last sync, battery, pages, page source.
class DeviceScreen extends StatefulWidget {
  const DeviceScreen({super.key, required this.app, required this.link, required this.hardware});

  final SyncMarkApp app;
  final BookmarkLink link;
  final HardwareSyncController hardware;

  @override
  State<DeviceScreen> createState() => _DeviceScreenState();
}

/// "3 min ago" style age of a Unix time.
String ago(int unixSeconds, {DateTime? now}) {
  final seconds = (now ?? DateTime.now()).millisecondsSinceEpoch ~/ 1000 - unixSeconds;
  if (seconds < 60) return 'just now';
  if (seconds < 3600) return '${seconds ~/ 60} min ago';
  if (seconds < 86400) return '${seconds ~/ 3600} h ago';
  return '${seconds ~/ 86400} days ago';
}

String batteryText(int? mv) => mv == null ? 'unknown' : '${(mv / 1000).toStringAsFixed(2)} V';

class _DeviceScreenState extends State<DeviceScreen> {
  late BookmarkView _view = widget.app.view();

  @override
  void initState() {
    super.initState();
    widget.hardware.addListener(_refresh);
  }

  @override
  void dispose() {
    widget.hardware.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() => _view = widget.app.view());
  }

  Future<void> _pair() async {
    await widget.hardware.stop();
    if (!mounted) return;
    final view = await Navigator.of(context).push<BookmarkView>(
      MaterialPageRoute(
        builder: (_) => PairScreen(app: widget.app, link: widget.link),
      ),
    );
    if (view != null) setState(() => _view = view);
    widget.hardware.start();
  }

  Future<void> _unpair() async {
    final device = _view.device;
    if (device == null) return;
    await widget.hardware.stop();
    try {
      await widget.link.unpair(device.id);
    } catch (_) {
      // The OS bond may already be gone.
    }
    setState(() => _view = widget.app.unpairDevice());
    if (!mounted || Platform.isAndroid) return;
    ScaffoldMessenger.of(context)
        .showSnackBar(const SnackBar(content: Text('Also forget "SyncMark" in Settings > Bluetooth')));
  }

  void _setUsePhone(bool enabled) {
    setState(() => _view = widget.app.setUsePhoneAsBookmark(enabled: enabled));
  }

  Widget _infoRow(String label, String value, Key? key) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 10),
    child: Row(
      children: [
        Text(label, style: geist(15, color: Palette.muted)),
        const SizedBox(width: 16),
        Expanded(
          child: Text(
            value,
            key: key,
            textAlign: TextAlign.end,
            style: geist(15, weight: FontWeight.w600),
          ),
        ),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final device = _view.device;
    return Scaffold(
      appBar: AppBar(title: const Text('Bookmark device')),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(20, 8, 20, 24),
        children: device == null ? _unpaired() : _paired(device),
      ),
    );
  }

  List<Widget> _unpaired() => [
    const ListTile(
      leading: Icon(Icons.bluetooth_disabled),
      title: Text('No bookmark paired'),
      subtitle: Text('Pair a SyncMark to sync pages from the hardware, or keep using the on-screen bookmark.'),
    ),
    const SizedBox(height: 8),
    FilledButton.icon(
      key: const Key('pair'),
      onPressed: _pair,
      icon: const Icon(Icons.add_link),
      label: const Text('Pair'),
    ),
  ];

  List<Widget> _paired(DeviceView device) {
    final theme = Theme.of(context);
    final hardware = widget.hardware;
    final status = device.status;
    final lastSync = device.lastSync;
    final phase = switch (hardware.phase) {
      HardwarePhase.idle => 'Not connected',
      HardwarePhase.waiting => 'Waiting: press Sync on the bookmark',
      HardwarePhase.syncing => 'Syncing…',
    };
    return [
      Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Row(
            children: [
              Container(
                width: 56,
                height: 56,
                decoration: const BoxDecoration(color: Palette.violetTint, shape: BoxShape.circle),
                child: hardware.phase == HardwarePhase.syncing
                    ? const Padding(
                        padding: EdgeInsets.all(16),
                        child: CircularProgressIndicator(strokeWidth: 3, color: Palette.violet),
                      )
                    : const Icon(Icons.bookmark_rounded, color: Palette.violet),
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(device.name, style: theme.textTheme.titleLarge),
                    const SizedBox(height: 2),
                    Text(
                      phase,
                      key: const Key('phase'),
                      style: geist(13, color: Palette.muted),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
      if (hardware.lastError != null) ...[
        const SizedBox(height: 8),
        Card(
          color: theme.colorScheme.errorContainer,
          child: ListTile(
            key: const Key('sync-error'),
            leading: Icon(Icons.error_outline_rounded, color: theme.colorScheme.onErrorContainer),
            title: Text('Last sync failed', style: TextStyle(color: theme.colorScheme.onErrorContainer)),
            subtitle: Text(hardware.lastError!, style: TextStyle(color: theme.colorScheme.onErrorContainer)),
          ),
        ),
      ],
      const SizedBox(height: 8),
      Card(
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 8),
          child: Column(
            children: [
              _infoRow('Last sync', lastSync == null ? 'never' : ago(lastSync), const Key('last-sync')),
              _infoRow('Battery', batteryText(status?.batteryMv), const Key('battery')),
              if (status != null)
                _infoRow(
                  'Pages',
                  [for (var i = 0; i < status.pages.length; i++) '${i + 1}: ${status.pages[i]}'].join(' · '),
                  null,
                ),
              _infoRow(
                'To send',
                '${_view.pendingStats} page times, ${_view.pendingProgress} positions',
                const Key('pending'),
              ),
            ],
          ),
        ),
      ),
      if (status != null && status.droppedOnDevice > 0) ...[
        const SizedBox(height: 8),
        Card(
          color: Palette.orangeTint,
          child: ListTile(
            leading: const Icon(Icons.warning_amber_rounded, color: Palette.orangeText),
            title: Text(
              '${status.droppedOnDevice} page turns were lost: the bookmark was full. Sync more often.',
              style: const TextStyle(color: Palette.orangeText),
            ),
          ),
        ),
      ],
      const SizedBox(height: 8),
      Card(
        child: SwitchListTile(
          key: const Key('use-phone'),
          title: const Text('Use phone as bookmark'),
          subtitle: const Text('Turn pages on screen instead of on the SyncMark. Use one at a time.'),
          value: _view.usePhoneAsBookmark,
          onChanged: _setUsePhone,
        ),
      ),
      const SizedBox(height: 20),
      OutlinedButton.icon(onPressed: _pair, icon: const Icon(Icons.sync_alt_rounded), label: const Text('Pair again')),
      const SizedBox(height: 8),
      OutlinedButton.icon(
        key: const Key('unpair'),
        onPressed: _unpair,
        icon: const Icon(Icons.link_off_rounded),
        label: const Text('Unpair'),
      ),
    ];
  }
}
