# SyncMark app (iOS and Android)

Flutter UI over the Rust companion core (`../crates/syncmark-companion`), bridged with
[flutter_rust_bridge](https://cjycode.com/flutter_rust_bridge/) using its **native-assets**
backend: `hook/build.dart` builds `rust/` (the `syncmark_ffi` crate) with Cargo for each target.
No cargokit.

Screens: BookOrbit login (KOReader sync user), the virtual bookmark (4 slots, Up/Down, sync),
and a book picker that reads the BookOrbit library.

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
