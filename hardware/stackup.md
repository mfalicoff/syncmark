# SyncMark thickness stack-up

**Verdict: 5 mm holds. The CAD in [`enclosure/`](enclosure/README.md) gives a flat 4.38 mm head
and a 2.63 mm tail.** The head is set by the side-push buttons and the USB-C receptacle (both
~1.6 mm above a 1.2 mm PCB); the tail by the 1.0 mm cell under a 1.0 mm printed face. This works
only because the parts sit side by side; stacking everything in one column would be ~6.4 mm.

The numbers below come from `enclosure/params.py` and are checked by `enclosure/run.sh` (results
in [`enclosure/out/checks.md`](enclosure/out/checks.md)). An earlier hand estimate (before the
CAD) is kept in the last column of the zone table for comparison.

## Layout (~49 x 150 mm; drawing: [`enclosure/out/placement.png`](enclosure/out/placement.png))

```
 ┌ module (antenna edge, no plate) ──── USB-C ──────────── lanyard ┐  head, Y 80-150
 │ Sync ▶   [ e-paper in a PCB cutout, on the steel ]   ◀ Up / Down │  4.38 mm
 │ ─ ─ ─ ─ ─ ─ ─ ─ book edge (Y ~104) ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ │
 │   boost parts   FPC ─▶ ZIF   SWD pads, protector, battery plug    │
 ├──────────────── 6.5 mm ramp ──────────────────────────────────────┤
 │  [ LiPo pouch, 44 x 61 x 1.0 mm ]                                 │  tail, 2.63 mm
 └───────────────────────────────────────────────────────────────────┘
   back plate: 0.3 mm stainless under everything except the antenna edge and the USB-C shell
```

## Enclosure: printed frame + metal back plate (decided 2026-12-16)

| Part | Choice | Why |
|---|---|---|
| Back plate | **0.3 mm 304 stainless** (OSH Cut 0.012" shim stock; SendCutSend has nothing under 0.76 mm), inset 1.2 mm under a frame lip; bonded with **3M 468MP** (0.13 mm) | Bending stiffness scales with E x t^3: 193 GPa x 0.3^3 is about 10 x that of a 0.6 mm printed resin wall (~2.5 GPa, **assumption**), while being thinner. 304 is non-magnetic and does not rust |
| Plate notches | Stops 3 mm short of the module's 18 x 4 mm antenna keep-out; a second notch under the USB-C shell, whose bottom is flush with the back face | Metal near the antenna detunes it (R2); the shell sinks 1.6 mm below the PCB top |
| Alternative plate | 0.4 mm 6061 aluminium | Lighter (-9 g), 85 % of the stiffness (69 GPa x 0.4^3), 0.1 mm thicker |
| Frame | SLA resin at JLC3DP (wall >= 0.8 mm rule): 1.0 mm face, 2.0 mm side walls (1.2 lip + 0.8 bond land), bezel ring, button flexures in the side walls, solid tail tip | Service rules in `enclosure/README.md` |

The panel spec says not to put pressure on the panel (GDEY0154D67 spec, precaution 1). The panel
sits in a cutout of the 1.2 mm PCB, taped straight to the plate; the board around it is 0.2 mm
taller than the glass, the bezel stays 0.4 mm above it and the window 2.45 mm above it.

## Fixed inputs

| Item | Value | Source |
|---|---|---|
| Printed face | 1.0 mm | JLC3DP SLA: >= 0.8 mm, 1.0 mm for ~50 mm spans |
| Back plate + tape | 0.30 + 0.13 = 0.43 mm | OSH Cut shim stock; 3M 468MP |
| PCB | **1.2 mm** (was 0.6) | The XUNPU USB-C sinks 1.60 mm below the PCB top (drawing rev A): on a 1.2 mm board on the plate its bottom lands flush with the back face |
| Display window | 0.5 mm clear polycarbonate, flush with the face, on a printed ledge | design choice |
| Part to face clearance | 0.15 mm | design choice (JLC SLA tolerance +-0.2 mm on the part, much less locally) |
| Battery swelling allowance | 0.2 mm | ~8-10 % of cell thickness, **unverified** rule of thumb |

## Zone stacks (mm, from the CAD)

| Zone | Stack, back to front | Needed | **CAD** | Hand estimate before |
|---|---|---|---|---|
| Button edge | plate 0.30, tape 0.13, PCB 1.20, SKSLLAE010 1.60 above the PCB, 0.15, face 1.00 | 4.38 | **4.38** | 3.3 |
| USB-C | shell 3.16 **[I]** from Z 0.03 (plate notch), 0.19, face 1.00 | 4.34 | **4.38** | 4.4 |
| Electronics (module) | 0.43, PCB 1.20, ISP1807 1.00, 0.15, face 1.00 | 3.78 | **4.38** | 3.1 |
| Display | 0.43, panel 1.00, 2.45 air, window 0.50 (flush) | 2.58 | **4.38** | 2.7 |
| FPC / ZIF (inside the book) | 0.43, PCB 1.20, FH19SC 0.90, 0.15, face 1.00 | 3.68 | **4.38** | - |
| Battery (tail) | 0.43, cell 1.00, swell 0.20, face 1.00 | 2.63 | **2.63** | 2.3 |

The head is one flat face (a stepped face would save nothing at the tallest points and look
worse). The old estimate had the buttons on a 0.6 mm PCB and a 0.6 mm face, and had the USB shell
at 3.26 mm with the board in its middle; the real drawing puts the board on top of the shell's
lower 1.6 mm, which is what moves the PCB to 1.2 mm.

## Builds

| Build | Head | Tail | **Max** |
|---|---|---|---|
| **Decided:** ISP1807, SKSLLAE010, PGEB016144, USB-C, 0.3 mm steel | 4.38 | 2.63 | **4.38** |
| 0.4 mm aluminium plate | 4.48 | 2.73 | 4.48 |
| MDBT50Q module (2.05 mm) | 4.38 (module 4.83 locally) | 2.63 | **4.83** |
| DNK302030 cell (3.0 mm) | 4.38 | 4.63 | 4.63 |
| Everything stacked in one column (for reference) | | | ~6.4 |

Margin to 5 mm: 0.62 mm. The one unverified number left in the head is the USB-C shell height
(3.16 mm scaled from the drawing, not dimensioned): measure a sample.

## Mechanical risks

- **Panel glass under book pressure.** Handled by the plate, the PCB pocket and the bezel gap
  above. Bond the panel flat to the plate with no voids (press it through the window opening with
  a flat foam pad during assembly).
- **USB-C opening** weakens the end wall; the PCB tongue fills the slot under the shell and the
  bridge above it is 0.99 mm.
- **Battery under pressure.** Pouch cells tolerate even pressure but not point loads or bending;
  the tail has no ribs over the cell.
- **Antenna.** Plate 3 mm from the keep-out, USB shell 7.2 mm; the datasheet gives no housing
  metal distance, so verify range on the first board (requirement F12).
- **Mass.** ~42 g with the steel plate (target 25 g): see the open questions in
  [`enclosure/README.md`](enclosure/README.md).
