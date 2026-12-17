# SyncMark hardware

Spec for the physical bookmark: a thin e-paper bookmark with Up / Down / Sync buttons and BLE to the
phone app, which relays everything to BookOrbit. No Wi-Fi, no credentials on the device. This pass
is a written spec, a prototype plan and a parametric enclosure CAD ([enclosure/](enclosure/README.md))
that fixes the PCB outline and placement; there is no schematic or PCB yet.

## Summary

| Block | Choice | Key number |
|---|---|---|
| BLE module | Insight SiP **ISP1807-LR** (nRF52840, antenna in package); fallback Raytac MDBT50Q-1MV2 | 8 x 8 x **1.0 mm** |
| Display | Good Display **GDEY0154D67**, 1.54" 200 x 200, SSD1681 (rigid glass, behind a metal back plate) | 1.0 mm thick, 0.26 s partial, 1 uA deep sleep; full refresh after 5 partials and at least every 24 h |
| Battery | PowerStream **PGEB016144** LiPo, 200 mAh; fallback GM201030-PCB 43 mAh | **1.0 mm** thick |
| Charger | TI **BQ25101** | 75 nA leakage, 1.6 x 0.9 mm |
| Regulator | none: nRF52840 runs from the cell on VDDH, REG0 feeds the panel | |
| Battery sense | nRF52840 SAADC VDDHDIV5 | no parts |
| Protection | ABLIC **S-82M1A** + dual FET; TI TPD1E10B06 ESD | 0.6 uA |
| Buttons | ALPS **SKSLLAE010** (600k cycles); slot switch = long-press Sync | side push, 1.6 mm above PCB |
| Charging | **USB-C recessed (mid-mount) receptacle**, XUNPU TYPEC-302-BRP16SC16 (JLCPCB C2835313) | cheapest option, ~$3.5 vs ~$6+ for pogo |
| Enclosure | printed frame (JLC3DP SLA) + **0.3 mm 304 stainless back plate**, 3M 468MP tape; CAD in [enclosure/](enclosure/README.md) | 49 x 150 mm, ~42 g; panel in a PCB cutout on the steel |
| **Battery life** | 150 page turns/day, 1 sync/day | **168 days (43 mAh) to 442 days (200 mAh)** |
| **Thickness** | parts side by side, not stacked (from the CAD) | **4.38 mm** flat head (buttons and USB-C set it), **2.63 mm** over the battery |

## Files

| File | What it holds |
|---|---|
| [requirements.md](requirements.md) | Functional, power, charging, physical and manufacturing requirements with targets |
| [parts.md](parts.md) | Block diagram and one recommended part per block with alternatives, specs and links |
| [power-budget.md](power-budget.md) | Energy model, sources for every figure, days per charge |
| [power_budget.py](power_budget.py) | The script behind it: `nix shell nixpkgs#python3 -c python3 hardware/power_budget.py --help` |
| [stackup.md](stackup.md) | Thickness per zone and per build; what drives the 5 mm |
| [enclosure/](enclosure/README.md) | Parametric build123d model of the frame and plate: STEP/STL/DXF, PCB outline and placement drawing, checks, renders, ordering and assembly |
| [prototype-bom.md](prototype-bom.md) | Solderless dev-kit prototype to buy first, current measurement, Renode/Wokwi mapping |

How they fit: requirements set the targets; parts picks components against them; power-budget and
stackup check the picks against the battery-life and thickness targets; prototype-bom is how the
firmware and the power numbers get validated before a custom PCB is ordered.

## Assumptions

- **No hand-soldering by the owner.** The prototype is solderless (phase 1: dev kit + jumper
  wires; phase 2: a factory-assembled Seeed EN04 board with plug-in panel and battery). The custom
  board is fully assembled by the PCB house (JLCPCB/PCBWay); the e-paper FPC goes into an
  on-board ZIF connector and the battery plugs in (or the cell vendor/assembler attaches it).
- nRF52840 is the MCU. ESP32-C3 is the only alternative worth keeping in mind, and only if direct
  Wi-Fi to BookOrbit is ever wanted (thicker module, higher sleep current, no Renode).
- Figures marked **unverified** in the other files could not be confirmed from a manufacturer or
  distributor page and need checking before the PCB is ordered.

## Decisions (2026-12-16)

Agreed with the owner:

1. **Outline:** about 48 x 150 mm. The display, buttons and electronics sit in the head that sticks
   out of the book; the battery sits in the tail between the pages.
2. **Charging: USB-C** (recessed/mid-mount receptacle). The rule was "cheapest for one unit, pogo if
   within ~$2". USB-C is about $3.5 (connector + JLCPCB extended-part fee; the owner already has
   cables). Pogo is about $6 at best and up to ~$21 (Adafruit 5412 magnetic cable + polarity magnets),
   with the cable's head geometry unpublished. The gap is over $2, so USB-C. Breakdown in
   [parts.md](parts.md#10-charging-connector).
3. **Display:** rigid glass GDEY0154D67 (fully specified). The metal back plate protects it; the
   flexible GDEW0213I5F stays as an alternative only.
4. **Full refresh:** the panel maker's minimum. GDEY0154D67 spec v1.2: a full refresh after 5
   consecutive partial/fast updates (note under 7-2), and a refresh at least every 24 h against image
   sticking (precaution 5). Both are the defaults in `power_budget.py`.
5. **Slot switch:** long-press Sync.
6. **Buttons:** ALPS SKSLLAE010 (600k presses).
7. **Enclosure:** printed frame with a metal back plate: 0.3 mm 304 stainless (see
   [stackup.md](stackup.md)). 5 mm still holds.
8. **Prototype budget:** about $150, approved.
9. **Protocol gaps: resolved** on `main` in commit 5c3c221 ("Core: battery level and reset-safe clock
   in the status frame"):
   - Status frame v2 carries `battery_mv` (mV, 0 = unknown), so the app can warn about a low battery.
     The firmware fills it from the SAADC VDDHDIV5 reading (see [parts.md](parts.md)).
   - Status also carries `resets`, and `Bookmark::saved` / `after_reset` / `clock_floor` let the
     firmware persist the log to flash and continue the clock after a reset (battery swap,
     brown-out, firmware update), so events logged before a reset keep correct times.

## Open questions

1. ~~Who prints the frame and who cuts the back plate?~~ The enclosure CAD assumes a print
   service, JLC3DP SLA resin (wall >= 0.8 mm, so the face is 1.0 mm, not the 0.6 mm assumed
   before), and OSH Cut 0.012" 304 shim stock for the plate (SendCutSend has no stainless under
   0.76 mm). Costs and assembly: [enclosure/README.md](enclosure/README.md). The owner has no
   printer: a print service it is.
2. From the CAD, decided 2026-12-16: ~42 g accepted, Up/Down right and Sync left, SLA resin first,
   lanyard hole kept, plate from OSH Cut. Still open: 49 mm width and the head's reach into the
   book, the switch on a 1.2 mm PCB (ask ALPS), cell termination (ask PowerStream). See
   [enclosure/README.md](enclosure/README.md#open-questions).
