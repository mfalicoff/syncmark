"""Small software renderer for build123d shapes (no OpenGL needed).

Shaded views: tessellate, flat-shade each triangle, rasterise with a z-buffer (numpy), outline
where the body under the pixel changes. Sections: cut each body with a plane, fill in 2D.
"""

from __future__ import annotations

import math

import numpy as np
import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Polygon as MplPolygon

from build123d import Box, Plane


def _mesh(shape, tol=0.02):
    verts, tris = shape.tessellate(tol, 0.2)
    v = np.array([[p.X, p.Y, p.Z] for p in verts], dtype=float)
    t = np.array(tris, dtype=int)
    return v, t


def _view_matrix(elev_deg: float, azim_deg: float):
    """Rows: screen-x, screen-y, toward-viewer, for a camera at (elev, azim)."""
    e, a = np.radians(elev_deg), np.radians(azim_deg)
    view = np.array([np.cos(e) * np.cos(a), np.cos(e) * np.sin(a), np.sin(e)])
    up = np.array([0.0, 0.0, 1.0])
    if abs(np.dot(view, up)) > 0.99:
        up = np.array([0.0, 1.0, 0.0])
    right = np.cross(up, view)
    right /= np.linalg.norm(right)
    true_up = np.cross(view, right)
    return np.vstack([right, true_up, view])


def shaded(bodies, path, elev=30, azim=-60, title=None, size=(10, 7), tol=0.02,
           light=(0.35, -0.45, 1.0), px=1800, labels=None, dpi=160):
    """bodies: list of (shape, rgb, alpha). Opaque bodies z-buffered, translucent ones blended."""
    m = _view_matrix(elev, azim)
    Ld = np.array(light, float)
    Ld /= np.linalg.norm(Ld)
    meshes = []
    for idx, (shape, rgb, alpha) in enumerate(bodies):
        v, t = _mesh(shape, tol)
        if len(t):
            meshes.append((idx, v @ m.T, v, t, np.array(rgb, float), alpha))
    allp = np.vstack([p for _, p, _, _, _, _ in meshes])
    lo, hi = allp[:, :2].min(0), allp[:, :2].max(0)
    span = hi - lo
    aspect = span[1] / span[0]
    Wpx = px if aspect <= 1 else int(px / aspect)
    Hpx = int(Wpx * aspect)
    scale = (Wpx - 20) / span[0]
    img = np.ones((Hpx, Wpx, 3))
    zbuf = np.full((Hpx, Wpx), -np.inf)
    ids = np.full((Hpx, Wpx), -1, int)

    def raster(p, v, t, rgb, alpha, idx, blend):
        sx = (p[:, 0] - lo[0]) * scale + 10
        sy = (hi[1] - p[:, 1]) * scale + 10
        tri = v[t]
        n = np.cross(tri[:, 1] - tri[:, 0], tri[:, 2] - tri[:, 0])
        nn = np.linalg.norm(n, axis=1)
        nn[nn == 0] = 1
        n /= nn[:, None]
        shade = 0.30 + 0.70 * np.abs(n @ Ld)
        for k, (a, b, c) in enumerate(t):
            xa, xb, xc = sx[a], sx[b], sx[c]
            ya, yb, yc = sy[a], sy[b], sy[c]
            x0, x1 = int(max(min(xa, xb, xc), 0)), int(min(max(xa, xb, xc), Wpx - 1))
            y0, y1 = int(max(min(ya, yb, yc), 0)), int(min(max(ya, yb, yc), Hpx - 1))
            if x1 < x0 or y1 < y0:
                continue
            d = (yb - yc) * (xa - xc) + (xc - xb) * (ya - yc)
            if abs(d) < 1e-9:
                continue
            X, Y = np.meshgrid(np.arange(x0, x1 + 1) + 0.5, np.arange(y0, y1 + 1) + 0.5)
            l0 = ((yb - yc) * (X - xc) + (xc - xb) * (Y - yc)) / d
            l1 = ((yc - ya) * (X - xc) + (xa - xc) * (Y - yc)) / d
            l2 = 1 - l0 - l1
            ins = (l0 >= -1e-6) & (l1 >= -1e-6) & (l2 >= -1e-6)
            if not ins.any():
                continue
            z = l0 * p[a, 2] + l1 * p[b, 2] + l2 * p[c, 2]
            sl = (slice(y0, y1 + 1), slice(x0, x1 + 1))
            front = ins & (z > zbuf[sl] + 1e-6)
            if not front.any():
                continue
            col = np.clip(rgb * shade[k], 0, 1)
            if blend:
                sub = img[sl]
                sub[front] = alpha * col + (1 - alpha) * sub[front]
            else:
                zbuf[sl][front] = z[front]
                img[sl][front] = col
                ids[sl][front] = idx

    for idx, p, v, t, rgb, alpha in meshes:
        if alpha >= 1:
            raster(p, v, t, rgb, alpha, idx, False)
    for idx, p, v, t, rgb, alpha in meshes:
        if alpha < 1:
            raster(p, v, t, rgb, alpha, idx, True)
    # outlines where the visible body changes or depth jumps
    edge = np.zeros(ids.shape, bool)
    edge[:, 1:] |= ids[:, 1:] != ids[:, :-1]
    edge[1:, :] |= ids[1:, :] != ids[:-1, :]
    zf = np.where(np.isfinite(zbuf), zbuf, 0)
    jump = 0.25  # mm of depth
    edge[:, 1:] |= np.abs(zf[:, 1:] - zf[:, :-1]) > jump
    edge[1:, :] |= np.abs(zf[1:, :] - zf[:-1, :]) > jump
    img[edge] *= 0.35

    fig, ax = plt.subplots(figsize=size)
    ax.imshow(img, interpolation="antialiased")
    ax.axis("off")
    if labels:
        for (x, y, z), text in labels:
            s = m @ np.array([x, y, z])
            ax.annotate(text, ((s[0] - lo[0]) * scale + 10, (hi[1] - s[1]) * scale + 10),
                        fontsize=7, ha="center",
                        bbox=dict(boxstyle="round,pad=0.2", fc="white", ec="0.6", alpha=0.85))
    if title:
        ax.set_title(title, fontsize=10)
    fig.tight_layout()
    fig.savefig(path, dpi=dpi, facecolor="white")
    plt.close(fig)


def section_faces(shape, plane: Plane):
    """Faces of `shape` cut by `plane`, as (outer, [inner...]) lists of 2D points."""
    slab = plane * Box(1000, 1000, 1e-4)
    try:
        cut = shape & slab
    except Exception:  # noqa: BLE001
        return []
    out = []
    for f in cut.faces():
        nrm = f.normal_at()
        if nrm.dot(plane.z_dir) < 0.99:  # keep one of the two slab faces
            continue
        loc = plane.to_local_coords(f)
        out.append((_wire_pts(loc.outer_wire()), [_wire_pts(w) for w in loc.inner_wires()]))
    return out


def _wire_pts(wire):
    """Ordered polygon through a wire, keeping its corners exactly (lines: end points only)."""
    from OCP.BRepTools import BRepTools_WireExplorer
    from build123d import Edge

    pts = []
    exp = BRepTools_WireExplorer(wire.wrapped)
    while exp.More():
        e = Edge(exp.Current())
        n = 2 if e.geom_type.name == "LINE" else 24
        seg = [e @ t for t in np.linspace(0, 1, n)]
        seg = [(p.X, p.Y) for p in seg]
        if pts:
            last = np.array(pts[-1])
            if np.linalg.norm(last - seg[-1]) < np.linalg.norm(last - seg[0]):
                seg.reverse()
        pts.extend(seg)
        exp.Next()
    return pts


def section(bodies, plane: Plane, path, title, xlim=None, ylim=None, size=(14, 4.2),
            notes=None, dpi=170, legend=True):
    """bodies: list of (name, shape, rgb). Draws the plane cut, holes punched in white."""
    fig, ax = plt.subplots(figsize=size)
    for name, shape, rgb in bodies:
        faces = section_faces(shape, plane)
        first = True
        for outer, inners in faces:
            ax.add_patch(MplPolygon(outer, closed=True, fc=rgb, ec="k", lw=0.3,
                                    label=name if first else None))
            for iw in inners:
                ax.add_patch(MplPolygon(iw, closed=True, fc="white", ec="k", lw=0.3))
            first = False
    ax.autoscale()
    if xlim:
        ax.set_xlim(*xlim)
    if ylim:
        ax.set_ylim(*ylim)
    ax.set_aspect("equal")
    ax.grid(True, lw=0.2, alpha=0.5)
    ax.set_xlabel("mm")
    ax.set_ylabel("Z (mm, 0 = outer back face)")
    ax.set_title(title, fontsize=10)
    if legend:
        ax.legend(loc="upper left", bbox_to_anchor=(1.0, 1.0), fontsize=7, frameon=False)
    if notes:
        for x, y, text in notes:
            ax.annotate(text, (x, y), fontsize=6.5)
    fig.tight_layout()
    fig.savefig(path, dpi=dpi, facecolor="white")
    plt.close(fig)
