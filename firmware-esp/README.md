# SyncMark firmware for the Xteink X4 (`board-x4`)

The SyncMark bookmark firmware on an **Xteink X4** e-reader. The X4 has an ESP32-C3, a 4.26"
e-paper panel, buttons, a battery and USB-C, so the whole chain (buttons, e-paper, flash, BLE
pairing, sync with the phone app, BookOrbit) can be tested on hardware the owner already has.
Building a SyncMark is not needed for this.

> **Status: builds, passes clippy and the host tests; it has never run on an X4.** Read
> [Before you flash](#before-you-flash) and [What is not verified](#what-is-not-verified) first.
> **Back up the stock flash before anything else** ([step 2](#2-back-up-the-whole-16-mib-flash)).

| | |
|---|---|
| MCU | ESP32-C3 (RISC-V `riscv32imc`, 160 MHz, ~400 KiB SRAM, no PSRAM), 16 MiB SPI flash (W25Q128, **DIO mode**) |
| Panel | 4.26" 800 x 480, Good Display GDEQ0426T82, SSD1677 controller; shown in portrait (480 x 800) |
| Radio | the C3's BLE controller through esp-radio, with TrouBLE as the host (the same host code as the nRF boards) |
| USB | the C3's built-in USB-Serial-JTAG (GPIO18 / GPIO19): flashing **and** log output, no case opening |
| Image | 512 704 bytes (7.8 % of the 6.25 MiB `app0` slot); static RAM 177 KiB `.bss` + 8 KiB `.data`, 64 KiB heap reclaimed from the bootloader + 16 KiB, ~96 KiB left for the stack |

## Contents

- [Crate structure and versions](#crate-structure-and-versions)
- [Pinout](#pinout) (with sources and disagreements)
- [Buttons](#buttons)
- [Display](#display)
- [Flash layout](#flash-layout)
- [Battery and power](#battery-and-power)
- [Logs, USB and the ROM bootloader](#logs-usb-and-the-rom-bootloader)
- [Flashing guide](#flashing-guide): back up, flash, restore, back to stock or CrossPoint
- [First-run checklist](#first-run-checklist)
- [Tests and simulation](#tests-and-simulation)
- [What is not verified](#what-is-not-verified)

## Crate structure and versions

`firmware-esp/` is a sibling of `firmware/`, not a feature of it. The nRF crate is built around
embassy-nrf, cortex-m-rt, nrf-sdc / MPSL and a generated `memory.x`. The ESP32-C3 needs esp-hal,
esp-rtos (executor and time driver), esp-radio (BLE controller), esp-hal's `linkall.x`, and
another target. One crate with both would be all `cfg`s. So this crate has its own workspace and
lockfile, like `firmware/`, and is excluded from the root workspace.

**No application logic is duplicated.** `src/main.rs` compiles the nRF crate's
chip-independent modules into this crate with `#[path]`:

| Shared file (`../firmware/src/`) | What it is | What this crate provides for it |
|---|---|---|
| `app.rs` | the app task: inputs, sync session, pairing, saving | `battery::Battery`, `display::VIEW`, `Flash` |
| `ble.rs` | TrouBLE GATT server, advertising, LESC passkey pairing, `LinkGuard`, sync flow | `BleController` = `ExternalController<BleConnector, 20>` |
| `storage.rs` | `sequential-storage` queue + map (events, header, bond) | `board::LAYOUT` (= `syncmark_core::layout::X4`), `Flash` |
| `clock.rs`, `log.rs` | bookmark clock, `info!` / `warn!` | `textlog::log` |

The GATT service and characteristic UUIDs, the frame format, the control messages and the
security rules come from the same source, so the phone app works unchanged. The security rules
are: LESC passkey with IO capability DisplayOnly, one bond, and frames and acks only on a link
encrypted with that bond. The nRF crate changed in one place to allow the sharing: `ble.rs` names
its controller `crate::BleController` instead of `nrf_sdc::SoftdeviceController`.

X4-only code:

| File | What |
|---|---|
| `src/main.rs` | init order: power latch, microSD deselect, heap, esp-rtos, flash check, restore, display, ADC, buttons, app, BLE |
| `src/board.rs` | pin table, `LAYOUT`, SPI clock, battery divider |
| `src/flash.rs` | esp-storage wrapped in a **fence**: writes and erases only inside SyncMark's region, and only if the partition table checks out |
| `src/analog.rs`, `src/battery.rs` | ADC1, shared by the button ladders and the battery |
| `src/buttons.rs` | ladder poll, then `syncmark_core::ladder`, then `ButtonDecoder`, plus the power button |
| `src/display.rs` | SSD1677 task (`syncmark_display::ssd1677` + `screen426`) |
| `src/power.rs` | battery latch (GPIO13), switch off, deep sleep on USB power |
| `src/textlog.rs` | log lines over USB-Serial-JTAG |

The pure logic is host-tested in the shared crates. In `syncmark-core`: the `ladder` thresholds
and mapping, the `esp_partition` check and the `layout::X4` map. In `syncmark-display`: `ssd1677`
and `screen426`.

**Versions**: esp-hal 1.2.3, esp-rtos 0.4.0 (`embassy`, `esp-radio`, `esp-alloc`), esp-radio
1.0.0-beta.1 (`ble`), esp-storage 0.10, esp-bootloader-esp-idf 0.6, esp-println 0.18
(`jtag-serial`), esp-backtrace 0.20, esp-alloc 0.11. Shared with the nRF firmware:
trouble-host 0.8.0, bt-hci 0.10, embassy-executor 0.10, embassy-time 0.5, embassy-sync 0.8,
sequential-storage 8.

These are the newest releases that build with the repository's pinned Rust 1.99.1. The esp-hal
1.3 family (esp-hal 1.3.0, esp-rtos 0.5, esp-radio 1.0.0-rc.0, December 2026) requires rustc
1.100. TrouBLE 0.8's own ESP32 examples use the earlier esp-radio 1.0.0-beta.0 the same way, and
esp-radio's `BleConnector` implements `bt-hci-transport`, which bt-hci 0.10 uses.

```sh
nix develop          # at the repo root: rustup (pinned 1.99.1, riscv32imc target), espflash
cd firmware-esp
cargo build --release        # -> target/riscv32imc-unknown-none-elf/release/syncmark-x4
cargo clippy --release
```

## Pinout

Four sources, cross-checked:

- **ADA**: Adafruit, [CircuitPython on the Xteink X4 eReader: Pinouts](https://learn.adafruit.com/circuitpython-on-the-xteink-x4-ereader/pinouts).
- **CPY**: CircuitPython's [`ports/espressif/boards/xteink_x4`](https://github.com/adafruit/circuitpython/tree/main/ports/espressif/boards/xteink_x4).
- **XP**: [CrossPoint Reader](https://github.com/crosspoint-reader/crosspoint-reader), formerly
  `daveallie/crosspoint-reader`, branch `develop`. Its hardware code now lives in the
  [FreeInk SDK](https://github.com/Free-Ink/freeink-sdk) submodule (board profile `XTEINK_X4`).
- **SCH**: a community reverse-engineered schematic, [sunwoods/Xteink-X4](https://github.com/sunwoods/Xteink-X4).

The older [open-x4 community SDK](https://github.com/open-x4-epaper/community-sdk) agrees on
everything it covers.

| Signal | GPIO | Agreement |
|---|---|---|
| Panel SCLK / MOSI | 8 / 10 | all four |
| Panel CS | 21 | all four (it is also U0TXD) |
| Panel DC / RST / BUSY | 4 / 5 / 6 | all four. BUSY is active high (CPY `busy_state = true`, XP `ActiveHigh`) |
| microSD CS | 12 | all four. The card shares SCLK / MOSI with the panel; MISO is GPIO7 |
| Button ladder 1: Back, Confirm, Left, Right | 1 (ADC1_CH1) | all four |
| Button ladder 2: Side Up, Side Down | 2 (ADC1_CH2) | all four. ADA's page labels it `BUTTON_ADC_1`, a typo |
| Power button | 3, active low, pull-up | CPY, ADA, XP. **SCH does not show it connected.** |
| Battery | 0 (ADC1_CH0), 10k / 10k divider | all four (XP multiplier 2.0, SCH R5 / R1 10 kOhm) |
| USB present | 20, high with USB | XP (`usbDetect`, "USB connection detection"). ADA calls it "charging"; circuit not traced |
| Battery power latch | 13 | **XP and SCH only**: GPIO13 and VBUS are diode-ORed into the battery switch |
| USB D- / D+ | 18 / 19 | implied by the C3's USB-Serial-JTAG. No X4 source names them |
| GPIO9 (BOOT strap) | none | **no BOOT button**: no source maps one, and SCH shows GPIO9 unconnected |

Disagreements:

- **Display SPI clock**: GxEPD2 uses 10 MHz. CircuitPython and the community SDK use 40 MHz.
  Current CrossPoint uses 16 MHz by default and 40 MHz only as an opt-in "overclock". This
  firmware uses **16 MHz**.
- **SSD1677 bytes**: see [Display](#display).

Flash mode must stay **DIO**. GPIO12 and GPIO13 are the flash's HD and WP lines in QIO mode, and
the X4 uses them for the microSD CS and the power latch. CPY `dio` and XP `flash_mode = dio`
agree. The runner passes `--flash-mode dio`.

## Buttons

The buttons are resistor ladders, not one GPIO each. Six buttons share two ADC pins, and one
pin can only tell **one button at a time**: two presses on a ladder read as the lower one. The
thresholds are CrossPoint's, measured on real devices: Back > 3100, Confirm > 2090, Left > 750,
Right below that, Side Up > 1120, Side Down below that, and no button above 3900, in raw
12-bit at 11 dB. They live in `syncmark_core::ladder`. The ladders are polled every 10 ms, and a
change counts after 3 equal readings. That debounce covers the release of a button, when the
pin rises through the other buttons' bands.

| SyncMark | X4 (CrossPoint's default page-turn buttons) |
|---|---|
| **Up**: next page, hold to repeat | **Right** (front) **or Side Down** |
| **Down**: previous page | **Left** (front) **or Side Up** |
| **Sync** (hold 1 s: next book slot) | **Confirm** (front) |
| **Pairing**: hold Up + Down 5 s | **Right + Side Up** (or Left + Side Down) |
| Switch off | hold **Power** 2 s |
| **Jump** to the ebook's page (only while the ebook is ahead) | hold **Back** 1 s |

Jump is a hold, not a press: releasing any other key on the first ladder passes through Back's
band on the way up, and a jump moves the page. It turns the bookmark straight to the page the
phone last reported for the ebook (`RemotePage`), logging the time on the page it leaves, as a
page turn does. While the ebook is not ahead it does nothing (`jump: ebook not ahead`).

The front buttons, from the left, are Back, Confirm, Left and Right. The side buttons are on the
right edge, and Side Up is the upper one (CrossPoint `USER_GUIDE.md`). The core's gestures are
unchanged. The only X4 twist is that the pairing chord must use one button from each ladder.
Right + Left would read as Right alone, and Side Up + Side Down as Side Down alone. The screen
names the gesture: "Hold RIGHT + SIDE UP for 5 s to pair", and two help lines at the bottom.

## Display

This is `syncmark_display::ssd1677` plus `screen426`. The driver works like the SSD1681 one:
each update is a hardware reset, then configuration, both RAM banks, the waveform, and deep
sleep mode 1. The `Panel` trait and the SPI / BUSY handling (`bus.rs`) are shared by the two
drivers.

| Step | Bytes | Sources |
|---|---|---|
| reset | RST low 10 ms, high 10 ms, then `12` | FreeInk; the community SDK uses 20 / 2 / 20 ms |
| setup | `18 80`, `0C AE C7 C3 C0 80`, `01 DF 01 02`, `11 01`, `44 00 00 1F 03`, `45 DF 01 00 00`, cursor `4E 00 00` / `4F DF 01` | GxEPD2 = FreeInk; the community SDK and CircuitPython end `0C` with `40` |
| full refresh | `3C 01`, `24` new, `26` new, `21 40 00`, `22 F7`, `20` (**3.9-4.1 s** measured on an X4, flashing) | GxEPD2, CircuitPython |
| partial refresh | `3C C0`, `24` new, `26` **previous**, `21 00 00`, `22 FC`, `20`, then `22 83`, `20` (power off): **753 ms** measured, no flash | GxEPD2 sequence, FreeInk border |
| sleep | `10 01` | GxEPD2, CircuitPython, community SDK (FreeInk uses `10 03`) |

The panel's gates are reversed, so data entry `0x01` (X up, Y down) with the Y window 479..0
puts the first row sent at the top. The framebuffer is 800 x 480, 100 bytes per row, MSB first,
1 = white.

The portrait view maps to it with CrossPoint's default 90-degree clockwise mapping,
`native = (y, 479 - x)`. With that mapping the front buttons are at the bottom of the screen.

The partial refresh is the controller's differential waveform (mode 2, `22 FC`) over the whole
800 x 480 window, with RED RAM holding the image on the glass: only pixels that change are
driven, so it does not flash. Both banks are sent in full (2 x 48 000 bytes at 16 MHz, ~50 ms);
a smaller window would save SPI time, not refresh time.

When the panel updates (`syncmark_core::refresh::RefreshPolicy`, `src/display.rs`):

- **Only when the image changes.** Each view is rendered (~18 ms) and compared with the image on
  the glass; an identical one is not drawn (`display: unchanged, no refresh`).
- **Partial** for every change: a page turn is one partial.
- **Full** (it flashes) at boot, after `PARTIALS_BEFORE_FULL_426` = 15 partials, and at least once
  a day. A full refresh owed to the count waits for the next change. The 1.54" boards keep 5, as
  their panel's spec asks.
- **A sync is two partials**: `SYNCING` when the Sync press starts the search (searching,
  connected and sending all read the same), then the result (`SYNCED` or `SYNC FAILED`, with the
  ebook state), drawn when the phone's answer arrives. Titles and ebook pages that arrive during
  the sync are drawn with the answer; the link going down after it changes nothing.
- Nothing redraws on a timer except the daily full refresh. The battery is read at boot and at a
  sync, and its percent is drawn with the next change.

Measured on an X4 with the `serial-keys` hook (see [Tests](#tests-and-simulation)), same scripted
input before and after: 12 page turns 3 s apart went from 10 partials + 2 full refreshes to 12
partials; a sync went from 5 updates (4 partials and a full) to 2 partials.

Layout, in portrait 480 x 800:

- top: `BOOK n OF 4`, the battery percent and icon, the book's title;
- middle: `PAGE` and the page number as four 84 x 230 seven-segment digits;
- below: the status in 3x text (`SYNCING`, `SYNCED`, `SYNC FAILED`, `LOW BATTERY`), what to do
  next, and `n TO SYNC` (`!` if events were dropped) or `IN SYNC WITH EBOOK`;
- bottom: each front button's job above it, the side buttons' at the right edge.

**The ebook.** After a sync the phone sends, per slot, where the ebook is as a paper page
(`protocol::RemotePage`); the bookmark keeps it in flash (map key 24 + slot, beside the titles)
and compares it with the slot's page on every redraw:

- ebook ahead: a framed box replaces the next step, `EBOOK 63 PAGES AHEAD` and `GO TO PAGE`
  with the ebook's page in 60 px digits, and Back is labelled `JUMP` / `hold 1 s`. Turning the
  pages (or the jump) to it clears the box;
- ebook on the paper page and nothing waiting to sync: a check mark and `IN SYNC WITH EBOOK`;
- otherwise (pages turned since the sync, the ebook behind, or no ebook page known) nothing.

Images: `SCREEN426_BMP=<dir> cargo test -p syncmark-display screen426_bmp -- --ignored` writes
every state as a BMP.

The pairing screen shows `PAIR PHONE`, instructions, and the 6-digit passkey as 60 x 130 digits.

Preview the screens as ASCII art:
`cargo test -p syncmark-display screen426_preview -- --ignored --nocapture`.

## Flash layout

The partition table is the stock and CrossPoint one, unchanged (`partitions-x4.csv`, CrossPoint's
`partitions.csv`). CrossPoint's web flasher recognises an X4 by this table, so keeping it leaves
every way back open.

| Range | Partition | Used by SyncMark |
|---|---|---|
| 0x000000..0x008000 | ESP-IDF 2nd-stage bootloader | `espflash flash` writes its bundled ESP-IDF bootloader here |
| 0x008000..0x009000 | partition table | written by `espflash flash` (same table as stock) |
| 0x009000..0x00E000 | `nvs` | no |
| 0x00E000..0x010000 | `otadata` | **erased** when flashing (`--erase-parts otadata`), so the bootloader boots `app0` |
| 0x010000..0x650000 | `app0` (ota_0) | **the SyncMark image** (~0.5 MiB used) |
| 0x650000..0xC90000 | `app1` (ota_1) | no; this is the stock / CrossPoint OTA slot |
| 0xC90000..0xCB0000 | `spiffs` | **storage: event queue** (128 KiB, 32 sectors) |
| 0xCB0000..0xCB4000 | `spiffs` | **storage: header + bond map** (16 KiB, 4 sectors) |
| 0xCB4000..0xFF0000 | `spiffs` | no |
| 0xFF0000..0x1000000 | `coredump` | no |

The record formats are the nRF ones (`syncmark_core::persist`), with the same `sequential-storage`
queue and map and the same sizes.

Three checks keep the storage where it belongs:

1. **Build time**: `layout::X4.check()`, in `build.rs` and as a compile-time assertion. The
   storage must not overlap `app0`, the bootloader, the partition table, `nvs`, `otadata`,
   `app1` or `coredump`.
2. **Boot time**: the firmware reads the partition table at 0x8000 before it writes anything
   (`syncmark_core::esp_partition::check_storage`). The storage must lie inside one data
   partition and clear of every app partition, and an app partition must start at 0x10000. If
   that fails (for example a default espflash table, whose `factory` app spans the whole flash),
   the log says `flash: ...; NOT saving anything`. The bookmark then runs without persistence
   and writes nothing.
3. **Every write**: `flash.rs` refuses any write or erase outside 0xC90000..0xCB4000.

Host tests check the layout against the CSV, and against the binary that espflash 4.7.0 makes
from it (`crates/syncmark-core/testdata/x4-partitions.bin`).

## Battery and power

**Battery**: the voltage is read on GPIO0 through the ADC (11 dB, esp-hal curve calibration),
averaged over 8 samples and doubled for the 10k / 10k divider. It is read at boot and before each
sync, as on the nRF boards, and shown as a percent and an icon. It goes to the phone in the
Status frame.

**Power latch.** The X4 can switch its battery off. Per the schematic and CrossPoint, GPIO13 and
USB power drive the battery switch through diodes. CrossPoint drives GPIO13 high first thing at
boot and low to power off. FreeInk notes that most units also latch while the power button is
pressed, but at least one revision needs the pin. This firmware does the same as CrossPoint:
GPIO13 goes high in the first lines of `main` and stays high.

**Switch off**: hold **Power for 2 s**. The firmware waits for any refresh and any flash write
to finish and for the button to be released, then drives GPIO13 low.

- On battery that removes power. The e-paper keeps showing the page. **Press Power** to switch
  on again: a cold boot that restores the saved state.
- On USB power the board stays powered, so the firmware enters deep sleep with the power button
  (GPIO3, an RTC pad, wake on low) as the wake source. The USB serial port disappears while it
  sleeps. Press Power to wake it.

Nothing else sleeps. Between events the CPU idles in WFI with no light sleep, because light sleep
would interrupt the USB-Serial-JTAG. Expect hours to a day or two on the 650 mAh cell (not
measured), so switch it off between tests.

## Logs, USB and the ROM bootloader

Logs are text lines, `[seconds.millis] LEVEL message`, the same as the EN04 and Renode builds.
They go over the USB-Serial-JTAG through esp-println. When nothing reads the port, output is
dropped after a short timeout, never waited for. Panics are printed by esp-backtrace, then the
firmware halts. Read the logs with `espflash monitor --chip esp32c3`, which resets the chip so
you see the boot banner.

**The firmware never touches GPIO18 or GPIO19**, and never reconfigures or disables the
USB-Serial-JTAG. The USB-Serial-JTAG is a fixed hardware block. esptool and espflash reset the
chip into the **ROM download mode** through it with the `usb-reset` sequence. This works in
hardware, independent of the firmware: it works if the firmware hangs, panics, or is erased.
Three conditions apply:

- **The chip must be powered and not in deep sleep.** If the bookmark was switched off, press
  Power (USB plugged in) to wake it, then run the espflash command. The stock firmware also
  powers the USB off in its sleep. Wake it before connecting, as CrossPoint's README says.
- **USB flashing must not be locked.** CrossPoint's README warns that "some Xteink units
  purchased from third-party stores (e.g. AliExpress) ship with USB flashing locked from the
  factory". `espflash board-info` in [step 1](#1-check-the-device-answers) tells you. **Stop if it
  fails.** Unlocking (CrossPoint's OTA "Xteink Unlocker") is out of scope here.
- **Use a USB-C data cable.**

**If auto-reset ever fails**, the X4 has no BOOT button. GPIO9, the download strap, is not wired
to anything, so the usual "hold BOOT and press RESET" is not available without opening the case
and soldering. Instead:

- try again with `--before usb-reset`;
- unplug, press Power to wake, re-plug, and retry;
- use the **Reset** button on the right side (it resets CHIP_EN) right before the command.

Because the reset into download mode is in hardware, no firmware state can lock the owner out,
apart from being off or asleep.

Watch out: a terminal that toggles DTR and RTS on open, such as `picocom` without
`--lower-dtr --lower-rts` or the Arduino monitor, can reset the C3 or hold it in download mode.
Use `espflash monitor`.

## Flashing guide

Everything runs from the repo's dev shell, which has espflash 4.7.0 from nixpkgs:

```sh
cd <repo> && nix develop && cd firmware-esp
```

On Linux the X4 appears as `/dev/ttyACM0`, with USB ID `303a:1001` (Espressif USB JTAG/serial
debug unit). Add `--port /dev/ttyACM0` to the commands below if espflash asks. Your user needs
access to the port: NixOS `users.users.<you>.extraGroups = [ "dialout" ];`, or a udev rule for
`303a:1001`.

### Before you flash

- Charge the X4 a little, wake it (press Power), and plug in USB-C (data cable).
- Do not unplug or let it sleep during a write. A write interrupted in `app0` is fixable: flash
  again. A write interrupted in the bootloader is fixable too, because download mode is in ROM.
  The restore below needs only the ROM.
- Keep the backup file somewhere safe, off this machine as well.

### 1. Check the device answers

```sh
espflash board-info --chip esp32c3
```

Expect `Chip type: esp32c3`, `Flash size: 16MB` and a MAC address. If it fails, the unit may be
USB-locked: stop here, see [Logs, USB and the ROM bootloader](#logs-usb-and-the-rom-bootloader).

### 2. Back up the whole 16 MiB flash

```sh
espflash read-flash --chip esp32c3 0 0x1000000 x4-stock-backup.bin
```

The arguments are `<ADDRESS> <SIZE> <FILE>`, from espflash 4.7.0's `read-flash --help`; hex is
accepted. At the default speed this takes several minutes. Then verify it against the device:

```sh
espflash checksum-md5 --chip esp32c3 0 0x1000000   # MD5 the chip computes
md5sum x4-stock-backup.bin                           # must be the same
ls -l x4-stock-backup.bin                            # 16777216 bytes
```

With esptool instead (v5 syntax; v4 writes `read_flash`), which is what Adafruit's guide uses:

```sh
esptool --chip esp32c3 --port /dev/ttyACM0 read-flash 0 0x1000000 x4-stock-backup.bin
```

Optional: also keep `espflash read-flash --chip esp32c3 0x8000 0x1000 x4-partition-table.bin`
and `espflash partition-table x4-partition-table.bin`. The second prints the stock table, which
should match `partitions-x4.csv`. If it does not, tell the developers before flashing. The
firmware would refuse to use its storage anyway, but the layout assumption would be wrong.

### 3. Flash SyncMark

```sh
cargo run --release
# which runs (see .cargo/config.toml):
#   espflash flash --chip esp32c3 --flash-mode dio --flash-size 16mb \
#     --partition-table partitions-x4.csv --erase-parts otadata --monitor \
#     target/riscv32imc-unknown-none-elf/release/syncmark-x4
```

espflash writes three things:

- its ESP-IDF 2nd-stage bootloader at 0x0;
- the X4 partition table at 0x8000, the same as stock;
- the image into `app0` at 0x10000.

It also erases `otadata`, so the bootloader boots `app0` even if the stock firmware had switched
to `app1`. Then it opens the serial monitor. `nvs`, `app1`, the rest of `spiffs` and `coredump`
are not touched.

To write only the app and keep the stock bootloader (as CrossPoint's own instructions do with
`esptool write_flash 0x10000 firmware.bin`):

```sh
espflash save-image --chip esp32c3 --flash-mode dio --flash-size 16mb \
  --partition-table partitions-x4.csv target/riscv32imc-unknown-none-elf/release/syncmark-x4 syncmark-x4.bin
espflash write-bin --chip esp32c3 0x10000 syncmark-x4.bin
espflash erase-parts --chip esp32c3 --partition-table partitions-x4.csv otadata
```

This path is **unverified**: it is not known which ESP-IDF version built the stock bootloader,
and so whether it loads an esp-hal app image. The first path is the default for that reason.

### 4. Restore the stock firmware (from the backup)

```sh
espflash write-bin --chip esp32c3 0 x4-stock-backup.bin
```

This writes all 16 MiB back: bootloader, table, `otadata`, both app slots, `spiffs` and
`coredump`. The device is then exactly as it was, including the stock firmware's settings.
Verify it with `checksum-md5` as in step 2. With esptool:
`esptool --chip esp32c3 --port /dev/ttyACM0 write-flash 0 x4-stock-backup.bin`.

### 5. Or go to CrossPoint

- Use CrossPoint's web flasher. The partition table is the stock one, so it recognises the
  device.
- Or follow CrossPoint's README:
  `esptool --chip esp32c3 --port /dev/ttyACM0 --baud 921600 write_flash 0x10000 firmware.bin`,
  then `espflash erase-parts --chip esp32c3 --partition-table partitions-x4.csv otadata`, so
  `app0` boots.
- CrossPoint does not use 0xC90000..0xCB4000 as far as its sources show. Whatever SyncMark left
  in `spiffs` is unused there. To clear it anyway:
  `espflash erase-region --chip esp32c3 0xC90000 0x24000`.

Returning to SyncMark later is step 3 again. The bookmark state survives in `spiffs` unless
something erased it.

## First-run checklist

Do these in order. Each step names what to look for in `espflash monitor --chip esp32c3`.

1. **Boot banner**: `SyncMark firmware 0.1.0 on the Xteink X4 (reset: Some(...))`, then
   `power: USB connected`, `flash: app0 10000..650000, storage c90000..cb4000`,
   `flash: partition table checked, storage enabled` (**if it says `NOT saving anything`,
   stop**: copy the log for the developers), `paired phone: none`,
   `restored: fresh start (page 1 slot 1, ...)`.
2. **Display**: within about 2 s, `display: full refresh (… ms)`. The panel shows `BOOK 1`,
   `PAGE`, a large `1` and the help lines. It should be upright with the front buttons below the
   text. If it is upside down or mirrored, report it: the portrait mapping is a one-line change in
   `screen426`. Check the battery percent against the stock firmware's.
3. **Buttons**: press each once, with a partial refresh each time (`display: partial refresh`).
   - Right: `up: page 2 slot 1 sync idle pending 1`.
   - Left: `down: page 1 ...`.
   - Side Down: `up: page 2`.
   - Side Up: `down: page 1`.
   - Hold Right: it repeats after 0.6 s.
   - Hold Confirm 1 s: `next-slot: ... slot 2`.
   - Short Confirm with no phone paired: the `NOT PAIRED` screen with the gesture for 5 s.
   - Hold Back 1 s: `jump: ebook not ahead ...` (no ebook page known yet).
   - After 15 partials comes a full refresh.
4. **State survives a reboot**: turn to page 7, wait for the log line, press the Reset button (or
   unplug, hold Power 2 s, press Power). Expect `restored: saved state (page 7 slot 2, N events,
   ...)` and the same page on screen.
5. **Pairing with the phone app**:
   - Hold **Right + Side Up** for 5 s: `pair: bond cleared, pairing mode`, `ble: advertising`,
     and the `PAIR PHONE` screen.
   - In the app, go to Device > Pair. The phone connects (`ble: connected`) and starts LE Secure
     Connections. The X4 shows a **6-digit passkey** (`ble: passkey on screen`). Type it into the
     phone's system prompt.
   - Expect `ble: paired`, `pair: bond saved`, and `PAIRED` for 5 s.
   - Reboot, and expect `paired phone: yes` and `ble: bonded phone restored`.
6. **A sync reaching BookOrbit**:
   - Turn a few pages, a few seconds apart (gaps under 3 s are not counted as reading).
   - A short Confirm press: `sync requested`, `SYNCING`, then
     `ble: bonded phone, link encrypted`, `ble: ATT MTU 247, 21 events per frame`,
     `sync: N events, battery … mV`, `ble: sent … frames, waiting for the ack`, then `SYNCED`
     and `pending 0`.
   - In the app, the book's page has moved. In BookOrbit, the book's progress and the KOReader
     page stats changed (see the root README, "BookOrbit integration").
7. **After the sync**: reboot again. `restored: saved state (... 0 events ...)`: the
   acknowledged events are gone from flash, and the page and slot are kept.
8. **Power off**: on battery, hold Power 2 s. The log stops, the panel keeps the page, and Power
   brings it back with the same state. On USB, expect `power: still on (USB power): deep sleep
   ...`, the port disappears, and Power wakes it.
9. **Back to stock** when done: [step 4](#4-restore-the-stock-firmware-from-the-backup).

## Tests and simulation

- `cargo test` at the repo root runs all the X4 logic that can run on a host:
  - `syncmark-core`: `ladder` (CrossPoint's recorded readings, band edges, mapping, chord,
    debouncer), `esp_partition` (CSV and espflash binary, refusals), `layout::X4`;
  - `syncmark-display`: `ssd1677` (exact command stream for full and partial, RED = previous
    image, power off, BUSY timeout), `screen426` (portrait mapping bytes, digits read back,
    passkey, status, battery, labels, the ebook box and in-sync line, and how many refreshes a
    sync and a run of page turns cost).
- `cargo build --release` and `cargo clippy --release` here: build and clippy clean for
  `riscv32imc-unknown-none-elf`.
- **Driving a device without pressing buttons**: `cargo build --release --features
  serial-keys` adds a test hook (`src/serialkeys.rs`, off by default) that reads one command per
  line from the USB serial port: `n` / `p` (next / previous page, `n12` twelve in a row), `b`
  (next book), `j` (jump), `r<slot> <page>` (a `RemotePage` from the phone), `R<page>` then `f`
  (a fake sync: the events the BLE task gives the app for a sync, in order and with a phone's
  gaps, reporting the ebook at `<page>` for slot 0, without the radio), `L` / `l` (the radio
  busy / off, nothing else). It only reads the USB-Serial-JTAG's receive FIFO registers. Open
  the port without toggling DTR / RTS
  (`stty -F /dev/ttyACM0 raw -echo -hupcl`, then `cat` it and `printf 'n\n' > /dev/ttyACM0`)
  and count the `display:` lines.
- The nRF DK / EN04 builds and their Renode suites run unchanged (`firmware/README.md`).
- **Not simulated.** Renode's ESP32-C3 support covers neither esp-radio's BLE controller, nor
  the USB-Serial-JTAG, nor the SPI flash / MMU the way esp-storage uses them. A simulation would
  test little beyond what the host tests already cover, so none was attempted.

## What is not verified

Nothing has run on an X4. In particular:

- **Boot**: that the ESP-IDF bootloader espflash 4.7.0 writes boots this esp-hal 1.2 image from
  `app0` with the X4's table and an erased `otadata` (standard, but untested here). The
  app-only path with the stock bootloader is also untested.
- **USB**: the X4 shows up as `303a:1001` (CrossPoint's tools filter on it), `read-flash` works
  at the default speed, and nothing in this firmware disturbs the USB-Serial-JTAG. Whether this
  unit is USB-locked.
- **Pins**: the power latch on GPIO13 (two sources) and the power button on GPIO3 (the schematic
  does not show it). GPIO20 is only logged.
- **Display**: the SSD1677 sequence on this panel. Partial refresh `0xFC` against RED = previous
  image, the border bytes, 16 MHz SPI, and the timings (~1.6 s full, ~0.5 s partial). The
  portrait orientation. FreeInk reports that some newer X4-family batches use an UltraChip
  UC8179 controller instead of the SSD1677. This driver would not work on those: BUSY timeouts
  or a blank panel.
- **Buttons**: CrossPoint's thresholds with esp-hal's ADC (raw 11 dB readings should match
  Arduino's `analogRead`). The 10 ms poll and 30 ms debounce. Whether the cross-ladder chord is
  comfortable.
- **BLE**: esp-radio's controller with TrouBLE 0.8 (advertising, connection, DLE, 2M PHY, MTU
  247), LESC passkey pairing and bonding with iOS / Android, and the bond restored after a
  reboot. The address is the eFuse base MAC used as a static random address. Flash erases
  (esp-storage halts the CPU for ~45 ms per sector) during a connection, for example the queue
  erase after an Ack with many events.
- **Battery**: the ADC calibration and the divider tolerance against a multimeter.
- **Power**: switching off on battery (GPIO13 low), deep sleep and GPIO3 wake on USB power,
  the X4's idle current with this firmware, and the battery life.
- **Stock layout**: no stock X4 dump confirms `partitions-x4.csv`. CrossPoint's flasher and
  others treat it as the X4 table. Step 2's optional table read and the boot-time check cover
  this.
