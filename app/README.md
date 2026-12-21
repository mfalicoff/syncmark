# SyncMark app (iOS and Android)

Flutter UI over the Rust companion core (`../crates/syncmark-companion`), bridged with
[flutter_rust_bridge](https://cjycode.com/flutter_rust_bridge/) using its **native-assets**
backend: `hook/build.dart` builds `rust/` (the `syncmark_ffi` crate) with Cargo for each target.
No cargokit.

Screens: BookOrbit login (KOReader sync user), the virtual bookmark (4 slots, Up/Down, sync),
a book picker that reads the BookOrbit library, and the SyncMark device screen (pair / unpair,
last sync, battery, pages, "use phone as bookmark").

**Adjust sync**: tap the book's header on the bookmark screen (cover and title), the tune button
next to "Change book", or More > Adjust sync. It reopens the book's setup prefilled (page count,
story pages, the ebook's first and last chapters, read again from the ebook's download link kept
with the book) and adds **Checkpoints**: "page 187 is the start of Chapter 12", prefilled with the
current page and the chapter the mapping puts it in. Saving keeps the page and the reading
history, and syncs the corrected position. Books added before the download link was kept can find
their ebook in the library again, or take checkpoints as a percentage of the ebook.

**Paper and ebook**: under the progress bar a card always says how the paper page stands
against the ebook in BookOrbit, per slot too (a dot on each slot: lime in sync, orange page to
send, violet ebook further on). The rules are in `rust/src/remote.rs`; the last known position
is saved in the state file, so the card shows at once and offline.

| Card | When |
|---|---|
| In sync with the ebook · page, %, chapter, when checked | BookOrbit has the book on the paper page (one page either way counts) |
| Ebook is now on page N | for a few seconds after a sync put it there |
| Page N not sent yet | the page is queued (not synced yet, or BookOrbit is out of reach: it says so) |
| Ebook is behind, on page N · Send | another device left the ebook behind the paper page and nothing is queued; **Send** pushes the paper page |
| Ebook is at page N · K pages ahead · device, when · **Move bookmark to page N** | another device (KOReader, BookOrbit's reader, an audiobook) is at least 2 pages further on; with a SyncMark: "Turn your SyncMark to page N" |
| Can't reach BookOrbit / BookOrbit refused the sync | never checked while offline, or the login is refused |

- **Our own position**: BookOrbit returns the `device_id` that saved a position (this install's
  id for ours), and keeps the percentage as a 32-bit float (0.43666666… comes back as
  0.43666667). A position this phone pushed is recognised by its device id, or by matching the
  percentage it pushed within 1e-5, and turned back into the exact paper page it was pushed for;
  it is never re-derived from the percentage, so it cannot come back as "ebook ahead by 1".
- **Furthest wins**: before a queued page is pushed, the book's position is read; if another
  device's position is on that page or further on, the page is not pushed (the reading time
  still is): pushing it would move the ebook back to the start of the page. Only a page that
  starts past the ebook's position goes out. When the ebook is 2 or more pages ahead the card
  offers to move the bookmark there, or (less prominently, after a confirmation) **Send page N
  instead**. Nothing moves the ebook backwards without the reader. If the position cannot be
  read, nothing is pushed.
- **When it is checked**: on opening the app and coming back to it, when a reading session
  starts, on changing slot (each at most once a minute per book), and always on Sync, pull to
  refresh and More > Check the ebook now. A sync also checks the slots' other books not checked
  in the last minute.
- **The hardware bookmark**: after a hardware sync is saved, and before the bookmark gets its
  answer (it waits 30 s), the app syncs with BookOrbit (at most 8 s), so the pages just read are
  checked against the ebook, then writes one `RemotePage` per slot (the ebook's position as a
  paper page, 0 when unknown) after the titles and before the Ack. Offline, the last known
  positions go.
- **Lock screen**: the Android notification and the iOS Live Activity show the same one line
  ("In sync with the ebook", "Ebook ahead at p. 143", "Page not sent yet"); on Android 16 the
  ebook's place is a violet point on the progress bar.
- The chapter name comes from the ebook's table of contents, kept when the book is set up or
  its sync adjusted.
- **Books set up before pages followed the ebook's text** get that mapping after a sync or
  check (never before one, nor in the hardware bookmark's answer window): the EPUB is fetched
  once, its first bytes checked first (a PDF or audiobook is never downloaded, and is remembered
  until the book is set up or adjusted again). The page is sent again under the new mapping only
  where BookOrbit still has this phone's own push for it; an ebook moved elsewhere is left alone.

**Covers** come from BookOrbit's catalog thumbnails (`lib/covers.dart`, cache in
`rust/src/covers.rs`): cached in the app support directory under `covers/` by BookOrbit book id,
shown at once, and revalidated in the background with the ETag at most once a day per book (an
hour in the book picker; pull to refresh there always checks). Covers of books no longer in the
library or a slot are pruned after the picker loads the whole library, and the cache holds at most
500. Without a cover (none in BookOrbit, offline, or a book added before its id was kept) the
generated cover is shown. The Android reading notification uses the cached cover as its large icon.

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

## Lock-screen reading controller

While you read with the phone as bookmark, the reading session shows on the lock screen with the
book, the page (of N, percent), a timer that ticks by itself, and − / + buttons. Presses there are
the same as in the app: recorded straight away with the time they were tapped, then sent to
BookOrbit.

**Session rule** (`rust/src/session.rs`): only for the on-screen bookmark (not while a paired
SyncMark is the page source). A session starts on the first page press (+, −, or typing a page),
or with **Start reading** in the app, and every press keeps it going. It ends with **End** (app
or iOS Live Activity), by dismissing the Android notification, or by itself once nothing has been
pressed for longer than the reading policy's max gap (10 min): past that gap the time no longer
counts as reading. The timer shows time since the session started.

**One state, three callers.** `SyncMarkApp` is a handle to one process-wide instance per state
file (`rust/src/api/syncmark.rs`). Dart (flutter_rust_bridge), a background Dart isolate and the
native lock-screen code all go through it; native code uses a small C ABI
(`rust/src/native.rs`: view / turn / set page / start / end, JSON replies, panics caught) and,
on Android, its JNI wrapper (`rust/src/jni.rs`). The library is the same `syncmark_ffi` that the
build hook bundles for Dart (Android: `lib/<abi>/libsyncmark_ffi.so`, loaded with
`System.loadLibrary`; iOS: the framework in `Runner.app/Frameworks`, opened with `dlopen`).
Dart passes the state file's path to native code (`configure`), which keeps it for when Flutter
is not running. Channel: `dev.syncmark/live_reading` (`lib/live/live_reading.dart`).

A typed page ("Go to page", in the app or on the lock screen) is not counted as reading time, but
it is queued as progress for the book, so BookOrbit gets the new position.

### Android: live notification

`android/app/src/main/kotlin/dev/syncmark/syncmark_app/`: `LiveReading.kt` (the notification),
`LiveReadingReceiver.kt` (its buttons), `LiveSync.kt` (upload), `LiveReadingPlugin.kt` (channel).

- An ongoing notification with **−**, **+** and **Go to page** (an inline text box,
  `RemoteInput`), a chronometer (`setUsesChronometer` + `setWhen` = session start), and a
  progress bar. It times out by itself when the session lapses (`setTimeoutAfter`).
- Android 16 (API 36): asks to be promoted to a **Live Update** (`android.requestPromotedOngoing`,
  `Notification.ProgressStyle`, a "p. 57" status-bar chip). The user can turn Live Updates off per
  app in Settings; it then shows as a normal ongoing notification, as on older Android.
  On the API 36 emulator image used here (build BE2A.250530) the request is in the
  notification but the system did not promote it (no `FLAG_PROMOTED_ONGOING`), probably because
  that build predates Live Updates; promotion is unverified. Everything else here was tested on
  it.
- Permissions: `POST_NOTIFICATIONS` is asked for the first time a session starts (Android 13+);
  without it the session still runs, only the notification is missing.
  `POST_PROMOTED_NOTIFICATIONS` and `ACCESS_NETWORK_STATE` (for the upload job) are normal
  (install-time) permissions.
- A press: the receiver records it in Rust (saved to the state file) and redraws the
  notification before anything else, whether or not Flutter is running, then schedules a
  JobScheduler job (network required, 3 s to gather quick presses, backoff retries). The job
  asks the running app's Dart to upload, or starts a headless Flutter engine on the
  `liveReadingSync` entrypoint (`lib/main.dart`), which reads the login from secure storage and
  uploads with the usual `syncNow`. Android may delay jobs in Doze; the app also uploads whatever
  is queued when opened.

### iOS: Live Activity (iOS 16.2+, buttons on iOS 17+)

- `ios/SyncMarkWidgets/` (Widget Extension): Lock Screen and Dynamic Island (compact: page and
  timer; expanded: title, page, timer, buttons). Timers are `Text(timerInterval:)`.
- `ios/Shared/` (in both targets): `ReadingActivityAttributes`, and the buttons' App Intents
  (`TurnPageIntent`, `EndReadingIntent`, `LiveActivityIntent`s, so they run in the app's process).
- `ios/Runner/LiveReading/`: `SyncMarkCore.swift` (the C ABI through `dlopen`/`dlsym`),
  `LiveReadingPlugin.swift` (channel, starting / updating / ending the activity, the deep link).
- A Live Activity has no text input: tapping it (or its page) opens `syncmark://page`, which opens
  the app straight on "Go to page".
- A − / + / End press is recorded in Rust with the tap's time and the activity is updated at once.
  **Upload**: if the app's Flutter engine is running it uploads right away; otherwise (the intent
  woke the app in the background) the press waits in the state file and is uploaded the next time
  the app comes to the foreground. A headless engine is not started on iOS: the login is in the
  Keychain, which is not readable while the phone is locked.
- When the session lapses the activity turns stale ("Session ended"), and is removed the next time
  the app is opened. iOS itself ends Live Activities after 8 hours.
- Runner keeps iOS 15 as its minimum (ActivityKit and AppIntents are weak-linked); the extension
  needs iOS 16.2.

#### On the Mac (not built yet: written without Xcode)

The extension target, its files and the embed phase are already in `Runner.xcodeproj`
(checked by parsing it with the `xcodeproj` gem, not by Xcode).

1. `cd app && flutter pub get`, then open `ios/Runner.xcworkspace`.
2. Signing & Capabilities: choose your team for **Runner** and **SyncMarkWidgets**. The
   extension's bundle id must be the app's plus a suffix: `dev.syncmark.syncmarkApp.SyncMarkWidgets`
   (change both together if you change the app's). No App Group or other capability is needed.
3. Build and run the **Runner** scheme on an iPhone (iOS 17+ for the buttons). If Xcode reports a
   build cycle, check that Runner's "Embed Foundation Extensions" phase is above "Thin Binary".
4. If the target is missing or broken in Xcode, recreate it: File > New > Target > Widget
   Extension, name `SyncMarkWidgets`, untick "Include Configuration App Intent" and "Include Live
   Activity", iOS 16.2; delete the generated Swift files and add `SyncMarkWidgets/ReadingLiveActivity.swift`
   and `SyncMarkWidgets/Info.plist`; give `Shared/*.swift` membership in both Runner and
   SyncMarkWidgets; make sure `Runner/LiveReading/*.swift` are in Runner.

Manual test checklist:

- [ ] Settings > SyncMark > Live Activities is on.
- [ ] Press + in the app: the Live Activity appears with title, page, percent and a running timer.
- [ ] Lock the phone: − / + change the page at once; End removes it; the app shows the new page
      when opened.
- [ ] Dynamic Island (iPhone 14 Pro or later): compact shows page and timer; long-press shows the
      buttons.
- [ ] Tap the page on the Lock Screen: the app opens on "Go to page"; type a page; BookOrbit shows
      the new position after the sync (also from a cold start: force-quit the app first).
- [ ] Press + on the lock screen with the app force-quit: the press is in the app (page, "waiting")
      when opened, and is uploaded then.
- [ ] Wait 10 min without a press: the activity shows "Session ended"; opening the app removes it.
- [ ] Pair a SyncMark (hardware as page source): the activity ends and does not come back.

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

On Linux, `nix develop .#android` (x86_64) gives the Android SDK (platforms 34-36, build-tools,
NDK 28.2 for the Rust targets), JDK 17, and an emulator SDK with an Android 16 (API 36) image in
`$ANDROID_EMULATOR_SDK`. It also writes a git-ignored `app/pubspec_overrides.yaml` pointing
`integration_test` at a writable copy, because Gradle 9 refuses plugin projects in the read-only
Nix store (this also rewrites `integration_test` in `pubspec.lock`; do not commit that hunk). Then:

```sh
cd app && flutter build apk --debug --target-platform android-x64   # for the emulator
```

Emulator (headless; keeps its files out of `~/.android`):

```sh
export ANDROID_USER_HOME=$PWD/e2e/.state/android ANDROID_AVD_HOME=$PWD/e2e/.state/android/avd
export ANDROID_SDK_ROOT=$ANDROID_EMULATOR_SDK
echo no | $ANDROID_EMULATOR_SDK/cmdline-tools/*/bin/avdmanager create avd --name syncmark36 \
  --package "system-images;android-36;google_apis;x86_64" --device pixel_7
$ANDROID_EMULATOR_SDK/emulator/emulator -avd syncmark36 -no-window -gpu swiftshader_indirect -no-audio
adb install -r app/build/app/outputs/flutter-apk/app-debug.apk
```

On other systems install the Android SDK + NDK (`flutter doctor` lists what is missing), then
`flutter run`.

## Everyday commands

```sh
flutter_rust_bridge_codegen generate   # after changing rust/src/api/*.rs
flutter analyze
flutter test                           # builds the Rust library for the host and loads it
```

## App icon

The icon is drawn in `assets/logo/` (`logo.svg`; `foreground.svg` and `monochrome.svg` for Android's
adaptive and themed icons). After editing an SVG, render the PNGs at 1024 px (e.g. `resvg -w 1024 -h 1024
logo.svg logo.png`) and run `flutter pub run flutter_launcher_icons`. That tool rewrites
`ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS` in the Xcode project to `AppIcon`;
revert `project.pbxproj` afterwards.

## Network

Plain `http` is allowed to LAN hosts on iOS (`NSAllowsLocalNetworking`) and everywhere on
Android (`usesCleartextTraffic`), for a BookOrbit on the home network. Use https when reaching
it from outside.
