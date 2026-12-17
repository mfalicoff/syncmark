"""SyncMark enclosure geometry (build123d). All numbers come from params.py."""

from __future__ import annotations

import math
from dataclasses import dataclass, field

from build123d import (
    Align, Axis, Box, Circle, Cylinder, GeomType, Kind, Plane, Polygon, Pos, Rectangle,
    RectangleRounded, Sketch, extrude, fillet, loft, offset,
)

import params as P

MIN = (Align.MIN, Align.MIN, Align.MIN)


# ------------------------------------------------------------------ helpers --------------------
def box(x0, y0, z0, x1, y1, z1):
    return Pos(x0, y0, z0) * Box(x1 - x0, y1 - y0, z1 - z0, align=MIN)


def rect(x0, y0, x1, y1) -> Sketch:
    return Pos(x0, y0) * Rectangle(x1 - x0, y1 - y0, align=(Align.MIN, Align.MIN))


def rrect(cx, cy, w, h, r) -> Sketch:
    return Pos(cx, cy) * RectangleRounded(w, h, r)


def circle(cx, cy, r) -> Sketch:
    return Pos(cx, cy) * Circle(r)


def prism(sk: Sketch, z0, z1):
    return Pos(0, 0, z0) * extrude(sk, z1 - z0)


def yz_prism(pts, x0, x1):
    """Polygon given as (y, z) points, extruded along X from x0 to x1."""
    poly = Plane.YZ.offset(x0) * Polygon(*pts, align=None)
    return extrude(poly, x1 - x0, dir=(1, 0, 0))


def mirror_x(x0, x1):
    return P.W - x1, P.W - x0


# ------------------------------------------------------------------ 2D outlines ----------------
def plan_outline() -> Sketch:
    f = rect(0, 0, P.W, P.L)
    f = fillet([v for v in f.vertices() if v.Y < 1], P.R_TAIL)
    f = fillet([v for v in f.vertices() if v.Y > P.L - 1], P.R_HEAD)
    return f


def cavity_plan() -> Sketch:
    inner = offset(plan_outline(), -P.WALL, kind=Kind.ARC)
    return inner & rect(-1, P.TAIL_BLOCK, P.W + 1, P.L + 1)


def plate_2d() -> Sketch:
    """Steel back plate: outline inset by the lip, notches for antenna, USB shell, lanyard."""
    p = offset(plan_outline(), -P.LIP, kind=Kind.ARC)
    ant = rect(-1, P.PCB_Y1 - P.KEEPOUT_D - P.PLATE_ANT_MARGIN,
               P.PCB_X0 + P.KEEPOUT_W + P.PLATE_ANT_MARGIN, P.L + 1)
    g = P.USB_PLATE_GAP
    usb = rect(P.USB_CX - P.USB_W / 2 - g, P.USB_FRONT - P.USB_LEN - P.USB_TAIL - g,
               P.USB_CX + P.USB_W / 2 + g, P.L + 1)
    p = p - ant - usb
    if P.LANYARD:
        p = p - circle(*P.LANYARD_C, P.LANYARD_D / 2 + P.LANYARD_RING + 0.1)
    # round the notch corners (closing = grow then shrink), laser-friendly, no stress risers
    p = offset(offset(p, 0.8, kind=Kind.ARC), -0.8, kind=Kind.ARC)
    return p


def switch_geom(name):
    side, ys = P.SWITCHES[name]
    edge = P.PCB_X0 + P.SW_EDGE_INSET  # board edge at the switch (left side coordinates)
    return side, ys, edge


def pcb_2d() -> Sketch:
    b = rect(P.PCB_X0, P.PCB_Y0, P.PCB_X1, P.PCB_Y1)
    # head corners follow the cavity corner (concentric, PCB_GAP inside it)
    b = fillet([v for v in b.vertices() if v.Y > P.PCB_Y1 - 0.01],
               P.R_HEAD - P.WALL - P.PCB_GAP)
    b = b + rect(P.USB_CX - P.USB_TONGUE_W / 2, P.PCB_Y1 - 0.5, P.USB_CX + P.USB_TONGUE_W / 2,
                 P.USB_FRONT)
    # panel cutout with dog-bone reliefs for the glass corners (router bit >= 1.0 mm)
    cut = rect(P.CUT_X0, P.CUT_Y0, P.CUT_X1, P.CUT_Y1)
    for x in (P.PANEL_X0, P.PANEL_X0 + P.PANEL_W):
        for y in (P.PANEL_Y0, P.PANEL_Y1):
            cut = cut + circle(x, y, 0.6)
    b = b - cut
    b = b - rect(P.USB_CX - P.USB_CUT_W / 2, P.USB_FRONT - P.USB_CUT_D,
                 P.USB_CX + P.USB_CUT_W / 2, P.USB_FRONT + 1)
    for name in P.SWITCHES:
        side, ys, edge = switch_geom(name)
        step = (P.PCB_X0 - 1, ys - P.SW_W / 2 - 1.0, edge, ys + P.SW_W / 2 + 1.0)
        notch = (P.PCB_X0 - 1, ys - P.SW_NOTCH_W / 2, edge + P.SW_NOTCH_D, ys + P.SW_NOTCH_W / 2)
        for x0, y0, x1, y1 in (step, notch):
            if side == "R":
                x0, x1 = mirror_x(x0, x1)
            b = b - rect(x0, y0, x1, y1)
    if P.LANYARD:
        b = b - circle(*P.LANYARD_C, P.LANYARD_D / 2 + P.LANYARD_RING + 0.2)
    return b


def antenna_keepout_2d() -> Sketch:
    return rect(P.PCB_X0, P.PCB_Y1 - P.KEEPOUT_D, P.PCB_X0 + P.KEEPOUT_W, P.PCB_Y1)


def window_2d(grow=0.0) -> Sketch:
    s = P.WIN_SIZE + 2 * grow
    return rrect(P.WIN_CX, P.WIN_CY, s, s, P.WIN_R + grow)


def bezel_2d() -> Sketch:
    s = P.WIN_SIZE + 2 * (P.WIN_RECESS_GAP + P.BEZEL_MARGIN)
    return rrect(P.WIN_CX, P.WIN_CY, s, s, 2.0)


# ------------------------------------------------------------------ frame ----------------------
def tab_geom(name):
    """Flexure tab box in left-side coordinates: (y_fixed, y_free, z0, z1)."""
    side, ys, edge = switch_geom(name)
    y_free = ys + P.NUB_FROM_FREE
    y_fixed = y_free - P.TAB_L
    return side, ys, edge, y_fixed, y_free


def frame_outer():
    plan = plan_outline()
    prof = yz_prism([(0, 0), (P.L, 0), (P.L, P.H_HEAD), (P.RAMP_Y1, P.H_HEAD),
                     (P.RAMP_Y0, P.H_TAIL), (0, P.H_TAIL)], -1, P.W + 1)
    outer = prism(plan, 0, P.H_HEAD) & prof

    def not_vertical(e):
        return not (e.geom_type == GeomType.LINE
                    and abs((e @ 1 - e @ 0).normalized().Z) > 0.99)

    back = [e for e in outer.edges() if not_vertical(e) and e.bounding_box().max.Z < 0.01]
    outer = fillet(back, P.EDGE_R_BACK)
    front = [e for e in outer.edges()
             if not_vertical(e) and e.bounding_box().min.Z > P.EDGE_R_BACK + 0.01]
    return fillet(front, P.EDGE_R)


def frame():
    fi_h, fi_t = P.H_HEAD - P.FACE, P.H_TAIL - P.FACE
    f = frame_outer()

    # back: recess for plate + tape, then the open-backed cavity under the face
    f = f - prism(plate_2d(), -1, P.Z_BASE)
    inner_prof = yz_prism([(-1, -1), (P.L + 1, -1), (P.L + 1, fi_h), (P.RAMP_Y1, fi_h),
                           (P.RAMP_Y0, fi_t), (-1, fi_t)], -2, P.W + 2)
    f = f - (prism(cavity_plan(), -1, P.H_HEAD) & inner_prof)

    # USB-C: opening through the end wall + slot for the PCB tongue
    g = P.USB_OPEN_GAP
    f = f - box(P.USB_CX - P.USB_W / 2 - g, P.L - P.WALL - 1, -1,
                P.USB_CX + P.USB_W / 2 + g, P.L + 1, P.USB_TOP + g)
    f = f - box(P.USB_CX - P.USB_TONGUE_W / 2 - P.PCB_GAP, P.L - P.WALL - 1, -1,
                P.USB_CX + P.USB_TONGUE_W / 2 + P.PCB_GAP, P.USB_FRONT + 0.1,
                P.Z_PCB_TOP + 0.4)  # tongue + receptacle tabs

    # bezel: thick ring under the face around the window; lands on the PCB, never on the glass
    bez = prism(bezel_2d(), P.Z_PCB_TOP + P.BEZEL_LAND_GAP, fi_h + 0.01)
    bez = bez - box(P.CUT_X0, P.CUT_Y0, -1, P.CUT_X1, P.CUT_Y1, P.Z_BEZEL_PANEL)
    f = f + bez

    # lanyard boss (solid to the back face, through the plate hole)
    if P.LANYARD:
        f = f + prism(circle(*P.LANYARD_C, P.LANYARD_D / 2 + P.LANYARD_RING), 0, P.H_HEAD - 0.01)

    # window recess (from the front) and the chamfered aperture down to the panel
    f = f - prism(window_2d(P.WIN_RECESS_GAP), P.Z_RECESS, P.H_HEAD + 1)
    bot = Plane.XY.offset(P.Z_BEZEL_PANEL - 0.2) * rrect(P.WIN_CX, P.WIN_CY, P.APERTURE_BOT,
                                                       P.APERTURE_BOT, 0.8)
    top = Plane.XY.offset(P.Z_RECESS + 0.01) * rrect(P.WIN_CX, P.WIN_CY, P.APERTURE_TOP,
                                                    P.APERTURE_TOP, 1.0)
    f = f - loft([bot, top])

    # button flexures: tab = outer skin of the side wall, freed by a U-slot, nub on the inside
    nubs = []
    for name in P.SWITCHES:
        side, ys, edge, y0, y1 = tab_geom(name)
        z0, z1, s = P.POCKET_Z0, P.POCKET_Z1, P.TAB_SLOT
        stem_tip = edge - P.SW_STEM
        cuts = [
            (P.TAB_T, y0, z0, P.WALL + 0.01, y1 + s, z1),          # pocket behind the tab
            (-1, y0, z0, P.TAB_T + 0.01, y1 + s, z0 + s),          # lower slot
            (-1, y0, z1 - s, P.TAB_T + 0.01, y1 + s, z1),          # upper slot
            (-1, y1, z0, P.TAB_T + 0.01, y1 + s, z1),              # free-end slot
        ]
        nub = (P.TAB_T - 0.01, ys - P.NUB_W / 2, z0 + s + 0.05,
               stem_tip - P.NUB_GAP, ys + P.NUB_W / 2, z1 - s - 0.05)
        for c in cuts:
            x0, yy0, zz0, x1, yy1, zz1 = c
            if side == "R":
                x0, x1 = mirror_x(x0, x1)
            f = f - box(x0, yy0, zz0, x1, yy1, zz1)
        x0, yy0, zz0, x1, yy1, zz1 = nub
        if side == "R":
            x0, x1 = mirror_x(x0, x1)
        nubs.append(box(x0, yy0, zz0, x1, yy1, zz1))
    for n in nubs:
        f = f + n

    if P.LANYARD:
        f = f - prism(circle(*P.LANYARD_C, P.LANYARD_D / 2), -1, P.H_HEAD + 1)
    return f


# ------------------------------------------------------------------ parts ----------------------
@dataclass
class Body:
    name: str
    shape: object
    color: tuple
    metal: bool = False
    kind: str = "part"        # frame | plate | tape | part | pcb
    explode: float = 0.0      # z offset in the exploded view
    meta: dict = field(default_factory=dict)


def panel():
    tft = box(P.PANEL_X0, P.PANEL_Y0, P.Z_BASE, P.PANEL_X0 + P.PANEL_W, P.PANEL_Y1,
              P.Z_BASE + P.PANEL_TFT_T)
    # front laminate: 34.30 x 30.80, 0.50 in from the far edge and the sides [V]; glass step with
    # the driver IC on the FPC edge [I]
    fl = box(P.PANEL_X0 + 0.5, P.PANEL_Y1 - 0.5 - 34.30, P.Z_BASE + P.PANEL_TFT_T - 0.001,
             P.PANEL_X0 + 0.5 + 30.80, P.PANEL_Y1 - 0.5, P.Z_BASE + P.PANEL_T)
    ic = box(P.AA_CX - 6, P.PANEL_Y0 + 0.6, P.Z_BASE + P.PANEL_TFT_T - 0.001,
             P.AA_CX + 6, P.PANEL_Y0 + 1.6, P.Z_BASE + P.PANEL_TFT_T + 0.3)
    return tft + fl + ic


def panel_active():
    h = P.PANEL_AA / 2
    return box(P.AA_CX - h, P.AA_CY - h, P.Z_PANEL_TOP, P.AA_CX + h, P.AA_CY + h,
               P.Z_PANEL_TOP + 0.01)


def fpc():
    z_glass = P.Z_BASE + P.PANEL_TFT_T + 0.002
    z_flat = P.Z_PCB_TOP + 0.02
    y_glass_in = P.PANEL_Y0 + 0.5          # bonded on the glass step
    y_edge = P.CUT_Y0 - 0.05
    y_end = P.ZIF_FRONT + 0.05              # modelled up to the connector mouth
    y_stiff = P.PANEL_Y0 - P.FPC_LEN + P.FPC_STIFF_L
    t, ts = P.FPC_T, P.FPC_STIFF_T
    flex = yz_prism([(y_glass_in, z_glass), (P.PANEL_Y0, z_glass), (y_edge, z_flat),
                     (y_stiff, z_flat), (y_stiff, z_flat + t), (y_edge - 0.1, z_flat + t),
                     (P.PANEL_Y0 - 0.1, z_glass + t), (y_glass_in, z_glass + t)],
                    P.FPC_X0 - (P.FPC_W_GLASS - P.FPC_W_END) / 2,
                    P.FPC_X0 + P.FPC_W_END + (P.FPC_W_GLASS - P.FPC_W_END) / 2)
    stiff = box(P.FPC_X0, y_end, z_flat, P.FPC_X0 + P.FPC_W_END, y_stiff + 0.01, z_flat + ts)
    return flex + stiff


def switch(name):
    side, ys, edge = switch_geom(name)
    zt = P.Z_PCB_TOP
    upper = (edge, ys - P.SW_W / 2, zt, edge + P.SW_D, ys + P.SW_W / 2, zt + P.SW_ABOVE)
    lower = (edge, ys - P.SW_LOWER_W / 2, zt - P.SW_BELOW, edge + P.SW_D, ys + P.SW_LOWER_W / 2,
             zt + 0.001)
    parts = []
    for x0, y0, z0, x1, y1, z1 in (upper, lower):
        if side == "R":
            x0, x1 = mirror_x(x0, x1)
        parts.append(box(x0, y0, z0, x1, y1, z1))
    stem_x0 = edge - P.SW_STEM
    sx0, sx1 = (stem_x0, edge + 0.01) if side == "L" else mirror_x(stem_x0, edge + 0.01)
    stem = Pos(sx0, ys, zt + P.SW_STEM_Z) * (Plane.YZ * Cylinder(
        P.SW_STEM_D / 2, sx1 - sx0, align=(Align.CENTER, Align.CENTER, Align.MIN)))
    return parts[0] + parts[1] + stem


def usb():
    x0 = P.USB_CX - P.USB_W / 2
    shell = box(x0, P.USB_FRONT - P.USB_LEN, P.USB_Z0, x0 + P.USB_W, P.USB_FRONT, P.USB_TOP)
    tabs = box(P.USB_CX - P.USB_TABS / 2, P.USB_FRONT - 5.0, P.Z_PCB_TOP,
               P.USB_CX + P.USB_TABS / 2, P.USB_FRONT - 1.0, P.Z_PCB_TOP + 0.3)
    tails = box(P.USB_CX - 3.2, P.USB_FRONT - P.USB_LEN - P.USB_TAIL, P.Z_PCB_TOP,
                P.USB_CX + 3.2, P.USB_FRONT - P.USB_LEN + 0.01, P.Z_PCB_TOP + 0.2)
    return shell + tabs + tails


def cell():
    body = box(P.CELL_X0, P.CELL_Y0, P.Z_BASE, P.CELL_X0 + P.CELL_W, P.CELL_Y1,
               P.Z_BASE + P.CELL_T)
    zt = P.Z_BASE + P.CELL_T / 2
    for xc in P.CELL_TAB_X:
        x = P.CELL_X0 + xc
        body = body + box(x - P.CELL_TAB_W / 2, P.CELL_Y1 - 0.01, zt - 0.06,
                          x + P.CELL_TAB_W / 2, P.CELL_Y1 + P.CELL_TAB_L, zt + 0.06)
    return body


def assembly():
    zt = P.Z_PCB_TOP
    cav = cavity_plan()
    plate = plate_2d()
    pcb = pcb_2d()
    g = P.USB_OPEN_GAP
    frame_tape_2d = (plate - cav
                     - rect(P.USB_CX - P.USB_TONGUE_W / 2 - P.PCB_GAP, P.L - P.WALL - 1,
                            P.USB_CX + P.USB_TONGUE_W / 2 + P.PCB_GAP, P.L + 1))
    bodies = [
        Body("frame", frame(), (0.18, 0.19, 0.22), kind="frame", explode=18.0),
        Body("back plate (304, 0.3)", prism(plate, 0, P.PLATE_T), (0.72, 0.74, 0.78), metal=True,
             kind="plate", explode=-34.0),
        Body("tape frame-plate (468MP)", prism(frame_tape_2d, P.PLATE_T, P.Z_BASE),
             (0.95, 0.85, 0.35), kind="tape", explode=-17.0),
        Body("tape PCB-plate", prism(pcb & plate, P.PLATE_T, P.Z_BASE), (0.95, 0.85, 0.35),
             kind="tape", explode=-17.0),
        Body("tape panel-plate", prism(rect(P.PANEL_X0, P.PANEL_Y0, P.PANEL_X0 + P.PANEL_W,
                                            P.PANEL_Y1), P.PLATE_T, P.Z_BASE),
             (0.95, 0.85, 0.35), kind="tape", explode=-17.0),
        Body("tape cell-plate", prism(rect(P.CELL_X0, P.CELL_Y0, P.CELL_X0 + P.CELL_W,
                                           P.CELL_Y1), P.PLATE_T, P.Z_BASE),
             (0.95, 0.85, 0.35), kind="tape", explode=-17.0),
        Body("PCB 1.2", prism(pcb, P.Z_BASE, zt), (0.10, 0.45, 0.22), kind="pcb", explode=0.0),
        Body("e-paper GDEY0154D67", panel(), (0.86, 0.87, 0.84), explode=0.0),
        Body("panel FPC", fpc(), (0.85, 0.55, 0.15), explode=0.0),
        Body("window PC 0.5", prism(window_2d(), P.Z_WIN0, P.H_HEAD - 0.001),
             (0.65, 0.80, 0.95), explode=40.0),
        Body("tape window (468MP)", prism(window_2d() - rrect(P.WIN_CX, P.WIN_CY,
                                                              P.APERTURE_TOP + 0.6,
                                                              P.APERTURE_TOP + 0.6, 1.2),
                                          P.Z_RECESS, P.Z_WIN0),
             (0.30, 0.30, 0.30), kind="tape", explode=33.0),
        Body("ISP1807 module", box(P.MOD_X0, P.MOD_Y0, zt, P.MOD_X0 + P.MOD, P.MOD_Y1,
                                   zt + P.MOD_T), (0.55, 0.55, 0.60), explode=0.0),
        Body("USB-C receptacle", usb(), (0.80, 0.80, 0.82), metal=True, explode=0.0),
        Body("FH19SC ZIF", box(P.ZIF_CX - P.ZIF_W / 2, P.ZIF_FRONT - P.ZIF_D, zt,
                               P.ZIF_CX + P.ZIF_W / 2, P.ZIF_FRONT, zt + P.ZIF_H),
             (0.25, 0.25, 0.25), explode=0.0),
        Body("LiPo PGEB016144", cell(), (0.75, 0.70, 0.55), metal=True, explode=0.0),
    ]
    for name in P.SWITCHES:
        bodies.append(Body(f"switch {name}", switch(name), (0.85, 0.85, 0.88), metal=True))
    for name, (x0, y0, w, d, h) in P.PARTS.items():
        bodies.append(Body(name, box(x0, y0, zt, x0 + w, y0 + d, zt + h), (0.35, 0.30, 0.25)))
    return bodies
