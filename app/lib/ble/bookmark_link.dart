import 'dart:async';
import 'dart:io' show Platform;
import 'dart:typed_data';

import 'package:universal_ble/universal_ble.dart';

/// The SyncMark GATT layout (firmware/README.md).
const syncMarkService = '5b1d0001-6a1f-4c3e-9c2b-53796e634d6b';
const framesCharacteristic = '5b1d0002-6a1f-4c3e-9c2b-53796e634d6b';
const controlCharacteristic = '5b1d0003-6a1f-4c3e-9c2b-53796e634d6b';

/// The ATT MTU the bookmark's frames are sized for (244-byte notifications).
const wantedMtu = 247;

/// A bookmark seen while scanning.
class FoundBookmark {
  const FoundBookmark({required this.id, required this.name});

  /// iOS: CoreBluetooth UUID; Android: MAC address.
  final String id;
  final String name;
}

/// The radio, behind an interface so the UI can be tested with a fake.
abstract class BookmarkLink {
  /// Ask for Bluetooth permissions (Android 12+: scan / connect; older: location).
  Future<void> ensurePermissions();

  /// Bookmarks advertising the SyncMark service, until the subscription is cancelled.
  Stream<FoundBookmark> scan();

  /// Connect, negotiate the MTU and bond. The OS asks the reader for the passkey shown on the
  /// bookmark. Disconnects afterwards. Throws if pairing fails.
  Future<void> pair(String deviceId);

  /// Remove the OS bond where the platform allows it (Android). iOS has no API for this: the
  /// reader forgets the device in Settings > Bluetooth.
  Future<void> unpair(String deviceId);

  /// Wait until the bonded bookmark is connectable (it advertises after a Sync press) and
  /// connect. The connection request stays pending at the OS level, so on iOS (with the
  /// `bluetooth-central` background mode) and Android (autoConnect) it can complete while the app
  /// is in the background. Throws on timeout or error.
  Future<BookmarkConnection> connect(String deviceId, {Duration timeout});
}

/// One connection to the bookmark.
abstract class BookmarkConnection {
  /// Subscribe to `frames`: one event per notification. Completes when the link drops.
  Stream<Uint8List> frames();

  /// Write one control message (with response).
  Future<void> writeControl(Uint8List bytes);

  Future<void> disconnect();
}

/// [BookmarkLink] over the universal_ble plugin (iOS, Android).
class UniversalBleLink implements BookmarkLink {
  @override
  Future<void> ensurePermissions() => UniversalBle.requestPermissions();

  @override
  Stream<FoundBookmark> scan() {
    late StreamController<FoundBookmark> controller;
    StreamSubscription<BleDevice>? results;
    controller = StreamController<FoundBookmark>(
      onListen: () async {
        results = UniversalBle.scanStream.listen(
          (d) => controller.add(FoundBookmark(id: d.deviceId, name: d.name ?? 'SyncMark')),
        );
        try {
          await UniversalBle.startScan(scanFilter: ScanFilter(withServices: [syncMarkService]));
        } catch (e, st) {
          controller.addError(e, st);
        }
      },
      onCancel: () async {
        await results?.cancel();
        await UniversalBle.stopScan();
      },
    );
    return controller.stream;
  }

  @override
  Future<void> pair(String deviceId) async {
    await UniversalBle.connect(deviceId, timeout: const Duration(seconds: 30));
    try {
      await UniversalBle.discoverServices(deviceId);
      if (Platform.isAndroid) await UniversalBle.requestMtu(deviceId, wantedMtu);
      // Android: createBond. iOS has no pairing API: writing to `control` (which needs an
      // authenticated link) makes iOS pair, then retry the write. A SyncFailed message is
      // harmless: the bookmark only counts answers to a sync it started.
      await UniversalBle.pair(
        deviceId,
        pairingCommand: BleCommand(
          service: syncMarkService,
          characteristic: controlCharacteristic,
          writeValue: Uint8List.fromList(const [2, 4]),
        ),
        timeout: const Duration(seconds: 90),
      );
    } finally {
      await UniversalBle.disconnect(deviceId);
    }
  }

  @override
  Future<void> unpair(String deviceId) async {
    if (!Platform.isAndroid) return;
    await UniversalBle.unpair(deviceId);
  }

  @override
  Future<BookmarkConnection> connect(String deviceId, {Duration timeout = const Duration(minutes: 10)}) async {
    await UniversalBle.connect(
      deviceId,
      timeout: timeout,
      // Android: the OS reconnects when the bookmark appears (no scanning needed). iOS: a pending
      // connect to a known peripheral never times out natively; iOS 17+ also auto-reconnects.
      autoConnect: true,
    );
    await UniversalBle.discoverServices(deviceId);
    if (Platform.isAndroid) await UniversalBle.requestMtu(deviceId, wantedMtu);
    return _UniversalBleConnection(deviceId);
  }
}

class _UniversalBleConnection implements BookmarkConnection {
  _UniversalBleConnection(this.deviceId);

  final String deviceId;

  @override
  Stream<Uint8List> frames() {
    late StreamController<Uint8List> controller;
    StreamSubscription<Uint8List>? values;
    StreamSubscription<bool>? connection;
    controller = StreamController<Uint8List>(
      onListen: () async {
        // Listen before subscribing so the first notification (Status) is not missed.
        values = UniversalBle.characteristicValueStream(
          deviceId,
          framesCharacteristic,
          serviceId: syncMarkService,
        ).listen(controller.add);
        connection = UniversalBle.connectionStream(deviceId).listen((connected) {
          if (!connected) controller.close();
        });
        try {
          await UniversalBle.subscribeNotifications(deviceId, syncMarkService, framesCharacteristic);
        } catch (e, st) {
          controller.addError(e, st);
        }
      },
      onCancel: () async {
        await values?.cancel();
        await connection?.cancel();
      },
    );
    return controller.stream;
  }

  @override
  Future<void> writeControl(Uint8List bytes) =>
      UniversalBle.write(deviceId, syncMarkService, controlCharacteristic, bytes);

  @override
  Future<void> disconnect() => UniversalBle.disconnect(deviceId);
}

/// For builds and tests without a radio.
class NoBookmarkLink implements BookmarkLink {
  const NoBookmarkLink();

  static Never _unavailable() => throw UnsupportedError('Bluetooth is not available');

  @override
  Future<void> ensurePermissions() async {}

  @override
  Stream<FoundBookmark> scan() => Stream.error(UnsupportedError('Bluetooth is not available'));

  @override
  Future<void> pair(String deviceId) async => _unavailable();

  @override
  Future<void> unpair(String deviceId) async {}

  @override
  Future<BookmarkConnection> connect(String deviceId, {Duration timeout = const Duration(minutes: 10)}) async =>
      _unavailable();
}
