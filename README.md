# SyncMark

A smart paper bookmark that syncs your reading position and paper reading time to a self-hosted
[BookOrbit](https://github.com/bookorbit/bookorbit), so the ebook or audiobook picks up where the
paper book left off.

Two products share one Rust core:

- **Virtual bookmark** (software only): on-screen page buttons in the phone app.
- **SyncMark hardware**: an e-ink bookmark with Up / Down / Sync buttons that sends page events to
  the same phone app over BLE.

Both run the same state machine, so they produce identical page events.

## Layout

| Crate | What it holds |
|---|---|
| `crates/syncmark-core` | `no_std` bookmark state machine, page-event log, BLE frame format and control messages, button decoder (plus the Xteink X4 button ladders), e-paper refresh policy, flash layouts and the ESP partition-table check. Runs on the MCU and inside the app. |
| `crates/syncmark-display` | `no_std` e-paper screen layouts (1.54" 200 x 200, and 4.26" 800 x 480 in portrait) with embedded-graphics, async SSD1681 and SSD1677 drivers, tested on the host. |
| `firmware` | Embassy firmware for the nRF52840 DK and XIAO EN04 prototypes (BLE, e-paper, flash); its own workspace, see [firmware/README.md](firmware/README.md). |
| `firmware-esp` | The same firmware on an **Xteink X4** e-reader (ESP32-C3, esp-hal, TrouBLE on the C3 controller), for end-to-end tests on hardware already at hand; shares `firmware/src`'s app, BLE and storage code. Backup / flash / restore guide: [firmware-esp/README.md](firmware-esp/README.md). |
| `crates/syncmark-companion` | Book/slot mapping, reading-time rules, offline outbox, BookOrbit client, virtual bookmark. |
| `app/rust` (`syncmark_ffi`) | The flutter_rust_bridge API the app calls; saves state to one JSON file. |
| `app` | Flutter UI: login, virtual bookmark, book picker, SyncMark pairing and BLE sync. |

## Develop

```sh
nix develop        # or: direnv allow
cargo test
```

On a podman host the dev shell points `DOCKER_HOST` at the podman socket for testcontainers.

## BookOrbit integration

All calls use the KOReader sync login from BookOrbit (Settings > KOReader), under
`<server>/api/v1/koreader`:

- `PUT syncs/progress`: position as a percentage of the print edition (`progress` is omitted).
- `GET syncs/progress/:document`: pull the ebook/audiobook position back as an approximate page.
- `POST plugin/page-stats`: per-page reading time. This is BookOrbit's private interface for its
  own KOReader plugin, so pin the BookOrbit version.

Books are identified by the kosync document hash (KOReader's partial MD5 of the file).

Editions differ, so a book can be lined up by its story: the paper pages where the first chapter
starts and the last chapter ends are mapped onto the same chapters in the ebook, read from the
EPUB's table of contents (`crates/syncmark-companion/src/epub.rs`). Front and back matter map onto
their counterparts, so extra forewords, notes or appendices in either edition don't skew the
position. Without it, pages map proportionally. Chapters are not the same length in every edition
either, so "Adjust sync" in the app adds checkpoints in the middle of the book ("page 187 is where
chapter 12 starts"); the mapping runs straight through each one, and saving sends the corrected
position for the current page to BookOrbit.

Reading time counts paper reading only: the gap between page turns, dropping gaps under 3 s
(flicking) and capping gaps at 10 min (bookmark left open). Progress is pushed only for slots read
during a sync, so an idle slot never overwrites progress made in the ebook.

## App

`app/` is the Flutter app for iOS and Android; see [app/README.md](app/README.md). While you read
with the phone as bookmark, the session is on the lock screen (iOS Live Activity, Android live
notification) with the page, a timer and page buttons.
