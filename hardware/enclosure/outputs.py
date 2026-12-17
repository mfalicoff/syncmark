"""Exports: STEP/STL, DXF (plate, PCB), placement drawing + table, renders, check report."""

from __future__ import annotations

from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
from matplotlib.patches import Rectangle as MRect

from build123d import Compound, ExportDXF, Plane, Pos, Unit, export_step, export_stl

import checks
import model as M
import params as P
import render

HERE = Path(__file__).parent
OUT = HERE / "out"
REN = OUT / "renders"


# ------------------------------------------------------------------ 3D -------------------------
def write_3d(bodies):
    frame = checks.by_name(bodies, "frame").shape
    export_step(frame, OUT / "frame.step")
    export_stl(frame, OUT / "frame.stl", tolerance=0.01, angular_tolerance=0.15)
    parts = []
    for b in bodies:
        s = b.shape
        s.label = b.name
        parts.append(s)
    export_step(Compound(children=parts, label="syncmark-assembly"), OUT / "assembly.step")


# ------------------------------------------------------------------ 2D helpers -----------------
def edge_polylines(sk, n=40):
    lines = []
    for e in sk.edges():
        k = n if e.geom_type.name != "LINE" else 2
        pts = [e @ t for t in np.linspace(0, 1, k)]
        lines.append(np.array([[p.X, p.Y] for p in pts]))
    return lines


def dxf(path, layers):
    exp = ExportDXF(unit=Unit.MM)
    for name, (sketches, color) in layers.items():
        exp.add_layer(name, color=color)
        for sk in sketches:
            exp.add_shape(sk, layer=name)
    exp.write(path)


def rect2(x0, y0, x1, y1):
    return M.rect(x0, y0, x1, y1)


# ------------------------------------------------------------------ placement ------------------
def placement_items():
    """(ref, description, x0, y0, x1, y1, height above PCB top, note)."""
    zt = P.Z_PCB_TOP
    items = [
        ("U1", "ISP1807-LR module, antenna edge on the board edge (+Y)", P.MOD_X0, P.MOD_Y0,
         P.MOD_X0 + P.MOD, P.MOD_Y1, P.MOD_T, "pin-1 row toward -Y"),
        ("J1", "USB-C TYPEC-302-BRP16SC16 (shell)", P.USB_CX - P.USB_W / 2,
         P.USB_FRONT - P.USB_LEN, P.USB_CX + P.USB_W / 2, P.USB_FRONT, P.USB_TOP - zt,
         f"board cutout {P.USB_CUT_W} x {P.USB_CUT_D}, shell front on the tongue edge"),
        ("J2", "FPC ZIF FH19SC-24S-0.5SH, opening toward +Y", P.ZIF_CX - P.ZIF_W / 2,
         P.ZIF_FRONT - P.ZIF_D, P.ZIF_CX + P.ZIF_W / 2, P.ZIF_FRONT, P.ZIF_H, "0.3 mm FPC"),
        ("DISP", "GDEY0154D67 panel (board cutout, panel on the steel)", P.PANEL_X0, P.PANEL_Y0,
         P.PANEL_X0 + P.PANEL_W, P.PANEL_Y1, -0.2, "FPC edge toward -Y"),
    ]
    for name in P.SWITCHES:
        side, ys, edge = M.switch_geom(name)
        x0, x1 = edge, edge + P.SW_D
        if side == "R":
            x0, x1 = M.mirror_x(x0, x1)
        items.append((f"SW_{name}", f"SKSLLAE010 {name}, stem toward the {'left' if side == 'L' else 'right'} edge",
                      x0, ys - P.SW_W / 2, x1, ys + P.SW_W / 2, P.SW_ABOVE,
                      f"notch {P.SW_NOTCH_W} x {P.SW_NOTCH_D}, edge stepped in {P.SW_EDGE_INSET}"))
    refs = {"L1 47uH (boost)": "L1", "Q1/D1-D3/C (boost)": "Q1,D1-3", "BQ25101 charger": "U2",
            "S-82M1A + FETs": "U3,Q2", "Batt conn (Pico-EZmate Slim)": "J3",
            "ESD + CC resistors": "D4,R1,R2"}
    for name, (x0, y0, w, d, h) in P.PARTS.items():
        items.append((refs.get(name, name), name, x0, y0, x0 + w, y0 + d, h, "suggested area"))
    x0, y0, w, d = P.TAG_CONNECT
    items.append(("TP1", "TC2030-NL SWD pads", x0, y0, x0 + w, y0 + d, 0.0, "zero height"))
    return items


def keepouts():
    zt = P.Z_PCB_TOP
    bez_out = P.WIN_SIZE / 2 + P.WIN_RECESS_GAP + P.BEZEL_MARGIN
    fpc_x0 = P.FPC_X0 - (P.FPC_W_GLASS - P.FPC_W_END) / 2 - 0.5
    return [
        ("Antenna keep-out: no copper, any layer", P.PCB_X0, P.PCB_Y1 - P.KEEPOUT_D,
         P.PCB_X0 + P.KEEPOUT_W, P.PCB_Y1, "#d62728"),
        ("FPC path: no parts on top", fpc_x0, P.ZIF_FRONT, fpc_x0 + P.FPC_W_GLASS + 1.0,
         P.CUT_Y0, "#ff7f0e"),
        ("Bezel landing: no parts (frame rests here)", P.WIN_CX - bez_out, P.WIN_CY - bez_out,
         P.WIN_CX + bez_out, P.WIN_CY + bez_out, "#9467bd"),
    ]


def write_placement(bodies):
    items = placement_items()
    pcb = M.pcb_2d()
    fig, ax = plt.subplots(figsize=(9, 11))
    for poly in edge_polylines(M.plan_outline()):
        ax.plot(poly[:, 0], poly[:, 1], color="0.6", lw=0.6)
    for poly in edge_polylines(M.cavity_plan()):
        ax.plot(poly[:, 0], poly[:, 1], color="0.75", lw=0.5, ls=":")
    for poly in edge_polylines(pcb):
        ax.plot(poly[:, 0], poly[:, 1], color="k", lw=1.0)
    for name, x0, y0, x1, y1, c in keepouts():
        ax.add_patch(MRect((x0, y0), x1 - x0, y1 - y0, fc=c, alpha=0.12, ec=c, lw=0.8,
                           hatch="///", label=name))
    for ref, desc, x0, y0, x1, y1, h, note in items:
        fc = "#1f77b4" if ref != "DISP" else "#bbbbbb"
        ax.add_patch(MRect((x0, y0), x1 - x0, y1 - y0, fc=fc, alpha=0.25 if ref != "DISP" else 0.15,
                           ec=fc, lw=0.8))
        ax.annotate(ref, ((x0 + x1) / 2, (y0 + y1) / 2), ha="center", va="center", fontsize=6.5)
    for poly in edge_polylines(M.plate_2d()):
        ax.plot(poly[:, 0], poly[:, 1], color="#2ca02c", lw=0.5, ls="--")
    ax.plot([], [], color="#2ca02c", lw=0.5, ls="--", label="steel plate outline (notched)")
    ax.plot([], [], color="k", lw=1.0, label="PCB outline (Edge.Cuts)")
    ax.axhline(P.Y_BOOK, color="0.5", lw=0.5, ls="-.")
    ax.annotate("book edge (assumed)", (1, P.Y_BOOK + 0.5), fontsize=6, color="0.4")
    ax.set_xlim(-2, P.W + 2)
    ax.set_ylim(P.PCB_Y0 - 6, P.L + 2)
    ax.set_aspect("equal")
    ax.grid(True, lw=0.2)
    ax.set_xlabel("X (mm)")
    ax.set_ylabel("Y (mm), 0 = tail tip")
    ax.set_title("SyncMark PCB placement and keep-outs (front view, parts on top side)\n"
                 f"PCB {P.PCB_T} mm; max part height above PCB top under the face: "
                 f"{P.FACE_INNER_HEAD - P.CLEAR_TOP - P.Z_PCB_TOP:.2f} mm", fontsize=9)
    ax.legend(loc="lower center", bbox_to_anchor=(0.5, -0.17), fontsize=7, ncol=2, frameon=False)
    fig.tight_layout()
    fig.savefig(OUT / "placement.png", dpi=170, facecolor="white")
    fig.savefig(OUT / "placement.svg", facecolor="white")
    plt.close(fig)

    lines = ["# PCB placement (generated by `run.sh`, do not edit)", "",
             "Enclosure coordinates in mm: X from the left edge (front view), Y from the tail tip, "
             "same as `pcb-outline.dxf`. KiCad imports the DXF with the same X and flips Y; place "
             "the DXF origin on the KiCad page origin and parts land on these coordinates (with Y "
             "negated).", "",
             f"Board: {P.PCB_T} mm FR-4, outline X {P.PCB_X0:.2f}-{P.PCB_X1:.2f}, "
             f"Y {P.PCB_Y0:.2f}-{P.PCB_Y1:.2f} plus the USB tongue to Y {P.USB_FRONT:.2f}. "
             f"Max part height above the PCB top: {P.FACE_INNER_HEAD - P.CLEAR_TOP - P.Z_PCB_TOP:.2f} mm "
             "(USB-C and switches use all of it). Bottom side: no parts (it is taped to the steel).",
             "", "| Ref | Part | X0 | Y0 | X1 | Y1 | Centre X | Centre Y | Height | Note |",
             "|---|---|---|---|---|---|---|---|---|---|"]
    for ref, desc, x0, y0, x1, y1, h, note in items:
        lines.append(f"| {ref} | {desc} | {x0:.2f} | {y0:.2f} | {x1:.2f} | {y1:.2f} | "
                     f"{(x0 + x1) / 2:.2f} | {(y0 + y1) / 2:.2f} | {h:.2f} | {note} |")
    lines += ["", "| Keep-out | X0 | Y0 | X1 | Y1 |", "|---|---|---|---|---|"]
    for name, x0, y0, x1, y1, _ in keepouts():
        lines.append(f"| {name} | {x0:.2f} | {y0:.2f} | {x1:.2f} | {y1:.2f} |")
    lines += ["", "Fixed by the enclosure: U1 (antenna edge and keep-out), J1, J2, DISP cutout, the "
              "three switches and their notches, the board outline. The other rows are suggested "
              "areas for the layout."]
    (OUT / "placement.md").write_text("\n".join(lines) + "\n")
    return items


def write_dxf():
    dxf(OUT / "back-plate.dxf", {"CUT": ([M.plate_2d()], 7)})
    comps = [M.rect(x0, y0, x1, y1) for _, _, x0, y0, x1, y1, _, _ in placement_items()]
    dxf(OUT / "pcb-outline.dxf", {
        "Edge.Cuts": ([M.pcb_2d()], 7),
        "KEEPOUT": ([M.rect(x0, y0, x1, y1) for _, x0, y0, x1, y1, _ in keepouts()], 1),
        "COMPONENTS": (comps, 5),
        "FRAME_INNER": ([M.cavity_plan()], 8),
        "PLATE": ([M.plate_2d()], 3),
    })
    # read both back: catches an empty or unit-less file before it reaches a cutting service
    import ezdxf
    from collections import Counter
    from ezdxf import bbox

    for name in ("back-plate.dxf", "pcb-outline.dxf"):
        doc = ezdxf.readfile(OUT / name)
        msp = doc.modelspace()
        ext = bbox.extents(msp)
        layers = Counter(e.dxf.layer for e in msp)
        print(f"{name}: units={doc.header.get('$INSUNITS')} (4 = mm), {dict(layers)}, "
              f"extents {ext.extmin.x:.2f},{ext.extmin.y:.2f} .. {ext.extmax.x:.2f},"
              f"{ext.extmax.y:.2f}")


# ------------------------------------------------------------------ renders --------------------
def color_of(b):
    return b.color


def write_renders(bodies):
    REN.mkdir(parents=True, exist_ok=True)
    vis = [b for b in bodies if b.kind != "tape" or True]

    def items(alpha_window=0.35, skip=()):
        out = []
        for b in vis:
            if b.name.startswith(skip):
                continue
            a = alpha_window if b.name.startswith(("window", "tape window")) else 1.0
            out.append((b.shape, b.color, a))
        return out

    aa = M.panel_active()
    render.shaded(items() + [(aa, (0.15, 0.15, 0.15), 1.0)], REN / "top.png", elev=89.9, azim=-90,
                  title="Front (display side)", size=(5, 12), tol=0.03)
    render.shaded(items(), REN / "bottom.png", elev=-89.9, azim=-90,
                  title="Back (steel plate; notches under the antenna and USB-C)",
                  size=(5, 12), tol=0.03)
    render.shaded(items() + [(aa, (0.15, 0.15, 0.15), 1.0)], REN / "iso.png", elev=28, azim=-55,
                  title="Assembled", size=(10, 8), tol=0.03)
    # head close-up without the frame
    render.shaded(items(skip=("frame", "window", "tape window")), REN / "inside-head.png",
                  elev=55, azim=-70, title="Inside the head (frame and window hidden)",
                  size=(10, 8), tol=0.02)
    # exploded: layers spread along Z, seen from the side so they do not hide each other
    ex = []
    for b in vis:
        s = Pos(0, 0, b.explode) * b.shape
        a = 0.6 if b.name.startswith("window") else 1.0
        ex.append((s, b.color, a))
    render.shaded(ex, REN / "exploded.png", elev=24, azim=-12,
                  title="Exploded (Z offsets only): window, frame, parts on the PCB, tape, plate",
                  size=(12, 10), tol=0.03)
    # inside of the frame (what the print looks like from the back)
    fr = checks.by_name(bodies, "frame").shape & M.box(-1, P.PCB_Y0 - 2, -1, P.W + 1, P.L + 1,
                                                        10)
    render.shaded([(fr, (0.62, 0.64, 0.70), 1.0)], REN / "frame-inside.png", elev=-58,
                  azim=-60, title="Head of the frame from the back: bezel, button flexures and "
                  "nubs, USB-C opening, plate recess, lanyard boss", size=(10, 8), tol=0.01)

    sec = [(b.name, b.shape, b.color) for b in bodies]
    yz = Plane(origin=(P.AA_CX, 0, 0), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
    render.section(sec, yz, REN / "section-display-long.png",
                   f"Section X = {P.AA_CX:.1f} through display, FPC, ZIF and battery (Y {P.CELL_Y1 - 10:.0f}-{P.L:.0f})",
                   xlim=(P.CELL_Y1 - 10, P.L + 1), ylim=(-0.5, 5.2), size=(16, 3.6))
    xz = Plane(origin=(0, P.SWITCHES["Sync"][1], 0), x_dir=(1, 0, 0), z_dir=(0, -1, 0))
    render.section(sec, xz, REN / "section-display-across.png",
                   f"Section Y = {P.SWITCHES['Sync'][1]:.0f} across the display and the Sync button",
                   xlim=(-0.5, P.W + 0.5), ylim=(-0.5, 5.2), size=(14, 3.4))
    up = P.SWITCHES["Up"][1]
    xz2 = Plane(origin=(0, up, 0), x_dir=(1, 0, 0), z_dir=(0, -1, 0))
    render.section(sec, xz2, REN / "section-button.png",
                   f"Section Y = {up:.0f} through the Up button flexure (right edge)",
                   xlim=(P.W - 7, P.W + 0.3), ylim=(-0.3, 4.8), size=(9, 5.5))
    yz2 = Plane(origin=(P.USB_CX, 0, 0), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
    render.section(sec, yz2, REN / "section-usb.png",
                   f"Section X = {P.USB_CX:.0f} through the USB-C receptacle",
                   xlim=(P.L - 12, P.L + 0.5), ylim=(-0.3, 4.8), size=(10, 4.5))


def write_all(bodies, write_report=True):
    OUT.mkdir(exist_ok=True)
    write_3d(bodies)
    write_dxf()
    write_placement(bodies)
    write_renders(bodies)
    if write_report:
        (OUT / "checks.md").write_text("\n".join(checks.REPORT) + "\n")
    for f in sorted(OUT.rglob("*")):
        if f.is_file():
            print(f"{f.relative_to(HERE)}  {f.stat().st_size / 1024:.0f} KiB")
