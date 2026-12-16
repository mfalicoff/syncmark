import 'dart:io' show Platform;

import 'package:material_ui/material_ui.dart';

import '../ble/bookmark_link.dart';
import '../ble/hardware_sync.dart';
import '../src/rust/api/syncmark.dart';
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

  @override
  Widget build(BuildContext context) {
    final device = _view.device;
    return Scaffold(
      appBar: AppBar(title: const Text('SyncMark bookmark')),
      body: ListView(padding: const EdgeInsets.all(16), children: device == null ? _unpaired() : _paired(device)),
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
      ListTile(
        leading: const Icon(Icons.bookmark),
        title: Text(device.name),
        subtitle: Text(phase, key: const Key('phase')),
        trailing: hardware.phase == HardwarePhase.syncing ? const CircularProgressIndicator() : null,
      ),
      if (hardware.lastError != null)
        Card(
          color: theme.colorScheme.errorContainer,
          child: ListTile(
            key: const Key('sync-error'),
            leading: const Icon(Icons.error_outline),
            title: const Text('Last sync failed'),
            subtitle: Text(hardware.lastError!),
          ),
        ),
      ListTile(
        title: const Text('Last sync'),
        trailing: Text(lastSync == null ? 'never' : ago(lastSync), key: const Key('last-sync')),
      ),
      ListTile(
        title: const Text('Battery'),
        trailing: Text(batteryText(status?.batteryMv), key: const Key('battery')),
      ),
      if (status != null)
        ListTile(
          title: const Text('Pages'),
          subtitle: Text(
            [for (var i = 0; i < status.pages.length; i++) 'Book ${i + 1}: ${status.pages[i]}'].join(' · '),
          ),
        ),
      if (status != null && status.droppedOnDevice > 0)
        ListTile(
          leading: const Icon(Icons.warning_amber),
          title: Text('${status.droppedOnDevice} page turns were lost: the bookmark was full. Sync more often.'),
        ),
      ListTile(
        title: const Text('Waiting for BookOrbit'),
        trailing: Text(
          '${_view.pendingStats} page times, ${_view.pendingProgress} positions',
          key: const Key('pending'),
        ),
      ),
      SwitchListTile(
        key: const Key('use-phone'),
        title: const Text('Use phone as bookmark'),
        subtitle: const Text('Turn pages on screen instead of on the SyncMark. Use one at a time.'),
        value: _view.usePhoneAsBookmark,
        onChanged: _setUsePhone,
      ),
      const SizedBox(height: 16),
      OutlinedButton.icon(onPressed: _pair, icon: const Icon(Icons.sync_alt), label: const Text('Pair again')),
      const SizedBox(height: 8),
      OutlinedButton.icon(
        key: const Key('unpair'),
        onPressed: _unpair,
        icon: const Icon(Icons.link_off),
        label: const Text('Unpair'),
      ),
    ];
  }
}
