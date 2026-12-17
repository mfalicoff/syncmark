# End-to-end tests

Runs SyncMark against a real, throwaway BookOrbit, with no phone or bookmark hardware:

```sh
e2e/run.sh          # ~3 min; needs podman (or docker) and nix
KEEP=1 e2e/run.sh   # leave BookOrbit up at http://127.0.0.1:3399 (admin / SyncMark-e2e-1)
```

| Step | What it proves |
|---|---|
| `bookorbit.sh up` | BookOrbit (pinned `ghcr.io/bookorbit/bookorbit:3.13.0`) + pgvector Postgres start, the setup wizard runs unattended, a library holds the generated test EPUB (`make_epub.sh`), and a KOReader sync user exists |
| Renode `export_frames.robot` | The real firmware (sim build) reads 12 pages in virtual time and logs its sync frames |
| `bookorbit_e2e` (Rust, `--ignored`) | KOReader hash = BookOrbit's; login + catalog; virtual-bookmark reading, the core state machine and the **Renode firmware's frames** each reach BookOrbit: progress round-trips and BookOrbit's recorded reading time grows by exactly what was logged |
| `web/reader_position.py` (Playwright) | After a percentage-only kosync push, BookOrbit's **web reader opens at that position** |
| Story mapping (`make_epub.sh lopsided`) | A paper edition (story on pages 11-250 of 320) lined up with an ebook that has a long foreword, notes and appendix: the EPUB is downloaded, its chapters read, and the last page of the paper story opens the web reader in the ebook's **last chapter** (unmapped, it opens in the notes) |
| Mid-book checkpoint (`mid_book_*`, Playwright twice) | "Adjust sync" on the same book: with the story mapping alone, paper page 137 opens the web reader in **chapter 11**; after adding the checkpoint "page 137 = start of Chapter 15" (`Companion::update_book`, which queues the corrected position at once) and syncing, it opens in **chapter 15** |
| Covers (`covers_come_from_the_catalog_…`) | The test book's EPUB cover (`make_epub.sh` adds a small PNG) is served as the catalog book's thumbnail with an ETag; sending the ETag back answers 304, a stale one gets the image, and the lopsided edition (no cover) answers "no cover" |

Not covered: the BLE hop (Renode has no radio), the Flutter UI on a phone, and the KOReader
app itself. Bump `BOOKORBIT_IMAGE` in `bookorbit.sh` to your server's version to test against it.

Findings so far (BookOrbit 3.13.0): a percentage-only update moves the web reader to the start of
the chapter containing that point, and a newer push wins over the reader's own saved position.
Page-stats uploads become reading sessions and count towards the dashboard's weekly time and
streak. Lining up editions by their story (first chapter start, last chapter end) puts the end of
the paper story in the ebook's last chapter, where a plain page ratio lands in the notes. The web
reader measures position by the byte size of each spine file (as foliate-js does), so SyncMark
places chapters the same way: measured by visible text, the start of chapter 15 of the lopsided
book came out at 55.1 % while the reader starts it at about 55.8 %, and a checkpoint on it opened
chapter 14. The mid-book checks therefore pass `--exact` (only that chapter on screen).

## The app on a simulator

`e2e/app_sim.sh` runs the real Flutter app on the iOS Simulator (macOS with Xcode, podman or
Docker) against the same throwaway BookOrbit:

```sh
e2e/app_sim.sh              # integration test: sign in, pick the test book, read 3 pages, sync
e2e/app_sim.sh run          # launch the app to try by hand (prints the login; BookOrbit stays up)
REUSE=1 e2e/app_sim.sh      # reuse a BookOrbit that is already up; KEEP=1 leaves it up after
SIM="iPhone 17" e2e/app_sim.sh
PLATFORM=android e2e/app_sim.sh   # a running Android emulator; BookOrbit at 10.0.2.2 (untested)
```

`app/integration_test/bookorbit_test.dart` loads the Rust library bundled in the app (not the
host build), drives the UI, then checks BookOrbit's kosync position and the admin API's reading
time directly. It needs about 20 s on the simulator after the build. Bluetooth is not covered:
simulators have no radio, so the app runs without a bookmark link.

The script runs Flutter with Apple's toolchain first on `PATH` and a minimal environment, because
inside `nix develop` Nix's clang wrapper, `SDKROOT` and `CC`/`LD` break Xcode and Rust iOS builds.
Run it from any shell; it starts the podman machine if needed.
