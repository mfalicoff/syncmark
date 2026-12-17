# SyncMark hardware requirements

Targets for the first custom board. "Shall" items are hard requirements; "target" items are what we
design for and verify on the prototype. Numbers in brackets are where the figure comes from.

## Context

- Single user, personal project, not sold. No certification work beyond using a pre-certified radio
  module.
- The firmware core is `crates/syncmark-core`: a state machine with 4 book slots, pages 1..9999, a
  page-event log of `N` events (11 bytes each on the wire) and a BLE frame format with
  `MAX_FRAME = 244` bytes (one notification at a 247-byte ATT MTU), 21 events per frame.
- The bookmark talks only to the phone app over BLE. No Wi-Fi, no credentials on the device.
- **No hand-soldering by the owner.** The custom board is fully factory-assembled (JLCPCB/PCBWay
  PCBA). Every part must be machine-placeable, and everything the owner connects (battery, display)
  must plug in.

## Functional

| ID | Requirement | Target / acceptance |
|---|---|---|
| F1 | Three buttons: Up, Down, Sync | Each press registers once (debounced), at any time, including from deep sleep |
| F2 | Slot switch (4 slots) without a fourth button | **Long-press Sync** (>= 1 s) maps to `Input::NextSlot` (decided 2026-12-16); a short press stays `Input::Sync` |
| F3 | Button to screen latency | Page number visibly changed <= 0.5 s after press (panel partial update is 0.26 s [GDEY0154D67 spec]) |
| F4 | Display shows page (up to 4 digits), slot (1-4), sync state (idle/syncing/synced/failed) and a pending-events or low-battery hint | Readable at arm's length; digits >= 10 mm tall on a 27 x 27 mm active area |
| F5 | Display keeps the image with no power | Inherent to e-paper; device may be fully asleep for weeks with the last page shown |
| F5a | Refresh policy: panel maker's minimum | Full refresh after **5** consecutive partial/fast updates, and at least **once every 24 h** (RTC wake if the bookmark was not used); white image before long storage [GDEY0154D67 spec v1.2, note under 7-2 and precaution 5] |
| F6 | Page-event log in RAM, persisted to flash | Survives reset/brown-out; no more than the event in progress lost on a power cut. Uses `Bookmark::saved` / `after_reset` / `clock_floor` so the clock continues after a reset (core commit 5c3c221) |
| F7 | Log capacity | >= 4096 events (45 KB at 11 B): >= 13 days at 300 turns/day without a sync. Overflow drops oldest and counts `dropped` (already in the core) |
| F8 | Slot state persisted | Pages for 4 slots + current slot + `page_since_s` saved in flash, restored at boot (`Bookmark::restore`) |
| F9 | Timekeeping | Monotonic seconds-since-boot from a 32.768 kHz crystal RTC; drift <= 60 s over 30 days without sync (<= 23 ppm) |
| F10 | Sync over BLE | Sync press starts advertising; phone connects, receives Status + Events frames, sends Ack. BLE 5, 2M PHY, DLE, ATT MTU 247 |
| F11 | Sync duration | <= 10 s from press to "synced" with the app open; a full 4096-event log (196 frames) in <= 5 s once connected |
| F12 | Sync range | Works at >= 2 m from the phone, through a book, at 0 dBm TX |
| F13 | Battery level | Measured at each sync and on wake from long sleep; reported to the app in Status v2 `battery_mv` (core commit 5c3c221) and shown on screen below ~15 % |
| F14 | Firmware update | Over SWD via a tag-connect style pad footprint (no connector), and later BLE DFU from the app |

## Power

| ID | Requirement | Target |
|---|---|---|
| P1 | Battery life per charge | Goal "weeks"; design target >= 60 days at 150 page turns/day + 1 sync/day (model in `power-budget.md` gives months) |
| P2 | Sleep floor (everything) | <= 6 uA total at 3.7 V |
| P3 | Energy per page turn | <= 0.5 uAh average including periodic full refreshes |
| P4 | Energy per sync | <= 5 uAh (10 s radio on) |
| P5 | Shelf / ship mode | Optional: storage for months without deep discharge; protector cuts at ~2.5-3.0 V |
| P6 | No always-on LEDs, no pull-up paths that conduct while a button is idle | Buttons to ground with internal pull-ups; nothing draws current at rest |

## Charging

| ID | Requirement | Target |
|---|---|---|
| C1 | Charge from any USB 5 V source | **USB-C** recessed receptacle with 5.1 kOhm CC pull-downs, works with A-to-C and C-to-C cables (decided 2026-12-16 on cost, see `parts.md`) |
| C2 | Charge current | 0.5 C to 1 C of the chosen cell (20-150 mA), set by one resistor |
| C3 | Charge time | <= 3 h from empty |
| C4 | Charging indication | Shown on the e-paper (firmware reads charger status pin), no LED needed |
| C5 | Input protection | ESD on VBUS and data/contacts; charger tolerates >= 20 V abs max on input |

## Battery

| ID | Requirement | Target |
|---|---|---|
| B1 | Chemistry | Single-cell LiPo pouch, 3.7 V nominal, 4.2 V full |
| B2 | Protection | Over-charge, over-discharge, over-current, short circuit; protector quiescent <= 1 uA |
| B3 | Thickness | <= 2.0 mm preferred, <= 3.0 mm acceptable (drives total thickness) |
| B4 | Connection | Plugs into a board connector, or tabs welded to a flex by the cell vendor; never hand-soldered |
| B5 | Swelling allowance | Enclosure leaves >= 0.2 mm (about 8-10 % of cell thickness, **unverified** rule of thumb) |

## Physical

| ID | Requirement | Target |
|---|---|---|
| M1 | Total thickness | <= 5.0 mm (owner-accepted); stretch goal <= 4.0 mm. Breakdown in `stackup.md` |
| M2 | Outline | About 48 x 150 mm approved 2026-12-16; the CAD makes it **49 x 150 mm** so the 44 mm cell fits inside 2.0 mm walls. The head (display, buttons, electronics, USB-C) sticks out of the book; the tail holds the battery between the pages. Layout: `enclosure/out/placement.png` |
| M3 | Mass | <= 25 g. **Not met by the CAD: ~42 g**, of which the 0.3 mm steel plate is ~16 g (open question in `enclosure/README.md`) |
| M4 | Buttons | ALPS SKSLLAE010 (decided 2026-12-16): side-actuated, travel >= 0.15 mm with a clear click, actuation force 1.6-2.2 N, life >= 300k cycles for Up (300 turns/day for 3 years) |
| M5 | Display window | Covers the panel; panel never carries a point load |
| M6 | Pressure in a closed book | Survives a stack of books on top (target 5 kg spread over the face) with no panel crack: rigid glass panel behind a **0.3 mm 304 stainless back plate** bonded to a printed frame (decided 2026-12-16) |
| M7 | Bending | Survives being flexed by page pressure; the back plate, not the panel glass, carries bending loads. Plate stops 3 mm short of the antenna keep-out (R2) and is notched under the USB-C shell |
| M8 | Drop | 1 m onto a hard floor, 10 times, no functional damage |
| M9 | Temperature | Operates 0-40 C (panel spec is 0-50 C operating [GDEY0154D67]) |
| M10 | Paper safety | No sharp edges, no exposed conductive parts that can mark pages; radius >= 1 mm on the front edges, 0.8 mm on the back perimeter (the frame lip that hides the steel edge is 1.2 mm wide; a 1 mm radius there would leave a knife edge) |

## Radio and compliance

| ID | Requirement | Target |
|---|---|---|
| R1 | BLE module | nRF52840-based, pre-certified (FCC/CE at least), integrated antenna |
| R2 | Antenna keep-out | ISP1807: antenna edge of the module on the board edge, 18 x 4 mm keep-out (no copper, traces or parts on any layer) along that edge [datasheet R19 §4.3]; away from the battery and the metal back plate (plate >= 3 mm from the keep-out) |
| R3 | TX power | 0 dBm default, configurable up to +8 dBm |

## Manufacturing

| ID | Requirement | Target |
|---|---|---|
| X1 | Board fully assembled by the PCB house | Single-sided placement where possible; parts from the assembler's library or turnkey-sourced |
| X2 | No owner soldering | Display FPC into a ZIF connector; battery on a connector; programming via a Tag-Connect-style SWD pad footprint |
| X3 | PCB | **1.2 mm** FR-4 (was 0.6: the USB-C receptacle sinks 1.6 mm below the board top, see `stackup.md`), 4 layers (module ground and antenna rules), ENIG finish. Outline and keep-outs: `enclosure/out/pcb-outline.dxf` |
