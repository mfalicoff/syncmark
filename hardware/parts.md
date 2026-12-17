# SyncMark parts

One recommended part per block plus alternatives. The board is assembled by the PCB house (no hand
soldering), so availability at LCSC/JLCPCB is noted where checked; anything not stocked there goes
through PCBWay turnkey sourcing (Digi-Key/Mouser) or JLCPCB global sourcing.

Specs were checked against the linked pages in December 2026. **unverified** marks figures I could
not confirm from a manufacturer or distributor source. Stock numbers move daily; recheck before
ordering.

## Block diagram

```
 USB-C (recessed) ──ESD── BQ25101 charger ──┬── S-82M1A protector + FETs ── LiPo pouch
                                              │
                                              └── VBAT ── nRF52840 module VDDH (high-voltage mode)
                                                          │  REG0 → VDD 3.0 V ──┬── e-paper VCI + booster
                                                          │                     └── (pull-ups none)
                                                          ├── SPI + BUSY/RST/DC/CS ── 24-pin FPC ZIF ── e-paper panel
                                                          ├── GPIO (port event) ── 3 side buttons to GND
                                                          ├── SAADC VDDHDIV5 (battery voltage, no divider)
                                                          └── GPIO ← charger CHG status
```

No separate regulator: the nRF52840 runs straight from the cell on VDDH (2.5-5.5 V) and its REG0
stage supplies the 3.0 V rail for the display. Fewer parts, no extra quiescent current.

## 1. BLE module (nRF52840, certified, integrated antenna)

| | Recommended: **Insight SiP ISP1807-LR** | Alt 1: **Raytac MDBT50Q-1MV2** | Alt 2 (other MCU): **Espressif ESP32-C3-MINI-1** |
|---|---|---|---|
| Size | **8 x 8 x 1.0 mm** LGA | 10.5 x 15.5 x 2.05 mm (Digi-Key; Raytac sheet says 2.2 mm) | 13.2 x 16.6 x 2.4 mm |
| SoC | nRF52840, 1 MB flash, 256 kB RAM | nRF52840 | ESP32-C3 (RISC-V, Wi-Fi + BLE) |
| Antenna | Antenna-in-package | Chip antenna | PCB antenna |
| Crystals / DC-DC | 32 MHz + 32.768 kHz crystals and DC/DC parts integrated | 32 MHz + 32.768 kHz integrated **unverified** (Raytac sheet not read in full) | 40 MHz integrated |
| Certification | FCC, CE, Telec, BT SIG (Digi-Key page; IC not listed) | FCC, IC, RCM, Telec, KC, SRRC, NCC, WPC, BT 5.4 QDID | FCC/CE **unverified** |
| Supply | 1.7-5.5 V (VDDH usable) | VDDH exposed (1MV2 = USB + VDDH variant) | 3.0-3.6 V, needs a regulator |
| Sleep | 0.3 uA "deep sleep" (vendor, no conditions given) | per nRF52840 PS | "several uA" deep sleep (Espressif guide); 5 uA module figure **unverified** |
| TX/RX | ~5 mA (vendor) | per nRF52840 PS | much higher (Wi-Fi-class radio) **unverified** |
| PCBA | Not at LCSC (**unverified**); LGA, fine for PCBWay turnkey | LCSC C5118826 (stock 0 when checked) | widely stocked at LCSC **unverified** |
| Links | [Digi-Key highlight](https://www.digikey.com/en/product-highlight/i/insight-sip/isp1807-bluetooth-module), [ISP1807-LR-RS](https://www.digikey.com/en/products/detail/insight-sip/ISP1807-LR-RS/10231699), [datasheet R19](https://www.mouser.lt/datasheet/3/1572/1/isp_ble_DS1807.pdf) | [Digi-Key](https://www.digikey.com/en/products/detail/raytac/MDBT50Q-1MV2/13677591), [spec Ver.K](https://cdn.sparkfun.com/assets/4/7/4/3/8/_nRF52840__MDBT50Q-1MV2___MDBT50Q-P1MV2_Ver.K_spec.pdf), [LCSC](https://www.lcsc.com/product-detail/C5118826.html) | [datasheet](https://www.espressif.com/sites/default/files/documentation/esp32-c3-mini-1_datasheet_en.pdf) |

Why ISP1807: 1.0 mm tall instead of 2.05 mm, which takes the module out of the thickness budget,
and all crystals are inside. Placement (datasheet R19 §4.3): the antenna is the 4 mm pad-free half
of the module, opposite the pin-1 row; put that edge on the board edge with an **18 x 4 mm
keep-out** along the edge (no metal, traces or parts on any layer). The datasheet gives no
distance to housing metal; the enclosure keeps the steel plate 3 mm from the keep-out. MDBT50Q-1MV2 is the safer first board (bigger pads, larger community,
same SoC and firmware) if PCBWay cannot source the ISP1807. ESP32-C3 only makes sense if direct
Wi-Fi to BookOrbit is ever wanted; it costs thickness, sleep current and the Renode path.

nRF52840 figures used in the power budget (Nordic PS v1.x):

| Parameter | Value | Source |
|---|---|---|
| System ON, full RAM, RTC wake (ION_RAMON_RTC) | 3.16 uA | [PS sleep](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_sleep.html) |
| System ON, full RAM, GPIOTE PORT wake (ION_RAMON_GPIOTEPORT) | 2.36 uA (use PORT events for buttons; plain GPIOTE IN is 17.37 uA) | same |
| System OFF, no RAM (IOFF_RAMOFF_RESET) | 0.40 uA | same |
| TX 0 dBm / +8 dBm, DC/DC (IRADIO_TX1/TX0) | 6.40 / 16.40 mA | [PS radio](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_radio.html) |
| RX 1 Mbps, DC/DC (IRADIO_RX0) | 6.26 mA | same |
| CPU from flash, DC/DC (ICPU0) | 3.3 mA | [PS CPU](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_cpu.html) |

Design notes:
- Errata 202 (rev 1): in high-voltage mode, do not draw current from VDD during power-up and keep the
  VDDH rise to 3 V under 1 ms. Gate the display rail with a GPIO-driven load switch or power the panel
  only after boot. [anomaly 202](https://docs.nordicsemi.com/r/bundle/errata_nrf52840_rev1/page/err/nrf52840/rev1/latest/anomaly_840_202.html)
- Maximum current REG0 can source to external circuits: commonly quoted as 25 mA, **unverified**.
  The panel draws 1.5 mA typical during an update, but the booster inrush is unknown; if REG0 is not
  enough, add the TPS62840 (section 6).

## 2. E-paper panel (bare FPC panel, SPI, partial refresh)

| | Recommended: **Good Display GDEY0154D67** | Alt 1: **Good Display GDEY0213B74** | Alt 2: **Good Display GDEW0213I5F** (flexible) |
|---|---|---|---|
| Size / resolution | 1.54", 200 x 200, 184 dpi, active 27 x 27 mm | 2.13", 250 x 122 | 2.13", 212 x 104 |
| Outline | **31.80 x 37.32 x 1.0 mm**, 2.18 g | 59.2 x 29.2 x 1.0 mm (reseller) | 59.2 x 29.2 x **0.3 mm** (reseller), plastic substrate |
| Controller | SSD1681, 4-wire SPI, 24-pin 0.5 mm FPC | SSD1680 | UC8151C |
| Supply | VCI 2.2-3.7 V (3.0 typ) | **unverified** | **unverified** |
| Update | partial 0.26 s, fast 1.5 s, full 2 s; 1.5 mA typ during update (4.5 mW) | partial 0.4 s vs 3 s: sources disagree, **unverified** | partial 0.3 s, full 3 s (reseller) |
| Sleep | deep sleep 1 uA typ / 5 uA max; **"sleep" with RAM kept is 20 uA, never use it** | **unverified** | **unverified** |
| Notes | Datasheet asks for a full refresh after 5 partials to limit ghosting | Wider: fits a 2-line layout, but 59 mm long | Survives bending; the only option that tolerates book pressure without a stiff back |
| Links | [spec v1.2](https://evelta.com/content/datasheets/496-GDEY0154D67.pdf), [shop](https://buyepaper.com/products/154-inch-electronic-paper-display-200x200-partial-refresh-digital-price-tags-sreen-gdey0154d67) | [shop](https://eckstein-shop.de/GooDisplay-Marken-EN__213_1), [Adafruit notes](https://learn.adafruit.com/bare-e-ink-displays-crash-course/2-13-250x122-monochrome-or-gray-eink-ssd1680z) | [shop](https://www.buyepaper.com/products/good-display-213-inch-uc8151c-e-ink-212x104-flexible-e-paper-panel-ultra-thin-e-ink-display-gdew0213i5f) |

**Decision (2026-12-16): GDEY0154D67**, protected by the metal back plate; GDEW0213I5F is the
alternative only. Refresh policy (the maker's minimum): full refresh after 5 consecutive partial or
fast updates (spec v1.2, note under 7-2) and at least once every 24 h (spec, precaution 5, against
"ghosting"/image sticking); store and ship it showing a white image. The spec also says not to put
pressure on the panel (precaution 1).

Why GDEY0154D67: 1.0 mm thick, full datasheet with currents, square format fits a 48 mm-wide
bookmark head, same SSD1681 controller as the cheap Waveshare 1.54" module used in the prototype, so
the driver carries over unchanged.

## 3. E-paper driver circuit (what a bare panel needs)

The SSD1681 has the gate/source drivers on the glass, but its boost converter needs external
parts. From the GDEY0154D67 reference circuit (spec section 9):

| Ref | Part | Value / part number | Notes |
|---|---|---|---|
| Q1 | N-MOSFET, boost switch | Vishay **Si1308EDL** (SC-70) | Gate on FPC pin 2 (GDR); source to RESE |
| L1 | Inductor | **47 uH, 500 mA** | Small shielded 2520 or 3015 size; height <= 1.2 mm **unverified** for a specific PN |
| D1-D3 | Schottky | **MBR0530** x3 | Make PREVGH / PREVGL; SOD-123 is 1.1 mm tall **unverified**; a lower-profile SOD-323 Schottky can substitute |
| R1 | Gate pull-down | 1 MOhm | |
| R2 | Current sense (RESE) | 2.2 Ohm | |
| C3, C4 | | 4.7 uF / 25 V | |
| C2, C5-C12 | | 1 uF / 25 V (x9) | 0402 X5R |
| J1 | 24-pin, 0.5 mm FPC ZIF | **Hirose FH19SC-24S-0.5SH(10)**, 0.9 mm tall, 14.0 mm wide, bottom contact, for **0.3 mm** FPC. Was FH19C, which takes 0.2 mm FPC; the GDEY0154D67 tail is 0.30 +-0.05 mm at the contacts (panel drawing) | [Hirose catalog](https://static.chipdip.ru/lib/701/DOC043701746.pdf). Not found at LCSC; any 24P 0.5 mm 0.9-1.0 mm-high ZIF **for 0.3 mm FPC** from the LCSC library works. Panel FPC contact side vs. connector contact side: **unverified**, check against the panel drawing |
| U - | Rail switch | optional P-FET or load switch on VCI | Lets firmware cut the panel fully and satisfies errata 202 |

BS1 tied low (4-wire SPI). Pins: SCLK, SDI, CS, DC, RES, BUSY (6 GPIOs). TSCL/TSDA unused.

## 4. LiPo pouch cell

Capacity barely matters for runtime (see `power-budget.md`: even 43 mAh lasts months), so the cell is
chosen for thickness and footprint.

| | Recommended: **PowerStream PGEB016144** | Alt 1: **PowerStream GM201030-PCB** | Alt 2: **DNK Power DNK302030** |
|---|---|---|---|
| Thickness | **1.0 mm** | 2.0 mm | 3.0 mm |
| W x L | 44 x 61 mm | 10 x 30 mm | 20 x 30 mm |
| Capacity | 200 mAh | 43 mAh | 120 mAh |
| Protection | none: needs the on-board protector (section 7) | PCB included | PCM included |
| Connection | tabs; order with leads + connector from vendor (**unverified** option) | leads | leads / connector per order |
| Max discharge | **unverified** (ultra-thin cells are often low-rate; BLE peak ~20 mA should be fine) | **unverified** | 0.5-1 C per datasheet |
| Links | [PowerStream thin cells](https://www.powerstream.com/wp/thin-lithium-ion) | same page | [datasheet](https://www.dnkpower.com/wp-content/uploads/2023/11/DNK302030-3.7V-120mAh-Lipo-Battery-Specification.pdf) |

Why PGEB016144: 1 mm is the thinnest rechargeable option found with real capacity, and its 44 x 61 mm
footprint suits the part of the bookmark that sits between pages. It needs a 48 mm-wide body and
the board protector. GM201030-PCB is the easy fallback (protection built in, tiny), DNK302030 the
cheap and common one (3 mm is still within 5 mm, see `stackup.md`).

## 5. Charger IC

| | Recommended: **TI BQ25101** | Alt 1: **TI BQ25120A** | Alt 2: **Microchip MCP73831** |
|---|---|---|---|
| Charge current | 10-250 mA, one resistor | 5-300 mA, I2C | 15-500 mA, one resistor |
| Battery drain when not charging | **75 nA max** leakage | 700 nA Iq (buck on), < 50 nA ship mode | < 2 uA reverse discharge |
| Extras | 4.2 V +-1 %, 30 V abs max input, 6.5 V OVP, status pin | 1.8 V buck, LDO/load switch, push-button wake, ship mode | status pin, ubiquitous |
| Package | DSBGA-6, **1.6 x 0.9 mm** | WCSP-25, 2.5 x 2.5 mm | SOT-23-5 or 2 x 3 DFN |
| PCBA | LCSC **C478468**, 1,744 in stock when checked | **unverified** | widely stocked **unverified** |
| Links | [TI](https://www.ti.com/product/BQ25101), [LCSC](https://www.lcsc.com/product-detail/C478468.html) | [TI](https://www.ti.com/product/BQ25120A) | [datasheet](https://cdn.sparkfun.com/assets/2/c/c/5/a/MCP73831.pdf) |

Why BQ25101: smallest, lowest leakage, no firmware, same charger the XIAO nRF52840 uses. MCP73831's
up to 2 uA leakage would be about 40 % of the whole sleep budget.

## 6. Regulator

| | Recommended: **none (nRF52840 REG0)** | Alt: **TI TPS62840** buck |
|---|---|---|
| How | Cell on VDDH; REG0 set to 3.0 V by UICR; VDD pin feeds the panel | Cell to 3.0 V buck feeding VDD (normal-voltage mode) and the panel |
| Quiescent | included in the nRF sleep figures (IOFF_RAMOFF_RESET_5V shows ~0.5 uA extra at 5 V VDDH) | 60 nA typ, 25 nA shutdown |
| Package | - | DSBGA-6 0.95 x 1.49 mm, or VSON 2 x 1.5 mm |
| Output | external current limit **unverified** (25 mA commonly quoted) | up to 750 mA |
| Link | [PS sleep table](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_sleep.html) | [TI](https://www.ti.com/product/TPS62840) |

Leave the TPS62840 footprint on the first board, populated or bypassed by a 0 Ohm option.

## 7. Battery protection

Needed only for a bare cell (PGEB016144). Cells with built-in PCM often use DW01-class protectors
with a few uA of drain (**unverified**), which is why the protector is on the board.

| | Recommended: **ABLIC S-82M1A** | Alt: **TI BQ2970** |
|---|---|---|
| Function | 1-cell OV/UV/over-current/short, external dual N-FET | same, plus zero-volt charging |
| Operating current | **0.6 uA typ / 0.99 uA max** | 4 uA typ (too high: ~80 % of the sleep budget) |
| Power-down | 50 nA max | 100 nA |
| Package | SNT-6A | WSON-6 1.5 x 1.5 mm |
| Links | [datasheet](https://www.mouser.com/datasheet/2/360/S82M1A_E-2492186.pdf) | [TI](https://www.ti.com/product/BQ2970) |

External FETs: a common-drain dual N-MOSFET in a small package; specific part **unverified**, pick from
the assembler's library with RDS(on) < 100 mOhm at 2.5 V gate drive.

ESD: **TI TPD1E10B06** on VBUS (and on CC if needed): 5.5 V working, IEC 61000-4-2 +-30 kV,
12 pF, 100 nA max leakage, 1.0 x 0.6 mm. [TI](https://www.ti.com/product/TPD1E10B06)

## 8. Battery voltage sensing

**nRF52840 SAADC on the internal VDDHDIV5 input.** No divider, no parts, no leakage. Valid only in
high-voltage mode (which this design uses); Nordic staff confirm on
[DevZone](https://devzone.nordicsemi.com/f/nordic-q-a/80778/saadc-vddhdiv5-input-on-nrf52840-rev-1/334627).
Sample under a known load (e.g. right after a panel update) for a stable reading. Alternative if the
regulator alternative is used: 10 MOhm / 10 MOhm divider switched by a FET (adds parts, **unverified**
accuracy at that impedance).

## 9. Buttons (low profile, side actuated)

Up gets the most presses: 300 turns/day for 3 years is ~330k presses, so cycle life matters.
**Decision (2026-12-16): ALPS SKSLLAE010.** Slot switch is a long-press of Sync, so three switches.

| | Recommended: **ALPS SKSLLAE010 / SKSLLBE010** | Alt 1: **Panasonic EVQ-P7A01P** | Alt 2: **C&K PTS820** (top actuated) |
|---|---|---|---|
| Actuation | side push, half-mount (sits in a board cutout) | side push | top push |
| Size | 4.5 x 2.6 x 2.2 mm, **1.6 mm above the PCB** | 3.5 x 3.55 x **1.35 mm** | 3.9 x 2.9 mm, 1.5 / 2.0 / 2.5 mm tall |
| Force / travel | 1.6 N (LAE) or 2.2 N (LBE), 0.15 mm | 1.6 or 2.2 N, 0.2 mm | **unverified** |
| Life | **600,000 cycles** | 100,000 cycles | **unverified** |
| PCBA | SKSLLBE010 at LCSC **C358617** | LCSC **C79167**, 5,652 in stock when checked | **unverified** |
| Links | [Arrow](https://www.arrow.com/en/products/sksllae010/alps-electric), [LBE datasheet](https://wmsc.lcsc.com/wmsc/upload/file/pdf/v2/lcsc/1912111437_ALPSALPINE-SKSLLBE010_C358617.pdf) | [Panasonic](https://industry.panasonic.com/global/en/products/control/switch/light-touch/number/evqp7a01p), [LCSC](https://www.lcsc.com/product-detail/C79167.html) | [C&K](https://www.ckswitches.com/media/1474/pts820.pdf) |

C&K PTS847 (side, 0.95 mm above PCB) came up in search but its datasheet was not read: **unverified**.
SKSL mounting ([catalog](https://tech.alpsalpine.com/cms.media/product_catalog_ta_02_sksl_en_2120525d14.pdf),
[LCSC drawing](https://datasheet.lcsc.com/datasheet/pdf/145c98696c6aee397418d13baef3ac6e.pdf?productCode=C358617)):
body 4.5 x 2.1 mm (2.6 with the stem), 1.6 mm above and 0.6 mm below the PCB top, board notch
3.9 +-0.05 mm wide and >= 1.75 mm deep, stem ~0.5 mm proud of the body, recommended actuator a
flat ~2 mm tip. The ALPS spec asks for a 0.6 mm board; this design uses 1.2 mm (USB-C sink depth),
so the lower body hangs free in the notch: confirm with ALPS or on the first board. The enclosure
actuates them with flexure tabs in the side walls (`enclosure/README.md`), so book pages cannot
press them.

## 10. Charging connector

**Decision (2026-12-16): USB-C, recessed (mid-mount) SMD receptacle.** The owner's rule: whichever
is cheapest for one unit, pogo if the two are within ~$2.

### Cost for one unit

| Item | USB-C | Pogo pads + magnetic cable |
|---|---|---|
| Device-side part | XUNPU **TYPEC-302-BRP16SC16**, JLCPCB/LCSC **C2835313** (16-pin, recessed SMD, Extended): price not shown on JLCPCB/LCSC pages, **estimate $0.20-0.50** | 4 ENIG pads: $0 (ENIG is already required by X3) |
| Assembly fee | JLCPCB feeder fee for one Extended part: **$3** (Economic PCBA; $1.50 if the order is Standard PCBA, where every part pays) ([JLCPCB FAQ](https://jlcpcb.com/help/article/PCB-Assembly-FAQs)) | $0 |
| Support parts | 2 x 5.1 kOhm CC pull-downs (Basic parts): **~$0.01** (estimate). Without them USB-C chargers give no 5 V | - |
| Cable | $0: the owner already has USB-C cables | **Adafruit 5412** "Magnetic USB Charging Cable for 4 Pin 0.1" Magnetic Connector", 60 cm: **$4.95**; 4 spring pins at 2.54 mm pitch (VBUS, D+, D-, GND), magnets in the head; the mating DIY connector (Adafruit 5358) is not needed with bare pads ([Adafruit](https://www.adafruit.com/products/5412), [Digi-Key](https://www.digikey.com/en/products/detail/adafruit-industries-llc/5412/24639132)). Shipping assumed $0 by adding it to the Digi-Key prototype order |
| Enclosure | wall opening: $0 | 2 magnets in the frame so a reversed head repels instead of shorting 5 V to GND: K&J **D21** (1/8" x 1/16" N42 disc), sold in packs of 10, listed at $1.10 for 1-49; whether that is per magnet or per pack is unclear: **$1.10-11** ([K&J](https://kjmagnetics.com/proddetail.asp?prod=D21)) |
| Design risk | known receptacle footprint | the cable's head size and magnet layout are not published: buy it first, measure, likely one extra print iteration (**estimate** $0-5) |
| **Total** | **~$3.2-3.5** | **~$6-21** |

USB-C is at least ~$2.5 cheaper, so it wins under the rule. It also needs no special cable. Cost in
thickness: the shell is ~3.16 mm tall and sinks 1.60 mm below the PCB top (XUNPU drawing below),
which is why the board is 1.2 mm thick: on the taped steel plate the shell bottom ends flush with
the back face in a plate notch, and the head is 4.38 mm (see `stackup.md`, `enclosure/`).

Part details:
- Recommended: XUNPU TYPEC-302-BRP16SC16, C2835313: 16-pin, recessed, SMD, 5 A, 10,000 mating cycles,
  -45 to +85 C ([JLCPCB](https://jlcpcb.com/partdetail/TYPEC-302-BRP16SC16/C2835313),
  [LCSC](https://www.lcsc.com/product-detail/C2835313.html)); the JLCPCB page marks assembly
  difficulty "high" and "Standard only". From the XUNPU drawing rev A
  ([LCSC PDF](https://datasheet.lcsc.com/datasheet/pdf/2918a1bf683b19bfd271ed9fd11ad324.pdf?productCode=C2835313),
  titled "sinks into a 1.6 mm board"): opening 8.34 x 2.56 mm, shell 6.50 mm long (7.20 with pin
  tails), 11.24 mm across the tabs, shell bottom 1.60 below the PCB top, board cutout 9.24 x 6.70 mm
  from the board edge, shell front flush with the board edge. Outer shell ~8.94 x 3.16 mm is scaled
  from the drawing, not dimensioned: **unverified**.
- Alternative: Molex **2169900002** (mid-mount, 0.78 mm center height, 16 pins), ~$0.90 from a reseller
  ([ichome](https://ichome.com/product-detail/molex/2169900002), not Digi-Key). Digi-Key lists it as
  "Surface Mount, Right Angle; Through Hole", so its shell pegs may need through-hole/hand soldering
  at the assembler (extra fee) ([Digi-Key](https://www.digikey.ca/en/products/detail/molex/2169900002/13913748)).
- Rejected: pogo pads + Adafruit 5412 (cost above; record kept: 4 pads at 2.54 mm pitch if it is ever
  revisited), Qi receiver (adds ~1 mm under the battery, **unverified**, more parts, heat).

ESD: TPD1E10B06 on VBUS; D+/D- can stay unconnected (charge only), or route to the nRF52840 USB
pins for a USB bootloader later.

## 11. Battery connector (no soldering)

| | Recommended: **Molex Pico-EZmate Slim** (1.20 mm pitch, 2 circuit; series 202654 receptacle / 202656 plug) | Alt: **Molex Pico-EZmate** (series 78171/78172) | Alt: **JST SH** 1.0 mm (SM02B-SRSS-TB) |
|---|---|---|---|
| Mated height | **1.20 mm** | 1.55 / 1.65 mm | ~2.9 mm **unverified** |
| Notes | Exact 2-pin SMT header PN **unverified** (2026560021 is obsolete); ask the cell vendor to terminate | Housing 78172-0002 confirmed; header PN **unverified** | Common, tall |
| Link | [Digi-Key overview](https://www.digikey.in/en/product-highlight/m/molex/pico-ezmate-and-pico-ezmate-slim-connectors) | same | |

Simplest no-solder path if the connector is a problem: have the PCB house or cell vendor spot-weld
the cell tabs to the board's battery pads as part of assembly (quote it).

## 12. Programming / debug

Tag-Connect TC2030-style SWD pad footprint (no connector, zero height, solderless cable).
Cable model and price **unverified**.
