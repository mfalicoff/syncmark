# SyncMark thickness stack-up

**Verdict: 5 mm holds with the decided build (USB-C, metal back plate): about 4.4 mm at the USB-C
receptacle, 3.1-3.3 mm over the rest of the head, 2.3 mm over the battery.** This works only
because the parts sit side by side along the bookmark; stacking everything in one column would be
about 6.4 mm.

What drives thickness, in order: **the USB-C receptacle** (~3.26 mm shell, **unverified** for the
chosen part), **the battery**, **the enclosure faces** (1.0-1.2 mm per zone), then the radio module
(only if it is the 2 mm MDBT50Q).

## Layout (approved 2026-12-16, ~48 x 150 mm)

```
 ┌──────────────── head: sticks out of the book (~45 mm) ─────── USB-C ──┐
 │  [ e-paper 31.8 x 37.3 ]   [module*][charger][ZIF]   buttons on edges  │
 ├───────────────── tail: between the pages (~105 mm) ───────────────────┤
 │  [ LiPo pouch, 44 x 61 x 1.0 mm ]                                      │
 └───────────────────────────────────────────────────────────────────────┘
   back plate: 0.3 mm stainless under everything except the module corner (*)
```

The thickest point (USB-C) is in the head, outside the book; the tail that sits between pages is
the thinnest part, so the bookmark is a slight wedge.

## Enclosure: printed frame + metal back plate (decided 2026-12-16)

| Part | Suggestion | Why |
|---|---|---|
| Back plate | **0.3 mm 304 stainless steel**, laser-cut, deburred, edges inside the frame lip; bonded with 0.1 mm PSA | Bending stiffness scales with E x t^3: 193 GPa x 0.3^3 is about 10 x that of a 0.6 mm printed resin wall (~2.5 GPa, **assumption**), while being thinner. 304 is non-magnetic and does not rust |
| Plate cut-out | Plate stops short of the module's antenna corner; that corner keeps a 0.6 mm printed back | Metal near the antenna detunes it (R2); follow the module's keep-out drawing |
| Alternative plate | 0.4 mm 6061 aluminium | Lighter, similar stiffness (69 GPa x 0.4^3), 0.1 mm thicker, softer surface |
| Frame | SLA or MJF print: front face 0.6 mm with a 0.5 mm clear window over the panel, side walls, button flexures | Printing service or own printer: open question in the README |

The panel spec itself says not to put pressure on the panel (GDEY0154D67 spec, precaution 1): the
plate carries book pressure and bending, and the panel is bonded to it through the PCB.

## Assumptions (not from datasheets)

| Item | Value | Why |
|---|---|---|
| Printed wall, each face | 0.6 mm | Practical minimum for SLA/MJF (**assumption**) |
| Back plate + adhesive | 0.3 + 0.1 = 0.4 mm | Sheet gauge + PSA tape (**assumption**) |
| Display window | 0.5 mm clear PC/PMMA bonded in the front face (**assumption**) | Protects the glass from point loads |
| Adhesive / foam layers | 0.1 mm each | Typical PSA tape (**assumption**) |
| Component-to-wall clearance | 0.1 mm | Tolerance (**assumption**) |
| Battery swelling allowance | 0.2 mm | ~8-10 % of cell thickness, **unverified** rule of thumb |
| PCB | 0.6 mm | Standard thin FR-4 option at JLCPCB/PCBWay |

## Zone stacks (mm)

### Display zone (head)

Nothing is placed on the PCB under the panel.

| Layer | Thickness | Source |
|---|---|---|
| Front window | 0.5 | assumption |
| Adhesive | 0.1 | assumption |
| GDEY0154D67 panel | 1.0 | Good Display spec v1.2 |
| Foam / adhesive | 0.1 | assumption |
| PCB | 0.6 | |
| Back plate + PSA | 0.4 | assumption |
| **Total** | **2.7** | |

### Electronics zone (head, module corner keeps a printed back)

| Layer | ISP1807 (chosen) | MDBT50Q (fallback) | Source |
|---|---|---|---|
| Front face | 0.6 | 0.6 | assumption |
| Clearance | 0.1 | 0.1 | assumption |
| Tallest top-side part | 1.2 (47 uH inductor, height **unverified**; module 1.0, ZIF 0.9) | 2.05 (module) | parts.md |
| PCB | 0.6 | 0.6 | |
| Printed back (antenna corner) | 0.6 | 0.6 | assumption |
| **Total** | **3.1** | **3.95** | |

### Button edge (head)

| Layer | SKSLLAE010 (chosen, half-mount) |
|---|---|
| Front face + clearance | 0.7 |
| Switch above PCB | 1.6 (body sinks 0.6 into a board cutout) |
| PCB | 0.6 |
| Back plate + PSA | 0.4 |
| **Total** | **3.3** |

### USB-C receptacle (head edge)

| Layer | Thickness |
|---|---|
| Front face + clearance | 0.7 |
| Receptacle shell (board sits in its recess) | ~3.26 (**unverified** for XUNPU TYPEC-302-BRP16SC16) |
| Back plate + PSA | 0.4 |
| **Total** | **~4.4** (4.6 with a printed back instead of the plate) |

### Battery zone (tail)

| Layer | PGEB016144 (chosen) | GM201030-PCB | DNK302030 |
|---|---|---|---|
| Front face | 0.6 | 0.6 | 0.6 |
| Back plate + PSA | 0.4 | 0.4 | 0.4 |
| Adhesive | 0.1 | 0.1 | 0.1 |
| Cell | 1.0 | 2.0 | 3.0 |
| Swelling allowance | 0.2 | 0.2 | 0.2 |
| **Total** | **2.3** | **3.3** | **4.3** |

The protector, FETs and battery connector (Pico-EZmate Slim, 1.2 mm mated) sit on a PCB tongue at
the head end of the cell, so they fall in the electronics-zone budget.

## Builds

| Build | Display | Electronics | Buttons | USB-C | Battery | **Max** |
|---|---|---|---|---|---|---|
| **Decided:** ISP1807, SKSLLAE010, PGEB016144, USB-C, steel plate | 2.7 | 3.1 | 3.3 | 4.4 | 2.3 | **4.4** |
| Fallback parts: MDBT50Q, DNK302030 | 2.7 | 3.95 | 3.3 | 4.4 | 4.3 | **4.4** |
| Worst case: fallback parts, printed back instead of plate | 2.9 | 3.95 | 3.5 | 4.6 | 4.5 | **4.6** |
| Everything stacked in one column (for reference) | | | | | | **6.4** |

Margin to 5 mm: ~0.6 mm. The one number that could eat it is the USB-C shell height; check the
XUNPU drawing (or measure a sample) before freezing the frame.

## Mechanical risks

- **Panel glass under book pressure.** Handled by the steel plate; keep the panel bonded flat to the
  PCB/plate with no voids, and leave a 0.1-0.2 mm gap between window and glass so a press on the
  window does not load the panel.
- **USB-C opening** weakens the head edge; put the receptacle between frame ribs and let the plate
  run under it.
- **Battery under pressure.** Pouch cells tolerate even pressure but not point loads or bending;
  keep the tail flat with no ribs pressing on the cell.
- **Antenna.** Keep the plate and the cell away from the module's antenna end per its keep-out
  drawing; module at the head's outer corner.
