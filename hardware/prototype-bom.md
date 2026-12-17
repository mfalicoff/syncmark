# SyncMark prototype BOM (solderless)

Goal: run the real firmware (`syncmark-core` on Embassy) with a real e-paper panel, real buttons and
real BLE to the phone app, and measure current, **without any soldering**. Everything plugs together
with jumper wires or cables.

Prices are what distributors showed in December 2026; they vary by region and stock.

## Phase 1: what to buy first

| # | Item | Exact SKU | Why | Approx. price | Where |
|---|---|---|---|---|---|
| 1 | **Nordic nRF52840 DK** | `NRF52840-DK` | nRF52840 with on-board J-Link debugger (works with probe-rs for Embassy), **4 user buttons and 4 LEDs on board** (Up / Down / Sync / Slot without wiring any buttons), Arduino-style headers. Its Li-Po power input runs the SoC in high-voltage mode exactly like the custom board | $43 (Future Electronics), £39 (RS UK) | [Nordic](https://www.nordicsemi.com/Products/Development-hardware/nRF52840-DK), [RS](https://uk.rs-online.com/web/p/communication-wireless-development-tools/1463539), [Future](https://www.futureelectronics.com/p/semiconductors--wireless-rf--rf-wireless/nrf52840-dk-nordic-semiconductor-3205207) |
| 2 | **Waveshare 1.54inch e-Paper Module** (200 x 200, SSD1681, SPI) | Waveshare `12955` | Same 200 x 200 SSD1681 controller as the GDEY0154D67 chosen for the custom board, so the driver carries over. Comes with a cable from its 8-pin PH2.0 socket to female jumper ends: plugs straight onto the DK's pin headers | $12 (RobotShop), £9.60 (The Pi Hut), $11.65 (LCSC) | [Waveshare](https://www.waveshare.com/1.54inch-e-Paper-Module.htm), [RobotShop](https://robotshop.com/products/154-e-paper-module-200x200) |
| 3 | **Nordic Power Profiler Kit II** | `NRF-PPK2` | Measures 200 nA to 1 A; ampere mode and source-meter mode (can stand in for the battery) | $91 (Future), EUR 77 (Digi-Key FI) | [Nordic](https://www.nordicsemi.com/Products/Development-hardware/Power-Profiler-Kit-2), [Digi-Key](https://www.digikey.fi/en/products/detail/nordic-semiconductor-asa/NRF-PPK2/13557476) |
| 4 | Female-female and female-male jumper wires, 10-20 cm | generic | Display to DK; PPK2 to DK | ~$5 | any |
| 5 | USB cables | micro-USB for the DK (**unverified**: check the DK revision), the PPK2's own cable | | | |

Phase 1 total: about **$150**.

Checks before ordering:
- Waveshare has shipped more than one 1.54" revision; make sure the listing says **SSD1681 / V2**
  (**unverified** which revisions are still sold). Some sellers ship a PH2.0 cable, others XH2.54.
- The DK's pin headers come mounted (as on the product photos; not stated in the user guide I read:
  **unverified**). If a header is missing, use the Arduino-style female headers instead.
- The Waveshare module has its own level shifter/regulator, so its sleep current is higher than the
  bare panel's 1 uA (**unverified** by how much). The bare production panel is tried in phase 2.

### Wiring (no solder)

| Panel cable | DK pin (any free GPIO; Embassy assigns them in code) |
|---|---|
| VCC | VDD (3.0 V) |
| GND | GND |
| DIN | SPIM MOSI, e.g. P1.13 |
| CLK | SPIM SCK, e.g. P1.15 |
| CS | P1.12 |
| DC | P1.11 |
| RST | P1.10 |
| BUSY | P1.14 |

Pin choices are only an example; avoid pins the DK uses for its LEDs, buttons, UART and QSPI
flash (see the DK user guide's GPIO table).

### Measuring current without soldering

**PPK2 as the battery.** PPK2 in source-meter mode at 3.7 V into the DK's Li-Po input with the DK's
power switch SW9 in the Li-Po position. This powers the nRF52840 in high-voltage mode, as on the
final board, and the PPK2 records everything on that rail including the display. The DK's Li-Po
input is J6 or P27, rated 2.5-5.0 V
([DK user guide](https://docs.nordicsemi.com/bundle/ug_nrf52840_dk/page/UG/dk/hw_measure_current.html)).
Which of those is a plain pin header that a jumper wire fits is **unverified**; J6 on the sibling
nRF5340 DK is a JST SH 1.0 mm socket, in which case use a ready-made JST SH 2-pin cable with jumper
ends (crimped, no solder). Unplug USB while measuring.

**Not used:** Nordic's other method (the DK's P22 measurement header) needs solder bridge SB40 cut,
and putting the DK back to normal afterwards needs solder. Don't cut SB40; if the Li-Po input above
doesn't work, measure on the phase 2 board instead.

### What phase 1 proves

1. Embassy firmware on the DK driving `Bookmark` from the on-board buttons.
2. Partial refresh latency and ghosting on an SSD1681 panel, and how often a full refresh is needed.
3. BLE: Status + Events frames at MTU 247 to the Flutter app, Ack back.
4. Real numbers for `power_budget.py`: sleep floor, charge per page turn, charge per sync.

## Phase 2 (optional): closer to the final hardware

One factory-assembled board does the whole job: Seeed's **XIAO ePaper Display Board (nRF52840) -
EN04** has a XIAO nRF52840 Plus, three user buttons, a JST PH 2.0 battery jack with its own charger
and power switch, and a 24-pin 0.5 mm FPC socket with the e-paper booster circuit. The bare
production panel's FPC goes into that socket. Nothing is soldered, and there are no loose headers.

| # | Item | Exact SKU | Why | Approx. price | Where |
|---|---|---|---|---|---|
| 1 | **Seeed XIAO ePaper Display Board (nRF52840) - EN04** | Seeed `100003489` | nRF52840 board near the final size with **3 user buttons** + reset on board (Up / Down / Sync), LiPo jack + charger, power switch, USB-C, 24-pin FPC socket with the booster circuit (plus a 50-pin socket, unused). Box: the board, a 24-pin adapter + FFC extension cable, a 50-pin adapter + cable | $10.90 (Seeed), $13.86 (RobotShop, backorder), AUD 16.10 (Digi-Key AU, out of stock until Feb 2027) | [Seeed](https://www.seeedstudio.com/XIAO-ePaper-Display-Board-nRF52840-EN04-p-6589.html), [wiki](https://wiki.seeedstudio.com/epaper_EN04/), [schematic + PCB (KiCad)](https://files.seeedstudio.com/wiki/Epaper/EN04/202004502_XIAO_ePaper_Display_Board_EN04_V1_SCH_and_PCB.zip), [RobotShop](https://www.robotshop.com/products/seeedstudio-xiao-epaper-display-board-nrf52840-en04), [Digi-Key](https://www.digikey.com.au/en/products/detail/seeed-technology-co-ltd/100003489/28959917) |
| 2 | **Seeed 1.54" Monochrome ePaper Display, 200 x 200** (SSD1681) | Seeed `104990843` | The production panel: Seeed's datasheet for it is the GDEY0154D67 sheet; SSD1681, 24-pin 0.5 mm FPC, outline 31.8 x 37.32 x 1.00 mm. Seeed lists it as compatible with EN04 | $6.50 | [Seeed](https://www.seeedstudio.com/1-54-Monochrome-ePaper-Display-with-200x200-Pixels-p-5776.html), [Digi-Key](https://www.digikey.com/en/products/detail/seeed/104990843/22109394) |
| 3 | **Adafruit Lithium Ion Polymer Battery 3.7 V 2500 mAh** | Adafruit `328` | Protected cell (over-charge, over-discharge, short), genuine 2-pin JST PH plug, max charge 1200 mA. Deliberately large: the EN04 charger's default charge current is **unverified** (see below), and 2500 mAh stays under 0.5 C even at 1.2 A. 50 x 60 x 7.3 mm, 50 g | $14.95 | [Adafruit](https://www.adafruit.com/product/328) |
| 4 | **Adafruit JST PH 2-Pin Cable - Female Connector 100 mm** | Adafruit `261` | JST PH plug (same as a battery's) with red/black tinned wire ends: plugs into the EN04 battery jack, wire ends push into the breadboard | $0.75 | [Adafruit](https://www.adafruit.com/product/261) |
| 5 | **Adafruit JST PH 2-Pin Cable - Male Header 200 mm** | Adafruit `3814` | The mating jack on a cable: the battery plugs into it, wire ends push into the breadboard | $0.75 | [Adafruit](https://www.adafruit.com/product/3814) |
| 6 | Half-size solderless breadboard | generic | Junction for items 4 and 5 (battery polarity check, PPK2 in series) | ~$5 | any |
| 7 | USB-C **data** cable | generic | Power, charging and flashing (the wiki warns charge-only cables fail) | ~$5 | any |

Phase 2 total: about **$44** plus shipping (reuses the PPK2 and jumper wires from phase 1).

### How each item connects (no solder)

- **MCU on the board:** in Seeed's KiCad files the XIAO nRF52840 Plus (U3) is a surface-mount
  castellated module on the EN04's own PCB and a "PCBA" line of its BOM, so it arrives
  factory-soldered. The product page only says "Powered by XIAO nRF52840 Plus" and doesn't list a
  separate XIAO in the box: **confirm with Seeed before ordering** that it ships with the XIAO
  mounted.
- **Panel:** its FPC goes straight into the EN04's 24-pin ZIF socket (or through the included
  24-pin adapter + FFC extension cable). Set the board's jumper cap to **24 Pin**; the wiki warns
  against inserting the FPC upside down. The socket's pinout in the KiCad files is Good Display's
  standard 24-pin one (BS1 tied to GND = 4-wire SPI), so a genuine Good Display GDEY0154D67 also fits.
- **Buttons:** on the board, nothing to connect (side-actuated EL-4501V switches to GND, active low).
- **Battery:** the cell's JST PH plug goes into the EN04's battery jack (J3, JST S2B-PH-SM4-TB
  footprint). Per the schematic **J3 pin 1 is + and pin 2 is −**, and the board is silkscreened
  "+" / "−" / "BAT 3.7V". JST PH 2.0 polarity is not standardised between vendors: Adafruit says
  its cells match Adafruit boards, Seeed says nothing about other brands, and users report Seeed's
  XIAO Expansion Board and ePaper Driver Board v2 jacks being reversed relative to their cells.
  Whether Adafruit's cell matches the EN04 directly is **unverified**. So the first time, don't plug
  the cell straight in: cell → jack cable (item 5) → breadboard → plug cable (item 4) → EN04. Check
  with a multimeter which EN04 pin is + (on the plug cable, with the board's switch on and USB
  connected, or by following the silkscreen) and route + to + on the breadboard. Once the polarity
  is known: if it matches, plug the cell in directly; if not, keep the breadboard crossover (or swap
  the two crimp contacts in the cell's plug housing by lifting each latch with a needle, which is
  also solderless) and label the cell.
- **Current measurement:** the same breadboard junction takes the PPK2. Ampere mode: PPK2 in series
  in the + line between the two cables, cell powering the board. Source-meter mode: leave the cell
  out and drive the plug cable from the PPK2 at 3.7 V. Both measure everything behind the jack,
  including the EN04's own charger and regulators, so the sleep floor is the EN04's, not the custom
  board's (it has an SY6974B switching charger, a TLV75801 LDO and an ETA3410 DC-DC on the battery
  side; their combined standby current is **unverified** and probably well above the 6 uA target).
  Per-action charge (page turn, refresh, sync) is still meaningful. Turn the board's battery
  switch on and unplug USB while measuring.
- **Flashing:** over USB-C with the XIAO's bootloader (double-press reset to enter it). There is no
  SWD access without soldering: the XIAO's SWD pads face the EN04 PCB. See the firmware notes below
  for what that changes. Keep the phase 1 DK for debugging with probe-rs.

### Board facts from the EN04 schematic (V1.2) that matter

- **Charger:** SY6974B (I2C buck charger with power path; V1.2 replaced the earlier PMIC). Its I2C
  pins only have pull-ups and are **not connected to the XIAO**, so it charges at its power-on
  defaults, which I could not confirm (no SY6974B datasheet found). It is a 3 A-class part; hence
  the large cell. Board NTC (R17) is on the PCB, not in the cell, so a 2-wire cell is fine.
- **Battery path:** jack → P-FET Q3 switched by the slide switch → VBAT; a second P-FET (Q6) feeds
  the XIAO's own BAT pad from VBAT when USB is absent.
- **Panel power:** a TPS22916 load switch, enabled by **D6 / P1.11 (PWR_EN)**, gates the 3.3 V rail
  to the panel and the board's SPI flash / font chip. This is the panel rail switch the custom board
  also wants (errata 202, `parts.md`).
- **Battery voltage:** divider on **D0 / P0.02 (AIN0)**, enabled through a second TPS22916 by
  **D5 / P0.05 (ADC_EN)**. The divider is **10k / 10k (R28 / R29), so the pin sees half the cell
  voltage**; Seeed's example multiplies a 12-bit reading by 7.16 V, i.e. about 2 x the SAADC's
  3.6 V full scale.
- **USB:** the EN04 has no USB connector of its own: the USB-C port is the XIAO's. The XIAO's
  5 V pad feeds the EN04's charger (VBUS, through fuse F1), and Q6 disconnects the XIAO's BAT pad
  from the cell while USB is present, so the XIAO's own charger never sees the cell.
- Size is not published ("TBD"); the XIAO itself is 21 x 17.5 mm.

### Firmware for the EN04 (done: `cargo build-en04`, see `firmware/README.md`)

The firmware builds for the EN04 with `--features board-en04` (pin map in `firmware/src/board.rs`,
flash layout in `syncmark_core::layout::EN04`, UF2 flashing, USB serial logs and a first power-on
checklist in `firmware/README.md`). Pins re-checked against the EN04 V1.2 KiCad PCB (pad nets of
the XIAO footprint) and Seeed's `Seeed_XIAO_nRF52840_Plus` Arduino variant (XIAO pad to nRF pin):
all as below; the only correction is the flash / font chip CS handling.

| Signal | DK build | EN04 |
|---|---|---|
| SPI SCK | P1.15 | **P1.13** (D8) |
| SPI MOSI | P1.13 | **P1.15** (D10) |
| CS | P1.12 | P1.12 (D7) |
| DC | P1.11 | **P0.31** (D16) |
| RST | P1.10 | **P0.15** (D11) |
| BUSY | P1.14 | **P0.29** (D3) |
| Panel power enable | none | **P1.11** (D6, high = on) |
| Up / Down / Sync | P0.11 / P0.12 / P0.24 | **P0.03 / P0.28 / P0.04** (KEY1 / KEY2 / KEY3, D1 / D2 / D4, active low) |
| Slot button | P0.25 | none: long-press Sync only (the product behaviour) |
| Battery | VDD via SAADC | **P0.02 / AIN0** through the 10k / 10k divider, enable **P0.05** high |
| Board SPI flash / font chip CS | none | P1.01 / P0.19 (D13 / D12): **left undriven**. Their 10k pull-ups go to the switched panel rail, so they are deselected whenever the chips are powered; driving them high with the rail off would back-power the chips |

What the verification found (details and sources in `firmware/README.md`, EN04 section):

- **Memory layout (verified from the factory image and the bootloader sources):** Seeed's
  bootloader file for the Plus is `..._bootloader-0.6.2_s140_7.3.0.hex` (not 0.6.1), and the
  version string inside it is `UF2 Bootloader 0.9.2-29-g6a9a6a3 ... s140 7.3.0`. MBR at 0x0,
  S140 7.3.0 at 0x1000..0x27000, **application at 0x27000**, bootloader at 0xF4000 (UICR
  0x10001014), MBR parameters at 0xFE000, settings at 0xFF000. Bootloader 0.9.x also reserves
  0xEA000..0xF4000 for application data (UF2 refuses application blocks there) and stages a
  bootloader update at 0xE0000..0xEA000. The storage therefore went to **0xBC000..0xE0000**, not
  the 0xD0000..0xF4000 suggested before (that range overlaps both); the image may use
  0x27000..0xBC000 (596 KiB). The build fails if the storage ever overlaps any of these.
- **Interrupts:** the bootloader disables the SoftDevice and sets its forwarding to 0x27000; the
  firmware does not rely on that chain and points VTOR at its own vector table (cortex-m-rt
  `set-vtor`). With the SoftDevice disabled, MPSL / the SoftDevice Controller own the radio as on
  the DK (reasoned; **unverified** on the board).
- **Flashing:** the bootloader does expose a UF2 drive (`XIAO-BOOT`, Board-ID
  `nRF52840-SeeedXiao-v1`, family `0xADA52840`): double-tap reset, copy
  `target/en04/syncmark-en04.uf2` (built by `firmware/tools/en04-uf2.sh`). Serial DFU is not used
  (it may stage an image over the storage). `cargo run` with probe-rs does not apply.
- **Logs:** text lines over USB CDC-ACM (embassy-usb), only while VBUS is present.
- **DC on P0.31:** still applies. P0.31 is also the input of the XIAO's own battery divider (its
  BAT pad through 1 MOhm, low side 510 kOhm to P0.14), and on the EN04 the XIAO's BAT pad is fed
  from the cell (Q6) whenever USB is absent: ~4 uA while DC is low, < 1 uA while high. The
  firmware leaves P0.14 undriven and DC idles high after each update (**unverified** by
  measurement).
- Power: the XIAO runs from its own 3.3 V regulator (nRF52840 in normal mode, not the high-voltage
  mode of the custom board); the panel rail comes from the EN04's own TLV75801 through U16.

### Why not the other candidates

- **Seeed XIAO nRF52840 (Pre-Soldered) `102010631`:** the battery only connects through BAT+/BAT-
  pads underneath, which need soldering.
- **Adafruit Feather nRF52840 Express `4062` / Sense `4516`:** JST PH battery jack, but the headers
  come loose in the bag (no pre-soldered version found), so it can't go on a breadboard without
  soldering.
- **Good Display DESPI-C02 adapter:** whether its header pins come soldered is unverified; the EN04
  makes it unnecessary.
- **Nordic nRF52840 Dongle:** no battery input.

No LiPo is needed in phase 1: the PPK2 emulates it and is safer on a bench.

## Simulation mapping

| Tool | What it covers for SyncMark | Gaps |
|---|---|---|
| Host `cargo test` | `syncmark-core` state machine and frame encoding (already in the repo) | No timing, no hardware |
| **Renode** (nRF52840 platform) | Runs the same firmware ELF as the DK. Renode's nRF52840 model includes SPI, two GPIO ports, three RTCs, radio, PPI, RNG, UART, I2C and timers ([supported boards](https://renode.readthedocs.io/en/latest/introduction/supported-boards.html)). Buttons are GPIO presses from a Robot Framework test; the panel is a small SPI peripheral model that records frames and drives BUSY; RTC time can be fast-forwarded to test page timing and the 3 s / 10 min reading-time rules end to end | BLE radio support was "initial" as of Antmicro's 2021 post ([Zephyr blog](https://www.zephyrproject.org/initial-bluetooth-support-for-nrf52840-in-renode/)); whether it works with Embassy's BLE stack (nrf-sdc / trouble) is **unverified**. Test BLE on the DK with the real phone app. No current measurement |
| **Wokwi** | Not for this design: its supported-hardware list covers ESP32 (incl. ESP32-C3), RP2040, STM32 and AVR, with a 2.9" e-paper part, but no nRF52840 ([Wokwi hardware](https://docs.wokwi.com/getting-started/supported-hardware)) | Only useful if the ESP32-C3 path is ever taken; `syncmark-core` already builds for `riscv32imc-unknown-none-elf` |

Suggested order: Renode CI job for buttons + display + log/flash logic, DK for BLE and power.
