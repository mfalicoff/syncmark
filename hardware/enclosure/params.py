"""Every dimension of the SyncMark enclosure, in mm, with its source.

Coordinates (used by every output, DXFs included):
  X across the bookmark, 0 = left edge seen from the front (display side), W = right edge.
  Y along the bookmark, 0 = tail tip (deep in the book), L = head end (sticks out, USB-C).
  Z through the thickness, 0 = outer back face (steel plate), up = toward the display.

Flags: [V] read from a manufacturer drawing/table; [I] inferred from a drawing (arithmetic or
scaling), treat as unverified; [A] design assumption / choice; [S] service rule (date 2026-12-16).

Sources
  GDEY  Good Display GDEY0154D67 spec v1.2, p.5-6 drawing rev 2022-01-13
        https://evelta.com/content/datasheets/496-GDEY0154D67.pdf
  ISP   Insight SiP ISP1807 datasheet R19, sections 4.1/4.3
        https://www.insightsip.com/fichiers_insightsip/pdf/ble/ISP1807/isp_ble_DS1807.pdf
  SKSL  ALPS SKSL catalog + LCSC mounting drawing + spec KSL-701
        https://tech.alpsalpine.com/cms.media/product_catalog_ta_02_sksl_en_2120525d14.pdf
        https://datasheet.lcsc.com/datasheet/pdf/145c98696c6aee397418d13baef3ac6e.pdf?productCode=C358617
  USB   XUNPU TYPEC-302-BRP16SC16 drawing rev A ("sinks into a 1.6 mm board")
        https://datasheet.lcsc.com/datasheet/pdf/2918a1bf683b19bfd271ed9fd11ad324.pdf?productCode=C2835313
  CELL  PowerStream GEB spec SPE008 appendix 1 (PGEB014461 drawing = PGEB016144 family)
        https://www.powerstream.com/p/PGEB014461.pdf , https://www.powerstream.com/wp/thin-lithium-ion
  FH19  Hirose FH19C/FH19SC catalog p.2-3  https://static.chipdip.ru/lib/701/DOC043701746.pdf
  JLC   JLC3DP design guideline  https://jlc3dp.com/help/article/3d-printing-design-guideline
        SLA page https://jlc3dp.com/capabilities/3d-printing-service/stereolithography
  3M    3M 200MP transfer tapes 467MP / 468MP  https://www.3m.com/3M/en_US/p/d/b40071696/
  OSH   OSH Cut 304 hardened shim stock 0.012"
        https://www.oshcut.com/materialdetails/stainless-steel-shim-stock-304-18-8-hardened
"""

# ---------------------------------------------------------------- print process (JLC3DP) -------
PROCESS = "SLA"  # "SLA" (resin, recommended) or "MJF" (PA12). Changes the rule set below.
RULES = {
    # min wall: JLC SLA page ">=0.8"; MJF ">=1.0". clearances: assembled / moving. [S] JLC
    "SLA": dict(min_wall=0.8, clear_fit=0.2, clear_move=0.5, min_hole=1.0, tol=0.2),
    "MJF": dict(min_wall=1.0, clear_fit=0.3, clear_move=0.6, min_hole=1.5, tol=0.3),
}[PROCESS]

# ---------------------------------------------------------------- outline ----------------------
W = 49.0          # [A] width. 48 asked; +1 so the 44 mm cell gets 0.5 mm a side inside 2.0 walls
L = 150.0         # [A] length (owner: ~48 x 150)
R_HEAD = 4.0      # [A] plan corner radius at the head end
R_TAIL = 8.0      # [A] plan corner radius at the tail tip (pages)
EDGE_R = 1.0      # [A] front perimeter fillet (requirement M10: >= 1 mm)
EDGE_R_BACK = 0.8  # [A] back perimeter fillet: larger would leave a knife edge on the 1.2 lip
Y_BOOK = 104.0    # [A] where the book's top edge sits; the head (Y > Y_BOOK) sticks out

# ---------------------------------------------------------------- frame ------------------------
WALL = 2.0        # [A] side/end wall: 1.2 lip around the plate edge + 0.8 bond land on the plate
LIP = 1.2         # [A] frame lip that hides the steel edge (plate inset from the outline)
FACE = 1.0        # [A] front face; >= JLC SLA 0.8 and the 1.0 their size table gives for ~50 mm
TAIL_BLOCK = 12.5  # [A] solid printed tail tip (bond area, no cavity), Y 0..TAIL_BLOCK

# ---------------------------------------------------------------- sheet + adhesive -------------
PLATE_T = 0.30    # [A] 304 stainless, OSH Cut 0.012" shim stock (+-0.015) [S] OSH
TAPE_T = 0.13     # [V] 3M 468MP 200MP transfer adhesive, 0.13 mm (5.2 mil) [3M]
TAPE_WIN_T = TAPE_T  # [A] same 468MP sheet for the window ring (one tape to buy)
Z_BASE = PLATE_T + TAPE_T  # top of the tape on the plate: PCB, panel and cell sit here

# ---------------------------------------------------------------- PCB --------------------------
PCB_T = 1.2       # [A] 1.2 mm FR-4: the USB-C shell sinks 1.6 below the PCB top, so a 1.2 board on
                  #     the plate puts the shell bottom flush with the back face (in a plate notch)
PCB_GAP = 0.2     # [A] PCB edge to frame wall (JLC SLA assembled clearance 0.2)
PCB_Y0 = 80.0     # [A] bottom (tail-side) edge of the board
PCB_X0, PCB_X1 = WALL + PCB_GAP, W - WALL - PCB_GAP
PCB_Y1 = L - WALL - PCB_GAP
Z_PCB_TOP = Z_BASE + PCB_T

# ---------------------------------------------------------------- display GDEY0154D67 ----------
PANEL_W, PANEL_H, PANEL_T = 31.80, 37.32, 1.00  # [V] GDEY +-0.2 / +-0.2 / +-0.1
PANEL_AA = 27.0       # [V] active area, square
PANEL_VA = 27.7       # [V] viewing area
PANEL_AA_FAR = 2.40   # [V] AA to the edge opposite the FPC (and to each side, centred)
PANEL_TFT_T = 0.50    # [V/I] bottom (TFT) glass, the FPC is bonded on its step
FPC_LEN = 14.30       # [V] glass edge to tail end
FPC_W_GLASS = 13.90   # [V] (reference) width near the glass
FPC_W_END = 12.50     # [V] width at the contact end
FPC_X_OFF = 9.60      # [V] long glass side to FPC edge (which side: [I], assumed left)
FPC_T = 0.12          # [A] flexible part (not dimensioned)
FPC_STIFF_T = 0.30    # [V] 0.30 +-0.05 at the contacts
FPC_STIFF_L = 6.0     # [V] thick zone from the tail end
FPC_INSERT = 2.15     # [V] FH19 insertion depth
PANEL_X0 = (W - PANEL_W) / 2   # [A] centred
PANEL_GAP = 0.2       # [A] panel to PCB cutout edge
MODULE_WEB = 3.0      # [A] PCB web between module and panel cutout (LGA fan-out room)
CUTOUT_FPC_EXTRA = 2.0  # [A] cutout extends past the FPC edge so the tail can rise to PCB top

# ---------------------------------------------------------------- window + bezel ---------------
WIN_T = 0.5           # [A] 0.5 mm (0.020") clear polycarbonate, flush with the face; ~0.9 mm
                      #     centre deflection under a 5 N point load, gap to the glass ~2.4 mm
WIN_SIZE = 33.0       # [A] square, R1.5 corners
WIN_R = 1.5
WIN_RECESS_GAP = 0.1  # [A] window to recess wall
APERTURE_BOT = 28.0   # [A] opening at the panel side (VA 27.7 + 0.15 a side)
APERTURE_TOP = 30.0   # [A] opening under the window (chamfered for viewing angle)
BEZEL_PANEL_GAP = 0.4  # [A] bezel never touches the glass
BEZEL_MARGIN = 1.5    # [A] bezel block beyond the window recess, lands on the PCB rails
BEZEL_LAND_GAP = 0.05  # [A] nominal gap bezel to PCB top (light contact after tolerances)

# ---------------------------------------------------------------- module ISP1807-LR ------------
MOD = 8.0             # [V] 8.0 x 8.0, +-0.03
MOD_T = 1.0           # [V]
ANT_DEPTH = 4.0       # [V] antenna half: 4.0 mm band on the edge opposite pin-1 row
KEEPOUT_W = 18.0      # [V] >= 18.0 mm along the board edge, no copper on any layer
KEEPOUT_D = 4.0       # [V] 4.0 mm deep
MOD_CX = PCB_X0 + KEEPOUT_W / 2   # [A] keep-out starts at the PCB's left edge
PLATE_ANT_MARGIN = 3.0  # [A] plate stays >= 3 mm from the keep-out (datasheet gives no figure)

# ---------------------------------------------------------------- USB-C TYPEC-302-BRP16SC16 ----
USB_W, USB_H = 8.94, 3.16   # [I] outer shell (opening 8.34 x 2.56 [V])
USB_LEN = 6.50        # [V] shell length (7.20 with the pin tails [V])
USB_TAIL = 0.70       # [V]
USB_SINK = 1.60       # [V] shell bottom 1.60 below the PCB top
USB_TABS = 11.24      # [V] across the mounting tabs
USB_CUT_W, USB_CUT_D = 9.24, 6.70  # [V] board cutout
USB_CX = 33.0         # [A]
USB_FRONT_RECESS = 0.3  # [A] shell front behind the outer end face
USB_OPEN_GAP = 0.2    # [A] wall opening around the shell
USB_TONGUE_W = 13.4   # [A] PCB tongue carrying the receptacle into the end wall
USB_PLATE_GAP = 0.3   # [A] plate notch around the shell

# ---------------------------------------------------------------- buttons SKSLLAE010 -----------
SW_W = 4.5            # [V] along the board edge
SW_D = 2.1            # [V] body depth without stem (2.6 with stem)
SW_ABOVE = 1.6        # [V] above PCB top
SW_BELOW = 0.6        # [V] below PCB top (half-mount)
SW_LOWER_W = 3.5      # [V] part that drops into the notch
SW_NOTCH_W = 3.9      # [V] board notch 3.9 +-0.05
SW_NOTCH_D = 2.3      # [V] >= 1.75 (body 2.1 deep + 0.2)
SW_STEM = 0.5         # [V] 2.6 - 2.1
SW_STEM_D = 1.8       # [V/I] round stem, ~1.8-2.1
SW_STEM_Z = 0.5       # [I] stem centre above PCB top
SW_TRAVEL = 0.15      # [V] +-0.1
SW_FORCE = 1.6        # [V] N, SKSLLAE010
SW_EDGE_INSET = 0.4   # [A] board edge stepped in at each switch so the stem clears the wall
SWITCHES = {          # name: (side, Y of switch centre)   [A]
    "Up": ("R", 130.0),
    "Down": ("R", 114.0),
    "Sync": ("L", 122.0),
}

# ---------------------------------------------------------------- flexure actuator -------------
TAB_T = 0.8 if PROCESS == "SLA" else 1.0   # [A] outer skin of the wall that bends (>= min wall)
TAB_L = 9.0           # [A] cantilever length along Y
TAB_SLOT = 0.4        # [A] slot around the tab (> JLC 0.2 fit clearance; it does not slide)
POCKET_Z0 = Z_BASE + 0.8   # [A] keeps an 0.8 land under the pocket
POCKET_Z1 = POCKET_Z0 + 2.0
NUB_GAP = 0.15        # [A] nub to stem tip at rest (so tolerance cannot pre-press the switch)
NUB_W = 2.0           # [V] ALPS: flat ~2 mm tip, centre offset <= 0.35
NUB_FROM_FREE = 1.5   # [A] nub centre from the free end

# ---------------------------------------------------------------- FPC connector ----------------
ZIF_W, ZIF_D, ZIF_H = 14.0, 3.5, 0.9  # [V] FH19SC-24S-0.5SH (0.3 mm FPC version); depth [I] sum

# ---------------------------------------------------------------- battery PGEB016144 -----------
CELL_W, CELL_L, CELL_T = 44.0, 61.0, 1.0  # [V] 43.5-44.5 / 59.5-61.0 / 0.8-1.0
CELL_TAB_L = 4.5      # [V] 4-5
CELL_TAB_W = 2.0      # [V] 1.6-2
CELL_TAB_X = (14.7, 30.0)  # [V] tab centres from one long side (PowerStream annotation)
CELL_SWELL = 0.2      # [A] requirement B5
CELL_GAP_END = 0.5    # [A] tab ends to PCB edge

# ---------------------------------------------------------------- other board parts (boxes) ----
# name: (x0, y0, w, d, h)  -- footprints are placement proposals [A]; heights per parts.md
PARTS = {
    "L1 47uH (boost)": (4.0, 89.0, 2.5, 2.0, 1.2),        # height <= 1.2 [unverified]
    "Q1/D1-D3/C (boost)": (4.0, 92.5, 9.0, 4.0, 1.1),     # SOD-123 1.1 [unverified]
    "BQ25101 charger": (41.0, 141.0, 1.6, 0.9, 0.6),      # [V] 1.6 x 0.9
    "S-82M1A + FETs": (41.0, 84.0, 4.0, 3.0, 0.8),
    "Batt conn (Pico-EZmate Slim)": (34.5, 81.0, 4.0, 3.0, 1.2),  # mated 1.2 [V]
    "ESD + CC resistors": (43.0, 137.8, 3.0, 2.5, 0.6),
}
TAG_CONNECT = (36.0, 88.0, 8.5, 4.0)  # [A] TC2030-NL pad field, zero height (x0, y0, w, d)

# ---------------------------------------------------------------- head thickness ---------------
CLEAR_TOP = 0.15      # [A] tallest part to the underside of the face
RAMP_LEN = 6.5        # [A] head-to-tail ramp length on the front face
LANYARD = True        # [A] ribbon hole in the top-right corner (no thickness cost)
LANYARD_D = 2.0       # [A] >= JLC SLA 1.0 min hole
LANYARD_RING = 1.4    # [A] wall around the hole


# --- derived positions -------------------------------------------------------------------------
MOD_X0 = MOD_CX - MOD / 2
MOD_Y1 = PCB_Y1                     # antenna edge flush with the board edge [V: ISP placement]
MOD_Y0 = MOD_Y1 - MOD
PANEL_Y1 = MOD_Y0 - MODULE_WEB - PANEL_GAP       # far edge (opposite the FPC), toward the head
PANEL_Y0 = PANEL_Y1 - PANEL_H                    # FPC edge, toward the tail
AA_CX = PANEL_X0 + PANEL_W / 2
AA_CY = PANEL_Y1 - PANEL_AA_FAR - PANEL_AA / 2
CUT_X0, CUT_X1 = PANEL_X0 - PANEL_GAP, PANEL_X0 + PANEL_W + PANEL_GAP
CUT_Y0, CUT_Y1 = PANEL_Y0 - CUTOUT_FPC_EXTRA, PANEL_Y1 + PANEL_GAP
FPC_X0 = PANEL_X0 + FPC_X_OFF
ZIF_FRONT = PANEL_Y0 - FPC_LEN + FPC_INSERT        # FPC enters the connector here
ZIF_CX = FPC_X0 + FPC_W_END / 2

SW_TOP = Z_PCB_TOP + SW_ABOVE
USB_Z0 = Z_PCB_TOP - USB_SINK                      # shell bottom
USB_TOP = USB_Z0 + USB_H
USB_FRONT = L - USB_FRONT_RECESS                    # shell front and PCB tongue edge

FACE_INNER_HEAD = max(SW_TOP, USB_TOP, Z_PCB_TOP + MOD_T, Z_PCB_TOP + 1.2) + CLEAR_TOP
H_HEAD = FACE_INNER_HEAD + FACE
H_TAIL = Z_BASE + CELL_T + CELL_SWELL + FACE

CELL_Y1 = PCB_Y0 - CELL_GAP_END - CELL_TAB_L
CELL_Y0 = CELL_Y1 - CELL_L
CELL_X0 = (W - CELL_W) / 2
RAMP_Y1 = PCB_Y0 + 0.5      # full head height from just after the PCB edge
RAMP_Y0 = RAMP_Y1 - RAMP_LEN

LANYARD_C = (W - R_HEAD, L - R_HEAD)   # centre of the head-corner radius

WIN_CX, WIN_CY = AA_CX, AA_CY
Z_PANEL_TOP = Z_BASE + PANEL_T
Z_BEZEL_PANEL = Z_PANEL_TOP + BEZEL_PANEL_GAP
Z_WIN0 = H_HEAD - WIN_T
Z_RECESS = Z_WIN0 - TAPE_WIN_T
