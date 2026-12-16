# SyncMark thickness stack-up

**Verdict: 5 mm is achievable with margin, as long as the parts sit side by side along the bookmark
instead of on top of each other.** With the recommended parts the thickest zone is about 3.5 mm (3.3 mm with the lower, shorter-lived EVQ-P7 buttons);
with the conservative fallbacks (MDBT50Q module, 3 mm cell, USB-C) it is about 4.5 mm. Stacking
everything in one column would be about 6.4 mm.

What drives thickness, in order: **the battery**, **the charging connector** (USB-C only),
**the enclosure walls** (1.2 mm of every zone), then the radio module (only if it is the 2 mm one).

## Layout assumption

A bookmark is long and flat, so it is split into zones along its length (proposal, ~48 x 150 mm):

```
 ┌──────────────── head: sticks out of the book (~45 mm) ────────────────┐
 │  [ e-paper 31.8 x 37.3 ]   [module][charger][ZIF]   buttons on edges  │
 ├───────────────── tail: between the pages (~105 mm) ───────────────────┤
 │  [ LiPo pouch, e.g. 44 x 61 x 1.0 mm ]                  pogo pads/USB │
 └───────────────────────────────────────────────────────────────────────┘
```

Thickness is set by the thickest zone, and the tail can be thinner than the head (a slight wedge
helps it sit in the book).

## Assumptions (not from datasheets)

| Item | Value | Why |
|---|---|---|
| Enclosure wall, each face | 0.6 mm | Practical minimum for SLA/MJF printing or a 2-part shell; 0.3-0.5 mm possible with a metal back plate (**assumption**) |
| Display window | 0.5 mm clear PC/PMMA bonded in the front wall (**assumption**) | Protects the glass from point loads |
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
| Back wall | 0.6 | assumption |
| **Total** | **2.9** | |

With the flexible GDEW0213I5F (0.3 mm, reseller figure) this zone drops to about 2.2 mm.

### Electronics zone (head)

| Layer | ISP1807 build | MDBT50Q build | Source |
|---|---|---|---|
| Front wall | 0.6 | 0.6 | assumption |
| Clearance | 0.1 | 0.1 | assumption |
| Tallest top-side part | 1.2 (47 uH inductor, height **unverified**; module 1.0, ZIF 0.9) | 2.05 (module) | parts.md |
| PCB | 0.6 | 0.6 | |
| Back wall | 0.6 | 0.6 | assumption |
| **Total** | **3.1** | **3.95** | |

### Button edge (head)

| Layer | EVQ-P7A01P | SKSLLAE010 (half-mount) |
|---|---|---|
| Walls + clearance | 1.3 | 1.3 |
| Switch above PCB | 1.35 | 1.6 (body sinks 0.6 into a board cutout) |
| PCB | 0.6 | 0.6 |
| **Total** | **3.25** | **3.5** |

### Battery zone (tail)

| Layer | PGEB016144 | GM201030-PCB | DNK302030 |
|---|---|---|---|
| Walls | 1.2 | 1.2 | 1.2 |
| Adhesive | 0.1 | 0.1 | 0.1 |
| Cell | 1.0 | 2.0 | 3.0 |
| Swelling allowance | 0.2 | 0.2 | 0.2 |
| **Total** | **2.5** | **3.5** | **4.5** |

The protector, FETs and battery connector (Pico-EZmate Slim, 1.2 mm mated) sit on a PCB tongue at
the head end of the cell, so they fall in the electronics-zone budget.

### Charging connector (tail end or head side)

| Option | Total | Notes |
|---|---|---|
| Edge contact pads + magnetic pogo cable | same as the zone it sits in | pins live in the cable |
| USB-C mid-mount (Molex 2169900002) | 0.6 + ~3.2 + 0.6 = **~4.4** | shell height ~3.2 mm **unverified** for this part; board sits in a cutout |

## Builds

| Build | Display | Electronics | Buttons | Battery | Connector | **Max** |
|---|---|---|---|---|---|---|
| Recommended: ISP1807, SKSL, PGEB016144, pogo pads | 2.9 | 3.1 | 3.5 | 2.5 | - | **3.5** |
| Thinnest: same with EVQ-P7 buttons | 2.9 | 3.1 | 3.25 | 2.5 | - | **3.3** |
| Conservative: MDBT50Q, SKSL, DNK302030, USB-C | 2.9 | 3.95 | 3.5 | 4.5 | 4.4 | **4.5** |
| Everything stacked in one column (MDBT50Q, 2 mm cell, parts on both board sides) | 0.5 + 0.1 + 1.0 + 0.1 + 0.6 PCB + 1.2 bottom parts + 0.1 + 2.0 cell + 0.2 + 0.6 | | | | | **6.4** |

## Mechanical risks

- **Panel glass under book pressure.** The GDEY panels are glass. In a 3 mm bookmark the shell has
  little bending stiffness, so a book on top or flexing the tail can crack the panel. Mitigations:
  put the panel in the head (outside the book), add a 0.3 mm stainless or aluminium stiffener behind
  the display zone (keep it clear of the antenna end), or use the flexible GDEW0213I5F.
- **Battery under pressure.** Pouch cells tolerate even pressure but not point loads or bending;
  keep the tail flat with no ribs pressing on the cell.
- **Antenna.** Keep metal (stiffener, cell) away from the module's antenna end per its keep-out
  drawing; place the module at the head's outer corner.
