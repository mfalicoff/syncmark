# SyncMark app (iOS and Android)

Flutter UI over the Rust companion core (`../crates/syncmark-companion`), bridged with
[flutter_rust_bridge](https://cjycode.com/flutter_rust_bridge/) using its **native-assets**
backend: `hook/build.dart` builds `rust/` (the `syncmark_ffi` crate) with Cargo for each target.
No cargokit.

Screens: BookOrbit login (KOReader sync user), the virtual bookmark (4 slots, Up/Down, sync),
a book picker that reads the BookOrbit library, and the SyncMark device screen (pair / unpair,
last sync, battery, pages, "use phone as bookmark").

The look is dark with a lime accent, set in [Geist](https://vercel.com/font) (`fonts/`, SIL OFL):
colours and component styles live in `lib/theme.dart`.

<p>
  <img src="screenshots/sign-in.png" width="230" alt="Connect to BookOrbit: server, KOReader username and password">
  <img src="screenshots/book-setup.png" width="230" alt="Adding a book: page count, current page, and lining the story up with the ebook">
  <img src="screenshots/bookmark.png" width="230" alt="The bookmark on page 102 of the test book, in the dark and lime theme">
</p>

iOS Simulator (iPhone 18 Pro) against the test BookOrbit, captured during `e2e/app_sim.sh`.

## SyncMark hardware over Bluetooth

**Plugin: [universal_ble](https://pub.dev/packages/universal_ble)** (3.5.x, BSD-3-Clause,
Navideck; actively maintained). It covers everything the bookmark needs on iOS and Android:
scanning filtered by service UUID, `requestMtu`, notifications, writes with response,
`pair()` (Android `createBond`; on iOS pairing is triggered by touching an encrypted
characteristic), `autoConnect`, and iOS `bluetooth-central` state restoration.

Considered: **flutter_blue_plus** (2.x) is now under the custom "FlutterBluePlus License"
(v1.6): free for personal and nonprofit use, paid for any commercial use (including by
individuals and during development at a company). This project is personal and non-commercial,
so it would be allowed, but a non-OSI licence with commercial strings is a needless risk when a
BSD-licensed plugin does the job. flutter_reactive_ble (BSD) is barely maintained and has no
bonding API.

**Pairing** (Device > Pair): hold + and − on the bookmark for 5 s; the app scans for the
SyncMark service UUID, connects, requests MTU 247 (Android; iOS negotiates by itself) and
bonds. The OS asks for a passkey: type the 6 digits on the bookmark's screen. The plugin's
device id (iOS: CoreBluetooth UUID, Android: MAC) is saved in the state file. Unpair removes the
Android bond; iOS has no API for that, so the app asks you to forget "SyncMark" in Settings.

**Sync**: while the app runs, `HardwareSyncController` (lib/ble/hardware_sync.dart) keeps a
connection to the bonded bookmark pending. When it advertises after a Sync press the connection
completes; the app subscribes to `frames`, hands each notification to Rust
(`SyncMarkApp.receiveFrame`), and when Rust returns control bytes (an Ack once the state file is
saved, or SyncFailed for a broken sync; encoded by `syncmark_core`, never in Dart) writes them
to `control` with response and disconnects. The new reading time then goes to BookOrbit with the
existing upload. The radio sits behind `BookmarkLink` (lib/ble/bookmark_link.dart); tests use a
fake.

**Page source**: with a bookmark paired, the bookmark screen shows the pages from the
hardware's last Status frame and hides + / −. "Use phone as bookmark" (Device screen) switches
back to the on-screen bookmark. Both write the same Companion slots, so only one is the page
source at a time; hardware syncs are still received while the toggle is on (the bookmark's
events must not be lost), so progress from both can still interleave if you use both.

**Background**:

- iOS: `bluetooth-central` background mode is declared and the connect is a pending
  CoreBluetooth connection (no timeout natively, `autoConnect` on iOS 17+), so iOS can complete
  it and wake the app when the bookmark advertises. Unverified on a device; if iOS suspends the
  app before the subscribe / write finish, the bookmark times out and keeps its events (no loss).
- Android: `connect(autoConnect: true)` lets the OS connect when the bookmark appears while the
  process is alive. No foreground service, so once Android kills the app nothing syncs until it
  is opened. A foreground service is the follow-up if this matters.

**Permissions**: iOS `NSBluetoothAlwaysUsageDescription` and `UIBackgroundModes:
bluetooth-central`; Android `BLUETOOTH_SCAN` (`neverForLocation`), `BLUETOOTH_CONNECT`, and
`ACCESS_FINE_LOCATION` up to API 30 (needed to scan there). minSdk stays Flutter's default (24;
universal_ble needs 21).

**Not verified** (no phone, Xcode or Android SDK here): everything that touches the radio:
scanning, the OS passkey prompt (iOS pairs when the `control` write gets "insufficient
authentication"; that path is the plugin's documented one but untested with this firmware),
MTU, notifications, background reconnection, and iOS / Android builds of the plugin. The Rust
receive / save / ack path is tested against the real `syncmark_core::Bookmark`, and the UI flows
(pairing, a sync, a failed sync) with a fake `BookmarkLink`.

## Toolchain

Rust comes from rustup, pinned by `../rust-toolchain.toml` (an exact version is required by the
build hook). From the repo root, `nix develop` provides rustup and `flutter_rust_bridge_codegen`
on Linux and macOS, and Flutter on Linux.

### macOS / iOS

1. Install Xcode and the Flutter SDK (3.50.x, matching Linux); run `flutter doctor`.
2. `nix develop` from the repo root, or install rustup yourself.
3. Open `ios/Runner.xcworkspace` once and set your team and a bundle id under
   Runner > Signing & Capabilities (default `dev.syncmark.syncmarkApp`).
4. `cd app && flutter run` with the iPhone connected.

### Android

Install the Android SDK + NDK (`flutter doctor` lists what is missing), then `flutter run`.

## Everyday commands

```sh
flutter_rust_bridge_codegen generate   # after changing rust/src/api/*.rs
flutter analyze
flutter test                           # builds the Rust library for the host and loads it
```

## Network

Plain `http` is allowed to LAN hosts on iOS (`NSAllowsLocalNetworking`) and everywhere on
Android (`usesCleartextTraffic`), for a BookOrbit on the home network. Use https when reaching
it from outside.
