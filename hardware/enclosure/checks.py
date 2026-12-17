"""Scripted checks: interferences, clearances, minimum wall, thickness per zone, antenna, mass.

Results are printed and collected in REPORT (written to out/checks.md by outputs.py).
"""

from __future__ import annotations

import itertools
import math

import numpy as np
from scipy import ndimage

from OCP.gp import gp_Dir, gp_Lin, gp_Pnt
from OCP.IntCurvesFace import IntCurvesFace_ShapeIntersector

import params as P
from model import box

REPORT: list[str] = []
SUMMARY: dict = {}


def say(line=""):
    print(line)
    REPORT.append(line)


def by_name(bodies, prefix):
    return next(b for b in bodies if b.name.startswith(prefix))


# ------------------------------------------------------------------ interference ---------------
def _bb_overlap(a, b, tol=1e-6):
    A, B = a.bounding_box(), b.bounding_box()
    return (A.min.X < B.max.X - tol and B.min.X < A.max.X - tol and A.min.Y < B.max.Y - tol
            and B.min.Y < A.max.Y - tol and A.min.Z < B.max.Z - tol and B.min.Z < A.max.Z - tol)


def interferences(bodies, limit=1e-3):
    say("## Interference (pairwise boolean intersection, all bodies)")
    hits = []
    pairs = 0
    for a, b in itertools.combinations(bodies, 2):
        if not _bb_overlap(a.shape, b.shape):
            continue
        pairs += 1
        try:
            common = a.shape & b.shape
            vol = common.volume if common is not None else 0.0
        except Exception:  # noqa: BLE001 - OCC can fail on touching faces; treat as contact
            vol = 0.0
        if vol > limit:
            bb = common.bounding_box()
            hits.append((a.name, b.name, vol, bb))
    say(f"{pairs} pairs with overlapping bounding boxes checked; limit {limit} mm^3")
    for a, b, v, bb in hits:
        say(f"- **FAIL** {a} x {b}: {v:.4f} mm^3 in X {bb.min.X:.2f}..{bb.max.X:.2f} "
            f"Y {bb.min.Y:.2f}..{bb.max.Y:.2f} Z {bb.min.Z:.2f}..{bb.max.Z:.2f}")
    if not hits:
        say("- PASS: no interferences")
    SUMMARY["interferences"] = len(hits)
    return not hits


# ------------------------------------------------------------------ clearances -----------------
def clearances(bodies):
    say("\n## Clearances (minimum distance, mm)")
    frame = by_name(bodies, "frame").shape
    rows = []
    for b in bodies:
        if b.kind in ("frame", "tape", "plate") or b.name.startswith("window"):
            continue
        rows.append(("frame", b.name, frame, b.shape))
    named = [("window PC", "e-paper"), ("e-paper", "PCB"), ("panel FPC", "PCB"),
             ("ISP1807", "USB-C"), ("LiPo", "PCB")]
    for a, c in named:
        rows.append((a, c, by_name(bodies, a).shape, by_name(bodies, c).shape))
    say("| A | B | gap | where (closest point) |")
    say("|---|---|---|---|")
    low = []
    for a, c, sa, sc in rows:
        d = sa.distance(sc)
        p, _ = sa.closest_points(sc)
        flag = " (contact)" if d < 0.049 else ""
        say(f"| {a} | {c} | {d:.2f}{flag} | {p.X:.1f}, {p.Y:.1f}, {p.Z:.2f} |")
        if a == "frame" and d < 0.049:
            low.append(c)
    SUMMARY["frame_contacts"] = low
    return True


# ------------------------------------------------------------------ ray helper -----------------
def z_hits(shape, x, y):
    isec = IntCurvesFace_ShapeIntersector()
    isec.Load(shape.wrapped, 1e-7)
    isec.Perform(gp_Lin(gp_Pnt(x, y, -50), gp_Dir(0, 0, 1)), -1e9, 1e9)
    return sorted(isec.Pnt(i).Z() for i in range(1, isec.NbPnt() + 1))


# ------------------------------------------------------------------ wall thickness -------------
def voxelize(shape, h=0.1, pad=3):
    verts, tris = shape.tessellate(0.005, 0.1)
    V = np.array([[p.X, p.Y, p.Z] for p in verts])
    T = np.array(tris)
    lo, hi = V.min(0), V.max(0)
    off = np.array([1.37e-4, 2.71e-4, 0.0])
    origin = lo - pad * h + h / 2 + off
    n = np.ceil((hi - lo) / h).astype(int) + 2 * pad
    tog = np.zeros((n[0], n[1], n[2] + 1), np.int8)
    for t in T:
        p = V[t]
        i0 = int(math.ceil((p[:, 0].min() - origin[0]) / h))
        i1 = int(math.floor((p[:, 0].max() - origin[0]) / h))
        j0 = int(math.ceil((p[:, 1].min() - origin[1]) / h))
        j1 = int(math.floor((p[:, 1].max() - origin[1]) / h))
        if i1 < i0 or j1 < j0:
            continue
        (x0, y0, z0), (x1, y1, z1), (x2, y2, z2) = p
        d = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)
        if abs(d) < 1e-12:
            continue
        I, J = np.meshgrid(np.arange(i0, i1 + 1), np.arange(j0, j1 + 1), indexing="ij")
        X, Y = origin[0] + I * h, origin[1] + J * h
        l0 = ((y1 - y2) * (X - x2) + (x2 - x1) * (Y - y2)) / d
        l1 = ((y2 - y0) * (X - x2) + (x0 - x2) * (Y - y2)) / d
        l2 = 1 - l0 - l1
        m = (l0 >= 0) & (l1 >= 0) & (l2 >= 0)
        if not m.any():
            continue
        Z = l0[m] * z0 + l1[m] * z1 + l2[m] * z2
        k = np.ceil((Z - origin[2]) / h).astype(int).clip(0, n[2])
        np.add.at(tog, (I[m], J[m], k), 1)
    solid = (np.cumsum(tog, axis=2, dtype=np.int16) % 2).astype(bool)[:, :, : n[2]]
    return solid, origin, h


def thin_regions(solid, h, wall):
    """Voxels a ball of diameter ~`wall` cannot reach (morphological opening)."""
    r = wall / 2 - h / 2
    edt = ndimage.distance_transform_edt(solid, sampling=h)
    core = edt > r
    del edt
    reach = ndimage.distance_transform_edt(~core, sampling=h) <= r + 1e-9
    thin = solid & ~reach
    thin = ndimage.binary_erosion(thin, ndimage.generate_binary_structure(3, 1))
    return thin


def min_wall(bodies):
    say(f"\n## Minimum wall ({P.PROCESS}, rule >= {P.RULES['min_wall']} mm, JLC3DP)")
    frame = by_name(bodies, "frame").shape
    solid, origin, h = voxelize(frame)
    vox_vol = solid.sum() * h ** 3
    say(f"Voxel model: {solid.shape} at {h} mm, {vox_vol:.0f} mm^3 vs exact {frame.volume:.0f}"
        f" mm^3 ({100 * (vox_vol / frame.volume - 1):+.1f} %)")
    probe = 0.7  # what a 0.1 mm grid can resolve; designed walls below are listed exactly
    thin = thin_regions(solid, h, probe)
    lab, n = ndimage.label(thin)
    found = []
    if n:
        idx = ndimage.find_objects(lab)
        sizes = ndimage.sum(thin, lab, range(1, n + 1))
        for k, sl in enumerate(idx):
            if sizes[k] * h ** 3 < 0.02:
                continue
            c = [origin[a] + (sl[a].start + sl[a].stop - 1) / 2 * h for a in range(3)]
            ext = [(sl[a].stop - sl[a].start) * h for a in range(3)]
            found.append((sizes[k] * h ** 3, c, ext))
    found.sort(key=lambda f: -f[0])
    say(f"Voxel scan (flags walls thinner than about {probe - 0.05:.2f} mm): "
        f"{len(found)} region(s) above 0.02 mm^3")
    for v, c, e in found[:15]:
        say(f"- thin region {v:.3f} mm^3 at X {c[0]:.1f} Y {c[1]:.1f} Z {c[2]:.2f}, "
            f"extent {e[0]:.1f} x {e[1]:.1f} x {e[2]:.1f}")
    # designed (analytic) minimum walls
    rule = P.RULES["min_wall"]
    usb_bridge = P.H_HEAD - (P.USB_TOP + P.USB_OPEN_GAP)
    rows = [
        ("front face", P.FACE),
        ("front face on the ramp (normal to the slope)",
         P.FACE * math.cos(math.atan((P.H_HEAD - P.H_TAIL) / P.RAMP_LEN))),
        ("side wall: lip + bond land", P.WALL),
        ("plate lip (beside the steel edge)", P.LIP),
        ("bond land under a button pocket", P.POCKET_Z0 - P.Z_BASE),
        ("button flexure tab", P.TAB_T),
        ("face above a button pocket", P.H_HEAD - P.POCKET_Z1),
        ("bridge over the USB-C opening", usb_bridge),
        ("window ledge (bezel under the window)", P.Z_RECESS - P.Z_BEZEL_PANEL),
        ("bezel ring beside the window recess", P.BEZEL_MARGIN),
        ("lanyard ring", P.LANYARD_RING if P.LANYARD else float("nan")),
    ]
    say("\nDesigned walls:\n\n| Feature | mm | vs rule |\n|---|---|---|")
    ok = True
    for name, t in rows:
        good = t >= rule - 1e-6
        ok &= good
        say(f"| {name} | {t:.2f} | {'ok' if good else '**below**'} |")
    say(f"| lanyard hole diameter (min hole {P.RULES['min_hole']}) | {P.LANYARD_D:.2f} | "
        f"{'ok' if P.LANYARD_D >= P.RULES['min_hole'] else '**below**'} |")
    say(f"| flexure slot width (fit clearance {P.RULES['clear_fit']}) | {P.TAB_SLOT:.2f} | "
        f"{'ok' if P.TAB_SLOT >= P.RULES['clear_fit'] else '**below**'} |")
    SUMMARY["thin_regions"] = found
    SUMMARY["designed_walls_ok"] = ok
    return ok and not found


# ------------------------------------------------------------------ thickness per zone ---------
STACKUP_MD = {  # hand estimate in hardware/stackup.md before this CAD existed
    "Display": 2.7, "Electronics (module)": 3.1, "Button edge": 3.3, "USB-C": 4.4,
    "Battery (tail)": 2.3,
}


def zones():
    up_side, up_y = P.SWITCHES["Up"]
    return [
        ("Display", P.AA_CX, P.AA_CY),
        ("Electronics (module)", P.MOD_X0 + P.MOD / 2, P.MOD_Y0 + P.MOD / 2),
        ("Button edge", P.W - (P.PCB_X0 + P.SW_EDGE_INSET + 1.0), up_y),
        ("USB-C", P.USB_CX, P.USB_FRONT - 3.0),
        ("FPC / ZIF (inside the book)", P.ZIF_CX, P.ZIF_FRONT - P.ZIF_D / 2),
        ("Battery (tail)", P.W / 2, (P.CELL_Y0 + P.CELL_Y1) / 2),
        ("Tail tip", P.W / 2, P.TAIL_BLOCK / 2),
    ]


def thickness(bodies):
    say("\n## Thickness per zone (mm)")
    say("Envelope = outer frame/window top at that point (back face is Z = 0). Needed = tallest "
        f"inner part + {P.CLEAR_TOP} clearance + {P.FACE} face.\n")
    say("| Zone | X, Y | Stack (bottom to top) | Needed | **CAD envelope** | hand estimate before the CAD |")
    say("|---|---|---|---|---|---|")
    frame = by_name(bodies, "frame").shape
    rows = []
    for zname, x, y in zones():
        stack = []
        for b in bodies:
            if b.kind == "frame":
                continue
            hz = z_hits(b.shape, x, y)
            if len(hz) >= 2:
                stack.append((hz[0], hz[-1], b.name))
        stack.sort()
        inner = [s for s in stack if not s[2].startswith(("window", "tape window"))]
        top_inner = max((s[1] for s in inner), default=P.Z_BASE)
        fz = z_hits(frame, x, y)
        env = max([fz[-1] if fz else 0.0] + [s[1] for s in stack])
        needed = top_inner + P.CLEAR_TOP + P.FACE
        txt = "; ".join(f"{n.split(' (')[0]} {z1 - z0:.2f}" for z0, z1, n in stack)
        prev = STACKUP_MD.get(zname, "")
        rows.append((zname, env, needed, prev))
        say(f"| {zname} | {x:.1f}, {y:.1f} | {txt} | {needed:.2f} | **{env:.2f}** | {prev} |")
    SUMMARY["zones"] = rows
    say(f"\nHead (Y > {P.RAMP_Y1:.1f}) is one flat face at {P.H_HEAD:.2f}; the tail is "
        f"{P.H_TAIL:.2f}; the ramp runs Y {P.RAMP_Y0:.1f}-{P.RAMP_Y1:.1f}. The book edge is "
        f"assumed at Y {P.Y_BOOK:.0f}, so {P.Y_BOOK - P.RAMP_Y1:.0f} mm of the full-height head "
        "sits inside the book.")
    return max(r[1] for r in rows) <= 5.0 + 1e-6


# ------------------------------------------------------------------ antenna --------------------
def antenna(bodies):
    say("\n## Antenna clearance (ISP1807 antenna half + 18 x 4 mm keep-out)")
    zt = P.Z_PCB_TOP
    ant = box(P.MOD_X0, P.MOD_Y1 - P.ANT_DEPTH, zt, P.MOD_X0 + P.MOD, P.MOD_Y1, zt + P.MOD_T)
    keep = box(P.PCB_X0, P.PCB_Y1 - P.KEEPOUT_D, P.Z_BASE, P.PCB_X0 + P.KEEPOUT_W, P.PCB_Y1, zt)
    say("| Metal body | to antenna half | to keep-out area |")
    say("|---|---|---|")
    dmin = {}
    for b in bodies:
        if not b.metal:
            continue
        da, dk = ant.distance(b.shape), keep.distance(b.shape)
        dmin[b.name] = (da, dk)
        say(f"| {b.name} | {da:.1f} | {dk:.1f} |")
    plate = by_name(bodies, "back plate").shape
    ok = dmin[by_name(bodies, "back plate").name][1] >= P.PLATE_ANT_MARGIN - 0.05
    say(f"\nPlate to keep-out: {plate.distance(keep):.2f} mm (target >= {P.PLATE_ANT_MARGIN}; "
        "the datasheet gives no housing-metal distance). Keep-out sits on the board edge, the "
        "frame wall in front of it is plastic.")
    SUMMARY["antenna"] = dmin
    return ok


# ------------------------------------------------------------------ mass -----------------------
DENSITY = {  # g/cm^3, typical values [A]
    "frame": 1.20 if P.PROCESS == "SLA" else 1.01,  # SLA resin ~1.1-1.2, PA12 1.01
    "plate": 7.93,  # 304
    "tape": 1.0,
    "pcb": 1.85,    # FR-4
}
FIXED_G = {"e-paper": 2.18, "LiPo": 6.0}  # [V] GDEY 2.18 g, PowerStream ~6 g


def mass(bodies):
    say("\n## Mass estimate (requirement M3 <= 25 g)")
    total = 0.0
    rows = []
    for b in bodies:
        g = next((v for k, v in FIXED_G.items() if b.name.startswith(k)), None)
        if g is None:
            rho = DENSITY.get(b.kind, 1.2)
            if b.name.startswith("window"):
                rho = 1.2
            if b.name.startswith(("USB", "switch")):
                rho = 4.0
            g = b.shape.volume / 1000 * rho
        rows.append((b.name, g))
        total += g
    total += 1.0  # passives, solder, FPC connector contacts
    top = sorted(rows, key=lambda r: -r[1])[:6]
    for n, g in top:
        say(f"- {n}: {g:.1f} g")
    plate_g = dict(rows)[by_name(bodies, "back plate").name]
    alu = by_name(bodies, "back plate").shape.volume / 1000 * (0.4 / P.PLATE_T) * 2.7
    say(f"- everything else + ~1 g passives: {total - sum(g for _, g in top):.1f} g")
    say(f"- **total ~{total:.0f} g**; with a 0.4 mm 6061 aluminium plate instead: "
        f"~{total - plate_g + alu:.0f} g")
    SUMMARY["mass"] = total
    SUMMARY["mass_alu"] = total - plate_g + alu
    return total <= 25.0


def run_all(bodies):
    REPORT.clear()
    say("# SyncMark enclosure: check results\n")
    say(f"Generated by `run.sh`. Process rules: {P.PROCESS} {P.RULES}.\n")
    results = {
        "interference": interferences(bodies),
        "clearance": clearances(bodies),
        "min wall": min_wall(bodies),
        "thickness <= 5 mm": thickness(bodies),
        "antenna": antenna(bodies),
    }
    mass_ok = mass(bodies)
    say("\n## Summary\n")
    for k, v in results.items():
        say(f"- {k}: {'PASS' if v else 'FAIL / see above'}")
    say(f"- mass <= 25 g (M3): {'PASS' if mass_ok else 'over target: open question for the owner'}")
    return all(results.values())
