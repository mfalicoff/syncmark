# SyncMark firmware (nRF52840 DK and XIAO ePaper EN04 prototypes)

Rust + [Embassy](https://embassy.dev) firmware for the solderless prototypes. BLE uses
[TrouBLE](https://github.com/embassy-rs/trouble) on Nordic's SoftDevice Controller. Two boards,
one cargo feature each; everything but the pin map, flash layout and log output is shared:

| Board | Feature | Panel | Flash / logs |
|---|---|---|---|
| Nordic nRF52840 DK (phase 1) | `board-dk` (default) | Waveshare 1.54" module (SSD1681, 200 x 200) on jumper wires | probe-rs over the on-board J-Link, defmt over RTT |
| Seeed XIAO ePaper Display Board EN04 (phase 2) | `board-en04` | Seeed 1.54" 200 x 200 SSD1681 panel (`104990843`) in the 24-pin FPC socket | UF2 file onto the XIAO's bootloader drive, text logs over USB serial. See [EN04](#seeed-xiao-epaper-display-board-en04) |
| Xteink X4 e-reader (ESP32-C3), for end-to-end tests | `board-x4`: a sibling crate, [`firmware-esp/`](../firmware-esp/README.md) | 4.26" 800 x 480 SSD1677 (GDEQ0426T82), portrait | `espflash` over the C3's USB-Serial-JTAG, text logs on the same port; **back up the stock flash first** |

The X4 build cannot live in this crate: esp-hal, esp-rtos and esp-radio replace embassy-nrf,
cortex-m-rt and nrf-sdc / MPSL, with their own linker scripts, executor and target
(`riscv32imc-unknown-none-elf`). `firmware-esp` compiles this crate's chip-independent modules
(`src/app.rs`, `src/ble.rs`, `src/storage.rs`, `src/clock.rs`, `src/log.rs`) into itself with
`#[path]`, so the app flow, GATT service, pairing / security policy and flash format are one
copy for all three boards. Keep those files free of nRF types: they reach the chip only through
`crate::Flash`, `crate::BleController`, `crate::battery::Battery`, `crate::display::VIEW` and
`crate::board::LAYOUT`, which each crate defines.

> **Status: builds and passes host and Renode tests (both boards); it has not run on a DK or an
> EN04 yet.** See [What is not verified](#what-is-not-verified) and
> [EN04: what is not verified](#en04-what-is-not-verified).

The logic lives in host-tested crates; this crate is the hardware glue:

| Where | What | Tested |
|---|---|---|
| `crates/syncmark-core` | State machine, frame format, control messages, button decoder (long press, auto-repeat, pairing chord), link security policy (`pairing::LinkGuard`), refresh policy, record formats (incl. the bond record) and diffing, per-board flash map (`layout`, checked against the bootloader) | `cargo test` at the repo root |
| `crates/syncmark-display` | Screen layout incl. the pairing / passkey screen (embedded-graphics into a 1-bit framebuffer), async SSD1681 driver | `cargo test` (renders into memory; driver against a recording mock bus) |
| `firmware/` | Embassy tasks: buttons, app + flash, display, BLE, USB logs (EN04); per-board pins in `board.rs` | `cargo build` / `cargo build-en04`, Renode (`renode/syncmark.robot`, both boards) |

## DK wiring (no soldering)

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
| Buttons 1 + 2 | | **hold both 5 s: pairing mode** (forget the paired phone, pair a new one) |

The pins avoid the DK's LEDs (P0.13-P0.16), buttons, UART (P0.05-P0.08), QSPI flash
(P0.17, P0.19-P0.23) and the 32 kHz crystal (P0.00/P0.01). The Arduino labels are from the DK's
documented pin map; check them against the board silkscreen before plugging in.

## DK build and flash

```sh
nix develop               # rustup (pinned toolchain), libclang for nrf-sdc bindgen, probe-rs
cd firmware
cargo build --release     # the DK build (board-dk, ble, rtt): BLE, defmt over RTT
cargo run --release       # flash over the DK's USB (on-board J-Link) and stream defmt logs
```

The EN04 has its own build and flashing procedure:
[Seeed XIAO ePaper Display Board EN04](#seeed-xiao-epaper-display-board-en04).

- Plug the DK's USB into the J-Link port (not the nRF USB port) with the power switch on.
- `probe-rs` needs USB access to the J-Link; on NixOS add the probe-rs udev rules
  (`services.udev.packages = [ pkgs.probe-rs-tools ];`) or run once as root.
- Without `nix develop`, set `LIBCLANG_PATH` to a directory containing `libclang.so`
  (`nix build nixpkgs#llvmPackages.libclang.lib`).
- Log level: `DEFMT_LOG` in `.cargo/config.toml` (default `info`).

`firmware/` is its own Cargo workspace (own `Cargo.lock`, excluded from the root workspace), so
root `cargo test` never builds it for the host.

Release build sizes (`llvm-size`; the rest of the 256 KiB RAM is stack):

| Build | Flash (text + data) | Available to the image | Static RAM (data + bss) |
|---|---|---|---|
| DK (`cargo build --release`) | 256 512 + 14 360 B = ~265 KiB | 880 KiB | 14 360 + 72 568 B = ~85 KiB |
| EN04 (`cargo build-en04`) | 277 156 + 14 304 B = ~285 KiB | 596 KiB | 14 304 + 77 596 B = ~90 KiB |

The largest RAM item is the 4096-event log (48 KiB). Pairing (TrouBLE's `security` feature:
P-256, AES-CMAC) added ~77 KiB of code; USB logging on the EN04 ~20 KiB of code and ~5 KiB of
RAM (4 KiB log buffer).

Every build logs one line at boot with the board, the reset reason and the flash map, e.g.
`SyncMark firmware 0.1.0 on the nRF52840 DK (reset: power on)` and
`flash: image 0..dc000, storage dc000..100000`.

### Crates

embassy-nrf 0.11, embassy-executor 0.10, embassy-time 0.5, embassy-sync 0.8 (0.9 is out, but
nrf-sdc 0.4 and trouble-host 0.8 still use 0.8), trouble-host 0.8, nrf-sdc 0.4, nrf-mpsl 0.4,
bt-hci 0.10, sequential-storage 8, embedded-graphics 0.8, defmt 1, defmt-rtt 1, panic-probe 1.
This is the combination of the trouble-host 0.8.0 release's nRF52 examples. The EN04 adds
embassy-usb 0.6 (0.7 is out, but embassy-nrf 0.11 implements embassy-usb-driver 0.2).

### Features

| Feature | Picks |
|---|---|
| `board-dk` (default) / `board-en04` | pins, buttons, battery input, flash layout (`src/board.rs`, `syncmark_core::layout`); exactly one |
| `ble` (default) / `sim` | the real radio stack, or the Renode stand-ins |
| `rtt` (default) / `usb` / (`sim`) | logs: defmt over RTT, text over USB CDC-ACM, or text over UARTE0 in Renode; exactly one |

Cargo aliases (`.cargo/config.toml`), each with its own target dir: `build-en04` /
`clippy-en04` (`board-en04,ble,usb`), `build-sim` / `clippy-sim` (`board-dk,sim`),
`build-sim-en04` / `clippy-sim-en04` (`board-en04,sim`).

`memory.x` is not in the repository: `build.rs` writes it from `syncmark_core::layout` for the
selected board, and the build fails if the storage would overlap the image or any reserved
region (the firmware also asserts it at compile time, and the host tests cover both layouts).

## Seeed XIAO ePaper Display Board EN04

Phase 2 board (`hardware/prototype-bom.md`): an EN04 (Seeed `100003489`, a XIAO nRF52840 Plus
mounted on a carrier with 3 buttons, a LiPo charger, a panel supply switch and a 24-pin FPC
socket with the booster circuit) and the Seeed 1.54" 200 x 200 SSD1681 panel (`104990843`).
Nothing to wire: the panel's FPC goes into the 24-pin socket (jumper cap on **24 Pin**, contacts
as the wiki shows; it warns against inserting it upside down).

### Pin map

From the EN04 V1.2 KiCad files (XIAO pad to EN04 net, read from the PCB's pad nets) and Seeed's
`Seeed_XIAO_nRF52840_Plus` Arduino variant (XIAO pad to nRF pin); buttons and battery pins also
match the EN04 wiki. In code: `src/board.rs`.

| Signal | XIAO pad | nRF pin | EN04 side | DK build |
|---|---|---|---|---|
| Panel SCK | D8 | P1.13 | SPI0_CLK -> J2 pin 12 | P1.15 |
| Panel MOSI | D10 | P1.15 | SPI0_MOSI -> J2 pin 11 | P1.13 |
| Panel CS | D7 | P1.12 | SPI0_CS -> J2 pin 13 | P1.12 |
| Panel DC | D16 | P0.31 | EDP_DC -> J2 pin 14 | P1.11 |
| Panel RST | D11 | P0.15 | EDP_RES -> J2 pin 15 | P1.10 |
| Panel BUSY | D3 | P0.29 | EDP_BUSY -> J2 pin 16 | P1.14 |
| Panel supply | D6 | P1.11 | PWR_EN: load switch U16 (TPS22916) +3.3V -> VCC_3V3 (panel, flash, font chip); 100k pull-down, **high = on** | none |
| Up | D1 | P0.03 | KEY1 (SW3) to GND, 10k pull-up, 100 nF | P0.11 |
| Down | D2 | P0.28 | KEY2 (SW4), same | P0.12 |
| Sync (hold 1 s: next slot) | D4 | P0.04 | KEY3 (SW5), same | P0.24 |
| Slot | | | none: long Sync press only (the product's behaviour) | P0.25 |
| Battery | D0 | P0.02 (AIN0) | BAT_ADC: VBAT -> load switch U17 -> 10k / 10k divider | VDD (internal) |
| Battery divider enable | D5 | P0.05 | ADC_EN: U17 enable, 100k pull-down, high while measuring | none |
| Board flash / font chip CS | D13 / D12 | P1.01 / P0.19 | 10k pull-ups to the switched VCC_3V3; left undriven | |

Pairing is the same gesture: hold **Up + Down (KEY1 + KEY2) for 5 s**. The XIAO's RGB LED
(P0.26 / P0.30 / P0.06) is not used (left off). Seeed's 1.54" panel is the GDEY0154D67 (same
SSD1681 controller as the Waveshare module), so the driver is unchanged.

### Flash layout, bootloader and SoftDevice

The XIAO nRF52840 Plus ships with Nordic's MBR, the S140 SoftDevice and Seeed's build of the
Adafruit nRF52 UF2 bootloader. The board has no usable debug connector (the XIAO's SWD pads face
the EN04 PCB), so **erasing the bootloader bricks it** (recovery needs soldering to SWD). The DK's
top-of-flash storage would do exactly that, so the EN04 has its own layout
(`syncmark_core::layout::EN04`):

| Range | What |
|---|---|
| 0x00000..0x01000 | Nordic MBR (forwards interrupts, starts the bootloader) |
| 0x01000..0x27000 | SoftDevice S140 7.3.0: left in place, **never enabled** |
| 0x27000..0xBC000 | **firmware image** (596 KiB; ~285 KiB used) |
| 0xBC000..0xE0000 | **storage**: event queue 0xBC000..0xDC000, header / bond map 0xDC000..0xE0000 |
| 0xE0000..0xEA000 | where a UF2 *bootloader update* stages the new bootloader |
| 0xEA000..0xF4000 | the bootloader's "app data" reserve (UF2 refuses application blocks from 0xEA000) |
| 0xF4000..0xFE000 | UF2 bootloader (code to 0xFC05C, config at 0xFD800) |
| 0xFE000..0xFF000 | MBR parameter page |
| 0xFF000..0x100000 | bootloader settings |

Evidence: Seeed's factory image for the Plus
(`bootloader/Seeed_XIAO_nRF52840_Plus/..._bootloader-0.6.2_s140_7.3.0.hex` in
Seeed-Studio/Adafruit_nRF52_Arduino; despite the file name its version string is
`UF2 Bootloader 0.9.2-29-g6a9a6a3 ... s140 7.3.0`, Board-ID `nRF52840-SeeedXiao-v1`, drive
`XIAO-BOOT`) holds data at 0x0..0xB00 (MBR), 0x1000..0x26498 (SoftDevice; its info struct says
FWID 0x0123 = S140 7.3.0, size 0x27000), 0xF4000..0xFC05C and 0xFD800 (bootloader), and UICR
0x10001014 = 0xF4000 (bootloader start), 0x10001018 = 0xFE000 (MBR parameters). In the Adafruit
sources: the application starts at the SoftDevice's size (`bootloader_app_start`:
`SD_SIZE_GET(MBR_SIZE)`, i.e. 0x27000); UF2 application blocks are accepted only from 0x1000 to
`0xF4000 - DFU_APP_DATA_RESERVED` (10 pages on nRF52840 since 0.9.x: 0xEA000); a UF2 bootloader
update is staged 40 KiB below that (0xE0000); settings at 0xFF000, MBR parameters at 0xFE000
(`linker/nrf52840.ld`, `dfu_types.h`, `uf2cfg.h`, `ghostfat.c`). The storage ends at 0xE0000 so
that none of that can touch it, and nothing of ours comes near the bootloader.

Checked at build time: `build.rs` generates `memory.x` from the layout (the image cannot grow
into the storage) and fails if the storage overlaps the image or any reserved range; the same
check is a compile-time assertion in `src/board.rs`; host tests (`cargo test -p syncmark-core
layout`) cover both boards and show the DK layout would hit the EN04 bootloader. `elf2uf2.py`
refuses any byte outside 0x27000..0xBC000. Renode checks that page turns, syncs and resets leave
canary words outside the storage and in the bootloader pages alone.

**Interrupts and the SoftDevice.** At reset the MBR runs, starts the bootloader, which (with
no DFU request) disables the SoftDevice, tells it to forward interrupts to 0x27000
(`sd_softdevice_vector_table_base_set`) and jumps to our reset vector. With the SoftDevice
disabled it owns no peripheral, so MPSL and the SoftDevice Controller (RADIO, TIMER0, RTC0, the
clocks, PPI channels, ...) work as on the DK. We do not rely on the MBR -> SoftDevice forwarding
chain (which keeps its forwarding address in RAM our image also uses, and adds latency in front
of MPSL's priority-0 handlers): the EN04 build enables cortex-m-rt's `set-vtor`, so the reset
handler points VTOR at our own vector table at 0x27000 and every interrupt goes straight to it.
The UF2 does not contain or depend on the SoftDevice; it only has to stay in flash because the
bootloader computes the application start from it (if the SoftDevice were missing, the
bootloader would look for an application at 0x1000, find none, and stay in UF2 mode: no brick).
Nothing writes UICR except embassy-nrf's APPROTECT unlock, which only ever clears bits of
`UICR.APPROTECT` (never an erase), so the bootloader address in UICR is safe.

### Build and flash (UF2)

```sh
nix develop
cd firmware
tools/en04-uf2.sh         # cargo build-en04 + tools/elf2uf2.py -> target/en04/syncmark-en04.uf2
```

1. Connect the XIAO's USB-C port with a **data** cable (charge-only cables fail).
2. **Double-tap reset** (the EN04's `RESET` button, SW2, or the XIAO's own; two presses
   within half a second). The XIAO's LED should pulse, and a USB drive named **`XIAO-BOOT`** appears
   (with `INFO_UF2.TXT`, `INDEX.HTM`, `CURRENT.UF2`).
3. Copy the file: `cp target/en04/syncmark-en04.uf2 /run/media/$USER/XIAO-BOOT/` (or drag it).
   The bootloader writes it and restarts into the firmware; the drive disappears (the copy may
   report an error as the drive vanishes: harmless).

From a running SyncMark firmware, `stty -F /dev/ttyACM0 1200` (the Arduino "1200 bps touch")
also restarts into the bootloader drive, without touching the reset button. `cargo run` and
probe-rs do not apply (no probe). Seeed's own Arduino upload path (`adafruit-nrfutil` serial
DFU) is not used: a serial DFU may stage the new image across the storage pages, which would
lose the saved bookmark (not brick the board).

**Recovery.** The bootloader is never written by this firmware, so whatever the firmware does
(panic loop, hang, a bad build), a double tap on reset brings the `XIAO-BOOT` drive back: copy a
good UF2. The double tap works because the bootloader waits 500 ms after a reset-pin reset
before starting the application; the firmware is not involved. If the drive does not appear,
check the cable, then try a slower or faster double tap. Updating the bootloader itself (Seeed's
`update-..._nosd.uf2`) is never needed for SyncMark; if done, it stages through 0xE0000..0xEA000,
outside the storage.

### Logs over USB serial

The EN04 build writes the same text lines as the Renode build (`[seconds.millis] LEVEL message`,
`src/textlog.rs`) to a USB CDC-ACM serial port (`src/usb.rs`, embassy-usb; VID:PID
`1209:0001`, the pid.codes test ID, private use only; serial number = the chip's device ID):

```sh
picocom /dev/ttyACM0      # or: screen /dev/ttyACM0, or cat /dev/ttyACM0 (the baud rate is ignored)
```

- The first lines are the boot banner with the reset reason, `flash: image 27000..bc000,
  storage bc000..e0000`, `display: panel supply on` and `restored: ...`. Up to 4 KiB of lines
  logged before the terminal opened are kept; after that new lines are dropped and counted
  (`usb: N log lines dropped ...` once the terminal is open).
- **USB only runs while VBUS is present.** The POWER peripheral's USB events (on the
  CLOCK_POWER interrupt shared with MPSL) enable USBD when the cable is plugged in and disable
  it when it is pulled; the crystal, which USBD needs, is requested from MPSL only while VBUS
  is there (`hfxo` task, `usb: VBUS present, crystal on`). Unplugged, both tasks sleep on their
  signals: no polling and no clock. (While plugged in and enumerated with no terminal open the
  log task checks DTR every 100 ms; on USB power.)
- A panic resets the chip (there is nobody to read a message); the next boot logs
  `previous run panicked: <message>` when the message survived in RAM, and `reset: soft reset`
  either way.

### Battery

`src/battery.rs` switches the divider on (P0.05 high), waits 10 ms, reads P0.02 with the SAADC
(gain 1/6, 0.6 V internal reference: 3.6 V full scale, 12 bits, calibrated once), switches it off
again and doubles the result (10k / 10k divider; Seeed's example multiplies a 12-bit reading by
7.16 V, i.e. about 2 x 3.6 V), then `set_battery_mv` as on the DK. Read before each sync only.

**P0.31 (panel DC) leakage.** P0.31 is also the input of the XIAO's own battery divider (its BAT
pad -> 1 MOhm -> P0.31 -> 510 kOhm -> P0.14 READ_BAT, per Seeed's XIAO documentation; not on the
EN04 schematic, which only shows the XIAO as a module). On the EN04 the XIAO's BAT pad is fed from
the cell through P-FET Q6 whenever USB is absent, so while DC is driven low about
VBAT / 1 MOhm = ~4 uA flows into P0.31; while DC is high, (VBAT - 3.3 V) / 1 MOhm < 1 uA. The
firmware leaves P0.14 undriven (driving it low would add 3.3 V / 510 kOhm = 6.5 uA whenever DC is
high), and the panel driver ends every update with a data byte, so DC idles high. Measure it.

**Panel supply.** P1.11 stays high from boot: the SSD1681 keeps its image RAM in deep sleep
(about 1 uA), which partial updates need, and a power cut would lose it. Gating the rail between
updates (the custom board's plan, errata 202 in `hardware/parts.md`) would mean a full refresh
or a RAM rewrite after each power-up; not done.

### First power-on checklist

1. **Before connecting the battery**: check its polarity. EN04 battery jack J3: pin 1 is **+**,
   pin 2 is **-**, silkscreened "+" / "-"; JST PH polarity is not standard between vendors
   (`hardware/prototype-bom.md`, phase 2: go through the breadboard and the two JST cables the
   first time, measure, then plug in directly only if it matches).
2. Panel FPC in the 24-pin socket, contacts the right way up, jumper cap on **24 Pin**. Battery
   switch off.
3. USB-C data cable to the XIAO. Double-tap reset: `XIAO-BOOT` must appear. Open `INFO_UF2.TXT`:
   expect `Model: Seeed XIAO nRF52840 Plus`, `Board-ID: nRF52840-SeeedXiao-v1` and SoftDevice
   **S140 7.3.0** (with another SoftDevice version the application start differs from 0x27000: do
   not flash, update `syncmark_core::layout::EN04` first). Keep a copy of `CURRENT.UF2` (the
   factory application) for reference.
4. `tools/en04-uf2.sh`, copy `syncmark-en04.uf2` onto the drive.
5. `picocom /dev/ttyACM0`: the banner, `flash: image 27000..bc000, storage bc000..e0000`,
   `display: panel supply on`, `restored: fresh start ...`. The panel shows `BOOK 1`, page 1 after
   a full refresh (check orientation: it may be mirrored or rotated).
6. KEY1 / KEY2: `up: page 2 ...`, `down: page 1 ...` and a partial refresh each. Hold KEY3 1 s:
   `next-slot`. Press reset once: `restored: saved state` with the same page.
7. Hold KEY1 + KEY2 5 s: pairing screen with a passkey; pair from the app (Device > Pair), then
   a short KEY3 press syncs.
8. Battery: switch on with the cell connected and USB unplugged; the board keeps running. Plug
   USB back in: `usb: VBUS present`, the cell charges (EN04 green LED). The battery voltage in the
   next sync's Status frame should match a multimeter on the cell within ~50 mV.
9. Current (PPK2 as in `hardware/prototype-bom.md`, USB unplugged): sleep floor, page turn, sync.

### EN04: what is not verified

Nothing has run on an EN04. Beyond [What is not verified](#what-is-not-verified) (BLE, pairing,
panel, power, all of which apply here too):

- **That the board ships with the image analysed above** (Seeed's Plus bootloader 0.9.2 with
  S140 7.3.0, app start 0x27000): checklist step 3 confirms it. Whether the board arrives with the
  XIAO mounted (see the BOM).
- **The bootloader handoff**: that the bootloader accepts and starts our image (vector table at
  0x27000, bank 0 marked valid after the UF2 copy), that it leaves no peripheral (USBD, clocks,
  RTC, GPIO) in a state that disturbs embassy-nrf or MPSL, and that `set-vtor` is all the
  interrupt routing needs. Renode cannot run the MBR / bootloader.
- **MPSL / SoftDevice Controller with the S140 present but disabled** (should be inert; reasoned,
  not tested), and on the XIAO's 32 kHz crystal (tolerance unpublished; MPSL is told 50 ppm).
- **USB**: enumeration, CDC-ACM on Linux / macOS / Windows, the shared CLOCK_POWER interrupt next
  to MPSL, the HFXO request through MPSL, that USB really stops (and the crystal is released)
  when the cable is pulled, and the 1200 bps touch.
- **That a panic message survives the reset** (the bootloader runs in between and uses RAM from
  0x20008000 up; the record is at ~0x20016650 and is only shown if its checksum matches).
- **The pin map on the real board** (taken from the KiCad files and Seeed's variant, not probed),
  the panel's supply switch timing, and Seeed's panel with the built-in partial waveform.
- **Battery reading**: the 10 ms settling, the divider tolerance, and SAADC accuracy.
- **Power**: the EN04's charger / regulators' standby current (probably far above the 6 uA
  target, see the BOM), the P0.31 leakage above, and the sleep floor with USB unplugged.

## What runs

| Task | Does |
|---|---|
| `buttons` | Sleeps on GPIO SENSE (PORT event), debounces 20 ms, feeds `ButtonDecoder`; wakes on its deadline for long press / repeat |
| `app` | Owns the `Bookmark<4096>`; applies inputs, saves to flash, reads the battery (SAADC: VDD on the DK, the switched divider on the EN04) before each sync, publishes the view |
| `display` | Renders the newest view, partial update per change, full every 6th and at least daily (wakes itself), deep sleep in between; rapid changes coalesce |
| `ble` | Radio off until a Sync press (sync with the bonded phone, below) or the pairing gesture |
| `mpsl` | Nordic's protocol service layer (radio timing, clock, flash scheduling) |
| `usb`, `hfxo` (EN04) | USB CDC-ACM serial for the log lines, only while VBUS is present; holds the crystal through MPSL meanwhile |

Everything else is the executor's WFE sleep. The clock is `clock_floor + seconds since boot`
(32.768 kHz crystal), so saved events keep their spacing across resets.

**Flash** (144 KiB: the top of flash on the DK, 0xBC000..0xE0000 on the EN04; see
`syncmark_core::layout`): a `sequential-storage` queue of 11-byte events
(128 KiB, 32 pages) and a map (16 KiB) with one 17-byte header (key 1) and at most one 42-byte
bond record (key 2: the paired phone's identity address, IRK and LTK, `persist::encode_bond`,
own format byte). The header layout did not change, so a flash written before pairing existed
boots with its pages and events and simply has no paired phone. A page turn appends one event
and rewrites the header; an Ack pops events (or erases the queue if all were acknowledged).
Both rotate through their pages (wear levelling). Writes go through `nrf-mpsl`'s `Flash`, which
fits them between radio events.

**Screen**: `BOOK n` and a battery icon on top, the page number as 100 px seven-segment digits,
and at the bottom the sync state (`SYNCING` from the Sync press until the phone answers, then
`SYNCED` or `SYNC FAILED`; `LOW BATTERY` below 15 %) or where the ebook is (`EBOOK AT 143` while
it is ahead, `IN SYNC`), and the count of events not yet synced (`!` before it if events were
dropped). A view that renders to the image already shown is not drawn, so a sync costs two
partial refreshes. The **pairing screen** replaces it while pairing: `PAIR PHONE`, an instruction, and
the 6-digit passkey as seven-segment digits; then `PAIRED` or `TRY AGAIN` for 5 s. A Sync press
with no paired phone shows `NOT PAIRED` with the gesture to pair for 5 s.

## BLE GATT

Device name `SyncMark`. Advertising (20-30 ms interval, 60 s after a Sync press or the pairing
gesture) carries the flags, the service UUID and the name. The address is the chip's factory
static random address (FICR), the same on every boot, so a bonded phone recognises the bookmark.

| | UUID | Properties | Value |
|---|---|---|---|
| SyncMark service | `5b1d0001-6a1f-4c3e-9c2b-53796e634d6b` | | |
| `frames` | `5b1d0002-6a1f-4c3e-9c2b-53796e634d6b` | notify; CCCD write needs an authenticated link | one frame per notification, <= 244 bytes |
| `control` | `5b1d0003-6a1f-4c3e-9c2b-53796e634d6b` | write (with response), authenticated link | one control message, 2-4 bytes |

## Pairing and security

LE Secure Connections with **passkey entry** and **bonding** (TrouBLE 0.8 `security` feature,
IO capability `DisplayOnly`): the bookmark shows a random 6-digit passkey on the e-paper, the
phone's OS asks for it, so the link is encrypted and MITM-protected (authenticated). One bond
(single user) is kept in flash next to the bookmark state.

**Pairing procedure**

1. Hold **Up + Down together for 5 s** (DK buttons 1 + 2). The two presses turn the page up and
   back down, so the page is unchanged; auto-repeat is off while both are held. The bookmark
   erases the stored bond and advertises for 60 s; the screen says `PAIR PHONE`.
2. In the app: Device > Pair. The phone connects and starts pairing; the bookmark shows the
   passkey; type it into the OS prompt.
3. `PAIRED` for 5 s. The phone may sync on the same connection or hang up.

**Security model** (`syncmark_core::pairing::LinkGuard`, host-tested, plus ATT permissions):

- `frames` notifications (the CCCD write) and `control` writes require an *authenticated*
  encrypted link at the ATT level (`permissions(authenticated)`), so an unpaired or Just Works
  central gets `Insufficient Authentication`.
- On top of that, a **Sync press serves only the bonded phone**: frames are sent and Control
  writes (the Ack that deletes events) accepted only after the link is encrypted *with the
  stored bond*. Any pairing attempt during a Sync window (a stranger trying to get a fresh
  key) is refused and disconnected; so is a phone that lost its bond (re-pair with the gesture).
  The connection is non-bondable in this mode.
- **Pairing mode** accepts exactly one new pairing, and only if it is authenticated (passkey)
  and bonding; Just Works or non-bonding pairings are rejected.
- With no bond, a Sync press shows `NOT PAIRED` and does not advertise.
- The gesture needs physical access; someone holding the bookmark can already read its screen.

Not done: LE privacy (resolvable private addresses for the bookmark, so it could not be tracked
by its static address); the phone's own RPAs are resolved with the IRK it distributes.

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
    B->>B: advertise "SyncMark" (up to 60 s), screen SYNCING
    P->>B: connect, MTU exchange (247)
    B->>P: request data length 251, 2M PHY, security request
    P->>B: encrypt with the bond's LTK (bookmark checks it is the stored bond)
    P->>B: enable notifications on frames (CCCD, authenticated link)
    B->>B: read battery, start_sync(now): close the open page interval
    B-->>P: notify Status (pending = N)
    B-->>P: notify Events x ceil(N / 21)
    P->>P: SyncReceiver completes, Companion::accept, save state
    P->>B: write control Ack{count}
    B->>B: drop the first count events, screen SYNCED, save
    B->>P: disconnect
```

Timeouts end the sync as SyncFailed (events kept, screen `SYNC FAILED`): no connection within
60 s, no subscription within 20 s of connecting, no answer within 30 s of the last frame, a
disconnect, or a link the security policy rejects. Page turns during a sync are kept for the next
one.

## Simulation (Renode)

```sh
cd firmware
cargo build-sim                                   # DK pin map:   board-dk,sim   -> target/sim
cargo build-sim-en04                              # EN04 pin map: board-en04,sim -> target/sim-en04
nix shell nixpkgs#renode -c renode renode/syncmark.resc        # interactive (DK), then e.g.
#   gpio0.button_up Press / gpio0.button_up Release   (button_down, button_sync, button_slot)
nix shell nixpkgs#renode -c renode renode/syncmark-en04.resc   # interactive (EN04, no button_slot)

# The Robot Framework suite (9 tests per board), DK then EN04:
RENODE_TEST='let pkgs = (builtins.getFlake "nixpkgs").legacyPackages.${builtins.currentSystem};
  in pkgs.buildEnv { name = "renode-test"; paths = [ pkgs.renode
       (pkgs.python3.withPackages (p: with p; [ robotframework psutil pyyaml telnetlib3 ])) ]; }'
nix shell --impure --expr "$RENODE_TEST" -c renode-test renode/syncmark.robot
nix shell --impure --expr "$RENODE_TEST" -c renode-test --variable BOARD:en04 renode/syncmark.robot
```

The `sim` build is the same firmware minus the radio: logs are text on UARTE0 (P0.06), and a
loopback task stands in for the phone (logs each frame as hex and acks everything). Tested in
Renode 1.17.0 for both boards (DK ~110 s, EN04 ~340 s of wall time on the development machine):
each board boots with its own flash map, five Up presses reach page 6, a held Up repeats, a long
Sync press switches slot (then button 4 on the DK, a second long Sync on the EN04), a Sync
produces the expected Status / Events frames and the ack clears the log, a full refresh follows
five partials, pages and events survive `machine Reset`, canary words just outside the storage
(and, on the EN04, at the bootloader, MBR parameter and settings pages) survive page turns, a
sync and a reset, and holding Up + Down for 5 s clears the bond and shows the pairing screen (the
sim link shows a fake passkey `123456`, then fails: there is no radio to pair over).

The EN04 sim build is linked at 0x27000 with the EN04 storage addresses, and Renode starts it
straight from its vector table (`cpu VectorTableOffset 0x27000`). Renode has no MBR, SoftDevice
or UF2 bootloader, so **the bootloader handoff (MBR -> bootloader -> 0x27000), USB and the
EN04's SAADC divider are not simulated**; nor is the panel supply switch (its pin is driven,
nothing models the rail).

Renode's nRF52840 model lacks some peripherals, so the sim build swaps in stand-ins:

| Renode gap | Sim stand-in | Hardware builds |
|---|---|---|
| No NVMC | `SimFlash`: writes Renode's flash memory directly (stored inverted so zero-filled memory reads as erased) | `nrf-mpsl` `Flash` |
| GPIO has no LATCH / DETECTMODE, so SENSE wakeups never fire | buttons and BUSY polled every 5 ms | PORT-event wakeups, no polling |
| SPI model has no EasyDMA (SPIM) | `NullSpi` sink | SPIM2 at 8 MHz |
| No SAADC | fixed 3700 mV | SAADC on VDD (DK) / on the switched divider (EN04) |
| BLE radio support is partial | loopback link, no SoftDevice Controller; pairing shows a fake passkey and fails | TrouBLE + SDC, LESC passkey pairing |
| No USBD model | logs on UARTE0 | defmt over RTT (DK) / USB CDC-ACM (EN04) |

## What is not verified

Nothing here has run on hardware. In particular:

- **BLE end to end**: SoftDevice Controller setup (the 8 KiB memory size is a guess; the builder
  logs the exact need), MPSL on the 32 kHz crystal, advertising, connection, notifications, DLE /
  2M PHY / MTU 247, and interop with real iOS / Android stacks.
- **Pairing end to end**: TrouBLE's LESC passkey pairing against iOS / Android (does the OS
  prompt for the passkey after our Security Request? does the phone re-encrypt with the bond on
  each sync, and does TrouBLE report `Encrypted { bond: Some(..) }` for it?), the SDC's
  encryption commands, the phone's RPA being resolved to the stored identity after a reboot of
  the bookmark (bond restored from flash with `add_bond_information`), and whether an ATT error
  on the CCCD makes a phone pair by itself. The policy (`LinkGuard`), the bond record encoding,
  the gesture and the passkey screen are host-tested; the gesture and screen also run in Renode.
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
- Everything EN04-specific: [EN04: what is not verified](#en04-what-is-not-verified).

## Open questions

- **Privacy**: the bookmark advertises with a fixed static random address during its sync
  window; LE privacy (`enable_privacy` with a stored IRK) would stop tracking by address.
- Which Waveshare revision arrives (V2 / SSD1681, PWR pin or not), and whether its built-in
  partial waveform is clean enough or a custom LUT is needed.
- Custom board: read the battery on `VddhDiv5Input` instead of VDD; gate the panel rail (errata
  202, `hardware/parts.md`).
- The 4096-event log costs 48 KiB of RAM plus 128 KiB of flash; fine on the nRF52840, but worth
  revisiting if the MCU changes.
