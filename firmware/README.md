# SyncMark firmware (nRF52840 DK prototype)

Rust + [Embassy](https://embassy.dev) firmware for the solderless prototype: an nRF52840 DK, its
four buttons, and a Waveshare 1.54" e-Paper module (SSD1681, 200 x 200) on jumper wires. BLE uses
[TrouBLE](https://github.com/embassy-rs/trouble) on Nordic's SoftDevice Controller.

> **Status: builds and passes host and Renode tests; it has not run on a DK yet.** See
> [What is not verified](#what-is-not-verified).

The logic lives in host-tested crates; this crate is the hardware glue:

| Where | What | Tested |
|---|---|---|
| `crates/syncmark-core` | State machine, frame format, control messages, button decoder (long press, auto-repeat), refresh policy, flash layout and diffing | `cargo test` at the repo root |
| `crates/syncmark-display` | Screen layout (embedded-graphics into a 1-bit framebuffer), async SSD1681 driver | `cargo test` (renders into memory; driver against a recording mock bus) |
| `firmware/` | Embassy tasks: buttons, app + flash, display, BLE | `cargo build`, Renode (`renode/syncmark.robot`) |

## Wiring (no soldering)

The module's cable ends in female jumper sockets; they push onto the DK's pin headers. The SPI
pins sit on the Arduino-style header in the standard Arduino SPI positions.

| E-paper wire | Function | DK pin | DK Arduino label |
|---|---|---|---|
| VCC | 3.0 V supply | VDD | 3.3V / VDD (power header) |
| GND | ground | GND | GND |
| DIN | SPI MOSI | P1.13 | D11 |
| CLK | SPI SCK | P1.15 | D13 |
| CS | chip select (active low) | P1.12 | D10 |
| DC | data / command | P1.11 | D9 |
| RST | reset (active low) | P1.10 | D8 |
| BUSY | busy (high while updating) | P1.14 | D12 |
| PWR (only on some module revisions) | module power enable | VDD | |

Buttons and LEDs are on the DK, nothing to wire:

| DK button | Pin (active low) | Function |
|---|---|---|
| Button 1 | P0.11 | Up (hold: repeats after 0.6 s, every 0.2 s) |
| Button 2 | P0.12 | Down (same repeat) |
| Button 3 | P0.24 | Sync; **hold 1 s: next book slot** (the product's only slot control) |
| Button 4 | P0.25 | Next book slot (DK convenience only) |

The pins avoid the DK's LEDs (P0.13-P0.16), buttons, UART (P0.05-P0.08), QSPI flash
(P0.17, P0.19-P0.23) and the 32 kHz crystal (P0.00/P0.01). The Arduino labels are from the DK's
documented pin map; check them against the board silkscreen before plugging in.

## Build and flash

```sh
nix develop               # rustup (pinned toolchain), libclang for nrf-sdc bindgen, probe-rs
cd firmware
cargo build --release     # the DK build: BLE, defmt over RTT
cargo run --release       # flash over the DK's USB (on-board J-Link) and stream defmt logs
```

- Plug the DK's USB into the J-Link port (not the nRF USB port) with the power switch on.
- `probe-rs` needs USB access to the J-Link; on NixOS add the probe-rs udev rules
  (`services.udev.packages = [ pkgs.probe-rs-tools ];`) or run once as root.
- Without `nix develop`, set `LIBCLANG_PATH` to a directory containing `libclang.so`
  (`nix build nixpkgs#llvmPackages.libclang.lib`).
- Log level: `DEFMT_LOG` in `.cargo/config.toml` (default `info`).

`firmware/` is its own Cargo workspace (own `Cargo.lock`, excluded from the root workspace), so
root `cargo test` never builds it for the host.

Release build size (`llvm-size`): **text 178 472 B + data 14 352 B = ~188 KiB of flash**
(880 KiB available to code), **data 14 352 B + bss 70 088 B = ~82 KiB of static RAM** of 256 KiB;
the rest is stack. The largest item is the 4096-event log (48 KiB).

### Crates

embassy-nrf 0.11, embassy-executor 0.10, embassy-time 0.5, embassy-sync 0.8 (0.9 is out, but
nrf-sdc 0.4 and trouble-host 0.8 still use 0.8), trouble-host 0.8, nrf-sdc 0.4, nrf-mpsl 0.4,
bt-hci 0.10, sequential-storage 8, embedded-graphics 0.8, defmt 1, defmt-rtt 1, panic-probe 1.
This is the combination of the trouble-host 0.8.0 release's nRF52 examples.

## What runs

| Task | Does |
|---|---|
| `buttons` | Sleeps on GPIO SENSE (PORT event), debounces 20 ms, feeds `ButtonDecoder`; wakes on its deadline for long press / repeat |
| `app` | Owns the `Bookmark<4096>`; applies inputs, saves to flash, reads VDD (SAADC) before each sync, publishes the view |
| `display` | Renders the newest view, partial update per change, full every 6th and at least daily (wakes itself), deep sleep in between; rapid changes coalesce |
| `ble` | Radio off until a Sync press; then the sync below |
| `mpsl` | Nordic's protocol service layer (radio timing, clock, flash scheduling) |

Everything else is the executor's WFE sleep. The clock is `clock_floor + seconds since boot`
(32.768 kHz crystal), so saved events keep their spacing across resets.

**Flash** (top 144 KiB, see `memory.x`): a `sequential-storage` queue of 11-byte events
(128 KiB, 32 pages) and a map with one 17-byte header (16 KiB). A page turn appends one event
and rewrites the header; an Ack pops events (or erases the queue if all were acknowledged).
Both rotate through their pages (wear levelling). Writes go through `nrf-mpsl`'s `Flash`, which
fits them between radio events.

**Screen**: `BOOK n` and a battery icon on top, the page number as 100 px seven-segment digits,
and at the bottom the sync state (`SEARCHING`, `CONNECTED`, `SYNCING`, `SYNCED`, `SYNC FAILED`,
`LOW BATTERY` below 15 %) and the count of events not yet synced (`!` before it if events were
dropped).

## BLE GATT

Device name `SyncMark`. Advertising (20-30 ms interval, 60 s after a Sync press) carries the flags,
the service UUID and the name. No pairing or bonding.

| | UUID | Properties | Value |
|---|---|---|---|
| SyncMark service | `5b1d0001-6a1f-4c3e-9c2b-53796e634d6b` | | |
| `frames` | `5b1d0002-6a1f-4c3e-9c2b-53796e634d6b` | notify | one frame per notification, <= 244 bytes |
| `control` | `5b1d0003-6a1f-4c3e-9c2b-53796e634d6b` | write (with response) | one control message, 2-4 bytes |

Frames (bookmark to phone, `syncmark_core::protocol`, little endian, protocol version 2):

- Status `[2, 1, slot u8, pages [u16; 4], now_s u32, pending u16, dropped u16, resets u8, battery_mv u16]` (22 bytes)
- Events `[2, 2, count u8, count x (slot u8, page u16, start_s u32, duration_s u32)]` (up to 21 events, 234 bytes)

Control messages (phone to bookmark, `protocol::Control`):

- Ack `[2, 3, count u16]`: the phone stored the first `count` events (`Accepted::ack`).
- SyncFailed `[2, 4]`: keep everything.

Events per frame follow the ATT MTU (`protocol::events_per_frame(mtu - 3)`): 21 at MTU 247,
fewer on a smaller MTU. The default MTU 23 cannot carry a Status frame, so **the phone must
negotiate a larger MTU** (Android: `requestMtu(247)`; iOS negotiates by itself).

```mermaid
sequenceDiagram
    actor Reader
    participant B as Bookmark
    participant P as Phone app
    Reader->>B: short press Sync
    B->>B: advertise "SyncMark" (up to 60 s), screen SEARCHING
    P->>B: connect, MTU exchange (247)
    B->>P: request data length 251, 2M PHY
    P->>B: enable notifications on frames (CCCD)
    B->>B: read battery, start_sync(now): close the open page interval
    B-->>P: notify Status (pending = N)
    B-->>P: notify Events x ceil(N / 21)
    P->>P: SyncReceiver completes, Companion::accept, save state
    P->>B: write control Ack{count}
    B->>B: drop the first count events, screen SYNCED, save
    B->>P: disconnect
```

Timeouts end the sync as SyncFailed (events kept, screen `SYNC FAILED`): no connection within
60 s, no subscription within 20 s of connecting, no answer within 30 s of the last frame, or a
disconnect. Page turns during a sync are kept for the next one.

## Simulation (Renode)

```sh
cd firmware
cargo build-sim                                   # alias: --no-default-features --features sim, target/sim
nix shell nixpkgs#renode -c renode renode/syncmark.resc   # interactive: start, then e.g.
#   gpio0.button_up Press / gpio0.button_up Release   (button_down, button_sync, button_slot)

# The Robot Framework suite (6 tests, ~35 s):
nix shell --impure --expr 'let pkgs = (builtins.getFlake "nixpkgs").legacyPackages.${builtins.currentSystem};
  in pkgs.buildEnv { name = "renode-test"; paths = [ pkgs.renode
       (pkgs.python3.withPackages (p: with p; [ robotframework psutil pyyaml telnetlib3 ])) ]; }' \
  -c renode-test renode/syncmark.robot
```

The `sim` build is the same firmware minus the radio: logs are text on UARTE0 (P0.06), and a
loopback task stands in for the phone (logs each frame as hex and acks everything). Tested in
Renode 1.17.0: five Up presses reach page 6, a held Up repeats, a long Sync press and button 4
switch slot, a Sync produces the expected Status / Events frames and the ack clears the log,
a full refresh follows five partials, and pages and events survive `machine Reset`.

Renode's nRF52840 model lacks some peripherals, so the sim build swaps in stand-ins:

| Renode gap | Sim stand-in | DK build |
|---|---|---|
| No NVMC | `SimFlash`: writes Renode's flash memory directly (stored inverted so zero-filled memory reads as erased) | `nrf-mpsl` `Flash` |
| GPIO has no LATCH / DETECTMODE, so SENSE wakeups never fire | buttons and BUSY polled every 5 ms | PORT-event wakeups, no polling |
| SPI model has no EasyDMA (SPIM) | `NullSpi` sink | SPIM2 at 8 MHz |
| No SAADC | fixed 3700 mV | SAADC on VDD |
| BLE radio support is partial | loopback link, no SoftDevice Controller | TrouBLE + SDC |

## What is not verified

Nothing here has run on hardware. In particular:

- **BLE end to end**: SoftDevice Controller setup (the 8 KiB memory size is a guess; the builder
  logs the exact need), MPSL on the 32 kHz crystal, advertising, connection, notifications, DLE /
  2M PHY / MTU 247, and interop with real iOS / Android stacks. The phone app has no BLE code yet.
- **Interrupt priorities** next to MPSL (GPIOTE and RTC at P2, SPIM and SAADC at P3).
- **Flash through MPSL** with `sequential-storage` (timing while the radio is active), and the
  sizing (32 queue pages for 4096 events).
- **The panel**: the SSD1681 command sequence, the built-in partial waveform (`0xFF`; Waveshare's
  own code loads a custom LUT instead), image orientation (it may come out mirrored or rotated),
  BUSY behaviour and 8 MHz SPI over jumper wires. Ghosting after 5 partials is untested.
- **SAADC** VDD reading and its calibration.
- **Power**: GPIO SENSE wakeups, real sleep current and per-action charge (measure with the PPK2
  as in `hardware/prototype-bom.md`).
- **The daily full refresh** timer (the policy is unit-tested; the 24 h wake is not).

## Open questions

- **Security**: no pairing. Anyone within range during the 60 s window can connect, read the
  pages and times, and write an Ack that deletes unsynced events. Pairing with a bond to the
  phone (TrouBLE's `security` feature) is probably wanted before daily use.
- The Flutter app needs the BLE side: scan for the service UUID, request MTU 247, subscribe to
  `frames`, feed `SyncReceiver`, save, then write `Control::Ack { count: accepted.ack }`.
- Which Waveshare revision arrives (V2 / SSD1681, PWR pin or not), and whether its built-in
  partial waveform is clean enough or a custom LUT is needed.
- Custom board: read the battery on `VddhDiv5Input` instead of VDD; gate the panel rail (errata
  202, `hardware/parts.md`).
- The 4096-event log costs 48 KiB of RAM plus 128 KiB of flash; fine on the nRF52840, but worth
  revisiting if the MCU changes.
