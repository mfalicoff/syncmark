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
  bare panel's 1 uA (**unverified** by how much). Measure the panel separately in phase 2.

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

- **Option A (preferred): PPK2 as the battery.** PPK2 in source-meter mode at 3.7 V into the DK's
  Li-Po input with the DK's power switch SW9 in the Li-Po position. This powers the nRF52840 in
  high-voltage mode, as on the final board, and the PPK2 records everything on that rail including
  the display. The DK's Li-Po input is J6 or P27, rated 2.5-5.0 V
  ([DK user guide](https://docs.nordicsemi.com/bundle/ug_nrf52840_dk/page/UG/dk/hw_measure_current.html)).
  Which of those is a plain pin header that a jumper wire fits is **unverified**; J6 on the sibling
  nRF5340 DK is a JST SH 1.0 mm socket. Unplug USB while measuring.
- **Option B: the DK's P22 measurement header.** Nordic's method needs solder bridge SB40 cut. That is
  a knife cut, not soldering, but closing it again needs solder or a jumper on P22 (whether a jumper
  restores normal operation is **unverified**). Only do this if option A doesn't work.

### What phase 1 proves

1. Embassy firmware on the DK driving `Bookmark` from the on-board buttons.
2. Partial refresh latency and ghosting on an SSD1681 panel, and how often a full refresh is needed.
3. BLE: Status + Events frames at MTU 247 to the Flutter app, Ack back.
4. Real numbers for `power_budget.py`: sleep floor, charge per page turn, charge per sync.

## Phase 2 (optional): closer to the final hardware

| Item | Exact SKU | Why | Approx. price | Notes |
|---|---|---|---|---|
| Seeed Studio XIAO nRF52840 **(Pre-Soldered)** | `102010631` | 21 x 17.5 mm board with BQ25101 charger (the charger chosen for the custom board) to try the size and layout on a breadboard | $10.90 | [Seeed](https://www.seeedstudio.com/Seeed-Studio-XIAO-nRF52840-Pre-Soldered-p-6332.html). Check the SKU: the plain `102010448` has loose headers |
| Half-size breadboard + 6 x 6 mm through-hole tactile switches | generic | Up / Down / Sync on the breadboard | ~$8 | Switches push into the breadboard |
| Bare **GDEY0154D67** panel + Good Display **DESPI-C02** adapter | GDEY0154D67, DESPI-C02 | Tests the exact production panel; the adapter has the FPC ZIF socket and the booster circuit | panel ~$5-10, adapter **unverified** | Whether DESPI-C02 ships with its header pins soldered is **unverified**; ask the seller |

**Flagged, not solderless:** the XIAO nRF52840 connects a battery only through BAT+/BAT- pads on its
underside, which need soldering. Workarounds: power the XIAO over USB-C from a power bank, or feed
its 5 V pin from the PPK2 in source-meter mode (passes through its charger and regulator, so the
reading includes them). The real LiPo is first tested on the custom board, where it plugs in.

No LiPo is needed in phase 1: the PPK2 emulates it (option A above) and is safer on a bench.

## Simulation mapping

| Tool | What it covers for SyncMark | Gaps |
|---|---|---|
| Host `cargo test` | `syncmark-core` state machine and frame encoding (already in the repo) | No timing, no hardware |
| **Renode** (nRF52840 platform) | Runs the same firmware ELF as the DK. Renode's nRF52840 model includes SPI, two GPIO ports, three RTCs, radio, PPI, RNG, UART, I2C and timers ([supported boards](https://renode.readthedocs.io/en/latest/introduction/supported-boards.html)). Buttons are GPIO presses from a Robot Framework test; the panel is a small SPI peripheral model that records frames and drives BUSY; RTC time can be fast-forwarded to test page timing and the 3 s / 10 min reading-time rules end to end | BLE radio support was "initial" as of Antmicro's 2021 post ([Zephyr blog](https://www.zephyrproject.org/initial-bluetooth-support-for-nrf52840-in-renode/)); whether it works with Embassy's BLE stack (nrf-sdc / trouble) is **unverified**. Test BLE on the DK with the real phone app. No current measurement |
| **Wokwi** | Not for this design: its supported-hardware list covers ESP32 (incl. ESP32-C3), RP2040, STM32 and AVR, with a 2.9" e-paper part, but no nRF52840 ([Wokwi hardware](https://docs.wokwi.com/getting-started/supported-hardware)) | Only useful if the ESP32-C3 path is ever taken; `syncmark-core` already builds for `riscv32imc-unknown-none-elf` |

Suggested order: Renode CI job for buttons + display + log/flash logic, DK for BLE and power.
