# SyncMark enclosure (parametric CAD)

Mechanical-first design of the real bookmark: a 3D-printed frame bonded to a 0.3 mm 304 stainless
back plate. The enclosure fixes the PCB outline, the positions of the parts the frame touches
(module, USB-C, FPC connector, buttons, panel cutout) and the keep-outs; the KiCad board follows
[`out/pcb-outline.dxf`](out/pcb-outline.dxf) and [`out/placement.md`](out/placement.md).

![assembled](out/renders/iso.png)

## Files

| File | What it is |
|---|---|
| [`params.py`](params.py) | **Every dimension**, named, with its source: datasheet value [V], value inferred from a drawing [I] (treat as unverified), design choice [A], service rule [S] |
| [`model.py`](model.py) | build123d geometry: frame, plate, PCB, parts as simple bodies, tape layers |
| [`checks.py`](checks.py) | Interference, clearances, minimum wall, thickness per zone, antenna clearance, mass |
| [`outputs.py`](outputs.py), [`render.py`](render.py) | STEP/STL/DXF export, placement drawing, renders (software z-buffer, no GPU) |
| [`run.sh`](run.sh), [`build.py`](build.py), [`requirements.txt`](requirements.txt) | Entry point and pinned Python deps |
| `out/frame.step`, `out/frame.stl` | The part to print |
| `out/assembly.step` | Everything (frame, plate, tape, PCB, panel, parts) for fit checks in any CAD viewer |
| `out/back-plate.dxf` | Flat pattern of the plate, layer `CUT`, mm |
| `out/pcb-outline.dxf` | Layers `Edge.Cuts` (board outline with all cutouts), `KEEPOUT`, `COMPONENTS`, `FRAME_INNER`, `PLATE` |
| `out/placement.png` / `.svg` / `.md` | Placement and keep-out drawing with the coordinate table |
| `out/checks.md` | Output of the last check run |
| `out/renders/*.png` | top, bottom, iso, exploded, inside-head, frame-inside, four sections |

## Regenerate

```sh
hardware/enclosure/run.sh            # checks + every output (~5 min; most of it is the wall scan)
hardware/enclosure/run.sh checks     # checks only
hardware/enclosure/run.sh interf     # interference only (~30 s)
hardware/enclosure/run.sh out        # outputs only, keeps out/checks.md
```

build123d is not in nixpkgs, so `run.sh` creates a uv venv in `~/.cache/syncmark-cad` (Python 3.12
from nixpkgs, packages from `requirements.txt`) and points the manylinux OpenCascade wheel at
nixpkgs' `libGL`/`libstdc++`. Change a number in `params.py`, rerun, and every output and check
follows. `PROCESS = "MJF"` switches the wall/clearance rules to JLC's MJF set (the flexure tab goes
to 1.0 mm).

Coordinates everywhere (DXFs included): X from the left edge seen from the display side, Y from
the tail tip (0) to the head end (150), Z from the outer back face (0).

## Design

### Layout (front view)

```
 Y=150 ┌─ module ISP1807 ──────────────── USB-C ──────────── lanyard ─┐  head: out of the book,
       │  antenna edge + 18 mm keep-out    (end wall)   charger, ESD  │  4.38 mm, flat face
       │  (no plate behind it)                                        │
       │        ┌──────── 0.5 mm PC window ────────┐                  │ ◀ Up
 Sync ▶│        │  GDEY0154D67 in a PCB cutout,    │                  │
       │        │  taped straight to the steel     │                  │ ◀ Down
 Y=104 ┼ ─ ─ ─ ─└──────── book edge (assumed) ─────┘─ ─ ─ ─ ─ ─ ─ ─ ─┤
       │  boost parts     FPC ─▶ ZIF (FH19SC)     SWD pads, protector │
 Y=80  ├── PCB ends; 6.5 mm ramp on the face ─────────────────────────┤
       │   LiPo PGEB016144 44 x 61 x 1.0 (bay 45.0 wide)               │  tail: between pages,
       │                                                                │  2.63 mm
 Y=0   └──────────── solid printed tail tip (R8 corners) ──────────────┘
```

Exact positions: [`out/placement.png`](out/placement.png) and [`out/placement.md`](out/placement.md).

Outline **49 x 150 mm** (1 mm wider than the 48 asked: the 44 mm cell needs a 45 mm bay inside
2.0 mm walls). Head corners R4, tail corners R8, front edges R1.0, back edges R0.8.

### Thickness (from the CAD; `out/checks.md` has the full stacks)

| Zone | What sets it | Needed | **CAD envelope** | stackup.md before |
|---|---|---|---|---|
| Button edge | plate 0.30 + tape 0.13 + PCB 1.20 + switch 1.60 + 0.15 + face 1.00 | 4.38 | **4.38** | 3.3 |
| USB-C | shell 3.16 (bottom flush with the back, in a plate notch) + 0.19 + face 1.00 | 4.34 | **4.38** | 4.4 |
| Module | 0.43 + PCB 1.20 + module 1.00 + 0.15 + 1.00 | 3.78 | **4.38** | 3.1 |
| Display | 0.43 + panel 1.00 (+ 2.45 air + 0.5 window, flush) | 2.58 | **4.38** | 2.7 |
| FPC / ZIF (Y 80-104, inside the book) | 0.43 + PCB 1.20 + ZIF 0.90 + 0.15 + 1.00 | 3.68 | **4.38** | - |
| Battery (tail) | 0.43 + cell 1.00 + swell 0.20 + face 1.00 | 2.63 | **2.63** | 2.3 |

The head is one flat face at 4.38 mm (max 5 mm holds with 0.6 mm margin); the tail is 2.63 mm.
The tail is 0.33 mm thicker than the old estimate because the printed face is 1.0 mm (JLC's SLA
rule is 0.8 minimum and 1.0 for a ~50 mm span; 0.6 was an assumption) and the tape is 0.13 mm.
The full-height head reaches Y 80, so about 24 mm of it sits inside the book below the book edge.

**Why a 1.2 mm PCB** (was 0.6): the XUNPU receptacle is made to sink into a 1.6 mm board (shell
bottom 1.60 below the PCB top, [V]). On a 1.2 mm board lying on the taped plate the shell bottom
ends 0.03 mm above the outer back face, inside a plate notch: the thinnest stack that works. A 0.6
mm board would need a 1 mm spacer under the whole board (head 5.0 mm) or a shell sticking out of
the back.

### Protecting the glass panel

- The panel sits in a **cutout of the 1.2 mm PCB and is taped straight to the steel plate**. The
  board around it is 0.2 mm taller than the glass, so it forms the pocket: a load on the face goes
  into the PCB and the plate, never the glass.
- The **bezel** (printed ring under the face) lands on the PCB around the cutout (0.05 mm nominal
  gap, purple keep-out on the board) and stays **0.4 mm above the glass** over the panel border.
- The **window** is 0.5 mm polycarbonate, flush with the face, resting on a 1.9 mm thick printed
  ledge. It is 2.45 mm above the panel: a 5 N fingertip on its centre bends it about 0.9 mm
  (clamped-plate estimate), far from the glass.
- The **steel plate** (E x t^3 about 10x a 0.6 mm resin wall, see `stackup.md`) carries bending; it
  runs under the panel and the cell, and stops short of the antenna and the USB-C shell only.
- No rib or boss touches the cell; the tail face presses on it evenly at most (0.2 mm swell gap).

Section through the display: [`out/renders/section-display-long.png`](out/renders/section-display-long.png),
across: [`out/renders/section-display-across.png`](out/renders/section-display-across.png).

### Buttons (ALPS SKSLLAE010, side push)

Each switch sits in a 3.9 x 2.3 mm board notch; the board edge steps in 0.4 mm there so the stem
stays out of the wall. The frame's side wall carries a **cantilever flexure**: the outer 0.8 mm of
the wall, 9 mm long and 1.2 mm tall, freed by a 0.4 mm U-slot, with a 2.0 x 1.1 mm nub on the
inside that stops **0.15 mm** short of the stem (so print tolerance cannot pre-press the switch).
Press: 0.15 gap + 0.15 travel = 0.3 mm tab deflection; the tab adds ~0.7 N to the switch's 1.6 N
and bends to ~11 MPa (SLA resin, E ~2.5 GPa, assumption). Overtravel is stopped by the switch
(30 N stop strength), not by bending the tab. Up and Down are on the right edge (Y 130 / 114),
Sync on the left (Y 122), all outside the book. See
[`out/renders/section-button.png`](out/renders/section-button.png).

### USB-C, antenna, lanyard, joint

- **USB-C**: the PCB carries the receptacle on a 13.4 mm tongue into the end wall; the shell front
  is 0.3 mm behind the outer face, opening 9.34 mm wide and open from the back face to 3.39 mm, 0.99 mm bridge above it.
- **Antenna**: ISP1807 antenna edge on the board's top edge, 18 x 4 mm keep-out (datasheet R19
  §4.3) on the board edge. The plate stops 3 mm short of the keep-out (the datasheet gives no
  housing-metal distance; 3 mm is a choice); the USB shell is 7.2 mm away. Through the plate
  notch the bare FR-4 under the module is visible from the back.
- **Lanyard** hole: 2.0 mm, in the head's top-right corner radius, through a printed boss that goes
  through a plate hole: no thickness cost.
- **Joint**: one piece of **3M 468MP** (0.13 mm acrylic transfer tape) cut to the plate outline
  bonds the plate to the frame's 0.8 mm land, the tail block, the PCB, the panel and the cell. The
  window is held by a ring of the same tape. No screws.

### Mass

About **42 g** (plate 15.7, frame 11.0, cell 6, PCB 3.7, panel 2.2, USB-C, window and the rest ~4).
Accepted by the owner on 2026-12-16 (requirement M3 updated): the stiff steel plate protects the
glass panel, and weight can come down in a later revision.

## What to order

Prices checked 2026-12-16; **estimate** marks numbers without a published price.

| Item | Where / what | Spec | Per unit |
|---|---|---|---|
| Frame | [JLC3DP](https://jlc3dp.com/3d-printing-quote) SLA, **JLC Black resin** or 9600 white resin; upload `out/frame.stl`; finish: sanded (no spray paint: 0.1 mm coats would close the 0.4 mm flexure slots) | 9.1 cm^3, ~11 g; rules: wall >= 0.8, hole >= 1.0, fit clearance 0.2, +-0.2 mm ([guideline](https://jlc3dp.com/help/article/3d-printing-design-guideline)) | **$3-6 estimate** (no per-gram resin price published; MJF PA12 would be ~$3 at $0.275/g) + shipping ~$8-20 estimate |
| Back plate | [OSH Cut](https://www.oshcut.com/materialdetails/stainless-steel-shim-stock-304-18-8-hardened) 304 hardened shim stock **0.012" (0.30 mm)**, upload `out/back-plate.dxf`, add deburring | +-0.0006"; min hole 0.010", min part 0.1" (all features here are far larger) | **instant quote only, ~$10-25 estimate** |
| Plate, not used | JLCPCB SMT stencil, 304 laser-cut, 0.30 mm "special thickness"; would need the plate drawn as an aperture and support keeping the cut-out piece | +-0.003 mm cutting | ~$7-10 estimate; unverified that they accept it, so OSH Cut is the chosen source |
| Tape | 3M **468MP** 200MP transfer tape, 6" x 6" sheet ([CS Hyde](https://cshyde.com/printitem/3m-products/3m-adhesive-transfer-tapes/3m-468mp)) | 0.13 mm; one sheet covers the plate (47 x 148 mm) and the window ring | $2.69 per sheet (enough for ~2 units) |
| Window | 0.020" (0.5 mm) clear polycarbonate film, e.g. [Zoro 24 x 48"](https://www.zoro.com/zoro-select-colorless-polycarbonate-film-stock-48-l-x-24-w-x-0020-thick-bulk-pf-pc-82/i/G1491533/); cut 33 x 33 mm by hand, trim each corner 1.5 mm at 45 degrees | | $17.85 per sheet (hundreds of windows); ~$0.10 of material |

**Not possible: SendCutSend.** Its thinnest stainless is 304 at 0.030" (0.76 mm); no 0.3 mm
([materials](https://sendcutsend.com/materials/stainless-steel/)). PCBWay and JLCCNC sheet metal
start at 0.5 mm, Ponoko stainless at 0.4 mm. If OSH Cut refuses the job, 0.030" steel from
SendCutSend works mechanically but adds 0.46 mm and ~14 g.

**Enclosure cost for one unit: about $15-35 plus shipping** (frame $3-6, plate $10-25, tape ~$1.5,
window ~$0.1); the sheets of tape and polycarbonate cost $20 up front. Shipping from JLC3DP is the
largest single line for one unit; order the frame with the PCB/PCBA order to share it.

## Assembly (no soldering, no tools beyond a knife)

1. Wash the print with IPA, check that the three flexure slots are open (slide a 0.3 mm feeler
   or a blade through) and the tabs move.
2. Plug the panel FPC into J2 and close the latch; plug the cell into J3 (cell terminated by its
   vendor, see open questions). The PCB comes assembled from JLCPCB/PCBWay.
3. Lay the frame face down on a clean flat surface. Drop in the PCB (it rests on the bezel ring),
   the panel into its cutout (it rests on the bezel ledge for now), the cell into the bay.
4. Cut the 468MP sheet to the plate outline (print `back-plate.dxf` 1:1 as a template), apply it
   to the plate's inner face, clean the frame land with IPA, peel the liner and press the plate
   into the back recess: it seats on the frame land, the PCB and (partly) the cell. Press hard for
   30 s (200MP needs pressure; full strength after ~72 h).
5. Turn it face up. The panel drops 0.4 mm onto the taped plate: press it through the window
   opening with a flat foam pad over its whole surface (the steel behind takes the load). Press the
   tail between two fingers to seat the cell.
6. Put a 468MP ring (33 x 33 outside, 30.6 x 30.6 inside) on the window, peel and press it into the
   recess.

## Check on the first print

- **Flatness**: 150 mm thin SLA parts can warp and SLA keeps moving 0.15-0.2 mm in the first week
  (JLC); check on glass after a few days.
- **Button feel**: nub-to-stem gap is 0.15 mm against +-0.2 mm print tolerance. If a switch is
  pre-pressed, sand the nub; if travel is mushy or no click, add a 0.1 mm tape dot on the nub.
  Also judge the press force (~2.3 N) and whether the slot outline is easy to find by touch.
- **Flexure durability**: SLA resin is brittle; press each tab a few thousand times. If cracks
  appear at the fixed end, reprint in MJF PA12 (`PROCESS = "MJF"`, tab 1.0 mm).
- **Fits**: a 1.2 mm FR-4 blank cut from `pcb-outline.dxf` (or a print of it) in the cavity; the
  cell in its 45.0 mm bay; the window in its recess; a USB-C plug fully seated through the end
  wall (shell 0.3 mm behind the face).
- **Bezel gap**: with a dummy 1.0 mm glass (two microscope cover slips + a slide) in place of the
  panel, press the window and the face around it; nothing may touch the glass.
- **Plate**: flat (rolled shim can bow), deburred, edge hidden by the 1.2 mm lip; tape adhesion on
  the resin (peel a test strip after 72 h).
- **Bending**: flex the assembled dummy by hand and under a stack of books before fitting a panel.

## Decisions (2026-12-16)

| Topic | Decision |
|---|---|
| Mass | ~42 g accepted (0.3 mm steel plate kept for stiffness) |
| Buttons | Up / Down on the right edge, Sync on the left |
| Material | SLA resin (JLC Black) for the first prints; MJF PA12 only if the resin flexures crack |
| Lanyard hole | Kept |
| Plate source | OSH Cut, 0.012" (0.30 mm) 304 shim stock: the only source with that thickness confirmed. The JLCPCB stencil route is unverified and stencils are made for apertures, not cut-out parts |

## Open questions

1. **49 mm wide** (not 48) so the cell fits with 0.5 mm a side; and the 4.38 mm head reaches
   ~24 mm into the book (PCB and ZIF below the display).
2. **PCB 1.2 mm** instead of 0.6 (USB-C sink depth). ALPS's SKSL spec says the board "shall be
   0.6 mm"; on 1.2 mm the switch's lower body hangs free in the notch. Ask ALPS, or test on the
   first board.
3. **Cell termination**: PowerStream lists no leads/connector for PGEB016144. Ask them to fit
   leads with a Pico-EZmate Slim plug, or have the PCB assembler weld the tabs.
