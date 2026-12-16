# SyncMark hardware

Spec for the physical bookmark: a thin e-paper bookmark with Up / Down / Sync buttons and BLE to the
phone app, which relays everything to BookOrbit. No Wi-Fi, no credentials on the device. This pass
is a written spec and a prototype plan; there is no schematic or PCB yet.

## Summary

| Block | Choice | Key number |
|---|---|---|
| BLE module | Insight SiP **ISP1807-LR** (nRF52840, antenna in package); fallback Raytac MDBT50Q-1MV2 | 8 x 8 x **1.0 mm** |
| Display | Good Display **GDEY0154D67**, 1.54" 200 x 200, SSD1681 | 1.0 mm thick, 0.26 s partial, 1 uA deep sleep |
| Battery | PowerStream **PGEB016144** LiPo, 200 mAh; fallback GM201030-PCB 43 mAh | **1.0 mm** thick |
| Charger | TI **BQ25101** | 75 nA leakage, 1.6 x 0.9 mm |
| Regulator | none: nRF52840 runs from the cell on VDDH, REG0 feeds the panel | |
| Battery sense | nRF52840 SAADC VDDHDIV5 | no parts |
| Protection | ABLIC **S-82M1A** + dual FET; TI TPD1E10B06 ESD | 0.6 uA |
| Buttons | ALPS **SKSLLAE010** (600k cycles); Panasonic EVQ-P7A01P if height wins | side push, 1.6 mm above PCB |
| Charging | edge pads + magnetic pogo cable (USB-C mid-mount as fallback) | 0 mm added |
| **Battery life** | 150 page turns/day, 1 sync/day | **~5 months (43 mAh) to over a year (200 mAh)** |
| **Thickness** | parts side by side, not stacked | **~3.5 mm** recommended build, ~4.5 mm conservative |

## Files

| File | What it holds |
|---|---|
| [requirements.md](requirements.md) | Functional, power, charging, physical and manufacturing requirements with targets |
| [parts.md](parts.md) | Block diagram and one recommended part per block with alternatives, specs and links |
| [power-budget.md](power-budget.md) | Energy model, sources for every figure, days per charge |
| [power_budget.py](power_budget.py) | The script behind it: `nix shell nixpkgs#python3 -c python3 hardware/power_budget.py --help` |
| [stackup.md](stackup.md) | Thickness per zone and per build; what drives the 5 mm |
| [prototype-bom.md](prototype-bom.md) | Solderless dev-kit prototype to buy first, current measurement, Renode/Wokwi mapping |

How they fit: requirements set the targets; parts picks components against them; power-budget and
stackup check the picks against the battery-life and thickness targets; prototype-bom is how the
firmware and the power numbers get validated before a custom PCB is ordered.

## Assumptions

- **No hand-soldering by the owner.** The prototype is solderless (dev kit + jumper wires). The
  custom board is fully assembled by the PCB house (JLCPCB/PCBWay); the e-paper FPC goes into an
  on-board ZIF connector and the battery plugs in (or the cell vendor/assembler attaches it).
- nRF52840 is the MCU. ESP32-C3 is the only alternative worth keeping in mind, and only if direct
  Wi-Fi to BookOrbit is ever wanted (thicker module, higher sleep current, no Renode).
- The bookmark is about 48 x 150 mm with the display and buttons in the part that sticks out of the
  book (proposal, see open questions).
- Figures marked **unverified** in the other files could not be confirmed from a manufacturer or
  distributor page and need checking before the PCB is ordered.

## Open questions for the owner

1. **Outline and layout.** Is ~48 x 150 mm with the display in the top part that sticks out of the
   book right? It decides the cell (44 x 61 mm needs 48 mm width) and whether the display is readable
   while the book is closed.
2. **Charging: pogo pads or USB-C?** Pads + a magnetic cable keep it ~3.5 mm and sealed but need a
   special cable; USB-C takes any cable but sets the thickness at ~4.4 mm at that end.
3. **Display: rigid 1.54" glass or flexible 2.13"?** Glass (GDEY0154D67) has the best data and is
   square; the flexible GDEW0213I5F (0.3 mm, less documented) survives book pressure without a
   metal stiffener.
4. **Full-refresh policy.** Good Display recommends a full refresh (2 s, flashes) after 5 partial
   ones. Every 5 page turns, every 20, or only on slot change / sync? Battery impact is small either
   way; it is a ghosting vs flashing trade-off.
5. **Slot switch gesture.** Long-press Sync or Up+Down together?
6. **Button life vs height.** EVQ-P7 is lower (1.35 mm) but rated 100k cycles (~2 years at 150
   turns/day on Up); ALPS SKSL is 1.6 mm and 600k cycles.
7. **Enclosure.** 3D-printed (SLA/MJF) shell, or printed frame with a thin metal back plate for
   stiffness? Who prints it (service vs own printer)?
8. **Protocol gaps found while specifying** (would change `syncmark-core`, not done here):
   - No battery level in the Status frame; the app cannot warn about a low battery.
   - Time is seconds since boot. After a reset (battery swap, brown-out, firmware update) the clock
     restarts at 0, so events logged before the reset get wrong wall-clock times at the next sync.
     A boot counter or "epoch" in Status/events, or persisting the RTC offset, would fix it.
   - Pending count is `u16`; fine for the 4096-event log proposed here.
9. **Budget.** Phase 1 prototype is about $150 (DK + panel module + PPK2). OK?
