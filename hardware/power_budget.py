#!/usr/bin/env python3
"""SyncMark power budget: days per charge for a few usage levels and battery sizes.

Run (NixOS, no global python):
    nix shell nixpkgs#python3 -c python3 hardware/power_budget.py
    nix shell nixpkgs#python3 -c python3 hardware/power_budget.py --turns 50 150 300 --syncs 1 --full-every 5

Every figure below carries its source; see hardware/power-budget.md for the links.
Currents are the datasheet values at 3.0 V. The nRF52840 runs from the cell through its own
DC/DC (VDDH -> REG0), so the real battery-side current is lower by roughly 3.0 / (3.7 * eff).
That saving is ignored here, which makes the results conservative.
"""

import argparse

# ---------------------------------------------------------------- always-on (sleep) floor, uA
SLEEP_UA = {
    # nRF52840 PS, ION_RAMON_RTC: System ON, full 256 kB RAM retained, RTC wake (LFRC).
    "nRF52840 System ON + RTC + full RAM": 3.16,
    # GDEY0154D67 spec v1.2, Idslp_VCI typ (max 5 uA). Panel kept in deep sleep between updates.
    "e-paper SSD1681 deep sleep": 1.0,
    # ABLIC S-82M1A datasheet, operating current typ at VDD = 3.4 V (max 0.99 uA).
    "battery protector S-82M1A": 0.6,
    # TI BQ25101 product page: battery output leakage, max.
    "charger BQ25101 leakage": 0.075,
}

# ---------------------------------------------------------------- per-action charge, mA*s
CPU_MA = 3.3          # nRF52840 PS ICPU0: CPU from flash, HFXO, DC/DC.
EPD_MA = 1.5          # GDEY0154D67 spec: Iopr_VCI typ during an update at 3.0 V.
EPD_PARTIAL_S = 0.26  # GDEY0154D67 spec: partial update time, 25 C.
EPD_FULL_S = 2.0      # GDEY0154D67 spec: full update time, 25 C.
# ESTIMATE: MCU awake per page turn for wake, debounce, state machine, flash append, panel
# reset/init and writing both 5000-byte RAM banks over SPI. To be measured on the PPK2.
TURN_CPU_S = 0.030
# ESTIMATE: panel reset + init sequence before the waveform starts, at the update current.
EPD_INIT_S = 0.010

# BLE during a sync. TX/RX currents are from the nRF52840 PS (IRADIO_TX1 6.40 mA at 0 dBm,
# IRADIO_RX0 6.26 mA); the timings are ESTIMATES until measured.
ADV_INTERVAL_S = 0.020   # fast advertising so the phone connects quickly
ADV_EVENT_UC = 14.0      # 3 channels x (~0.3 ms TX + ~0.2 ms RX + ~0.15 ms ramp) x 6.4 mA + CPU
CONN_AVG_MA = 1.0        # 15 ms connection interval, 2M PHY, CPU servicing GATT; conservative


def full_refresh_mas() -> float:
    """One full refresh including the CPU wake that starts it."""
    return EPD_MA * (EPD_INIT_S + EPD_FULL_S) + CPU_MA * TURN_CPU_S


def page_turn_mas(full_every: int) -> float:
    """Average charge per page turn, including the share of periodic full refreshes."""
    partial = EPD_MA * (EPD_INIT_S + EPD_PARTIAL_S) + CPU_MA * TURN_CPU_S
    full = full_refresh_mas()
    if full_every <= 0:
        return partial
    return partial + (full - partial) / full_every


def sync_mas(adv_s: float, conn_s: float) -> float:
    adv = (adv_s / ADV_INTERVAL_S) * ADV_EVENT_UC / 1000.0
    conn = conn_s * CONN_AVG_MA
    # The screen shows "syncing" then "synced": two partial updates.
    screen = 2 * (EPD_MA * (EPD_INIT_S + EPD_PARTIAL_S) + CPU_MA * TURN_CPU_S)
    return adv + conn + screen


def daily_mah(turns: float, syncs: float, full_every: int, adv_s: float, conn_s: float,
              self_discharge_pct_month: float, capacity_mah: float, extra_sleep_ua: float = 0.0,
              daily_full: float = 1.0) -> dict:
    sleep_ua = sum(SLEEP_UA.values()) + extra_sleep_ua
    sleep = sleep_ua * 24 / 1000.0
    # GDEY0154D67 spec, precautions (5): refresh at least every 24 h against image sticking.
    # Counted on top of the page-turn refreshes (conservative on days with reading).
    turn = (turns * page_turn_mas(full_every) + daily_full * full_refresh_mas()) / 3600.0
    sync = syncs * sync_mas(adv_s, conn_s) / 3600.0
    selfd = capacity_mah * self_discharge_pct_month / 100.0 / 30.0
    return {"sleep": sleep, "turns": turn, "sync": sync, "self": selfd,
            "total": sleep + turn + sync + selfd}


# name, capacity mAh, cell thickness mm (see parts.md)
BATTERIES = [
    ("PowerStream GM201030-PCB", 43, 2.0),
    ("DNK Power DNK302030", 120, 3.0),
    ("PowerStream PGEB016144", 200, 1.0),
]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--turns", type=float, nargs="+", default=[50, 150, 300], help="page turns per day")
    ap.add_argument("--syncs", type=float, default=1, help="syncs per day")
    ap.add_argument("--full-every", type=int, default=5,
                    help="full refresh after this many partial ones (GDEY0154D67 spec 7-2 note: 5; 0 = never)")
    ap.add_argument("--daily-full", type=float, default=1.0,
                    help="extra full refreshes per day (GDEY0154D67 spec precaution 5: at least every 24 h)")
    ap.add_argument("--adv-s", type=float, default=5.0, help="advertising time per sync, s")
    ap.add_argument("--conn-s", type=float, default=5.0, help="connected time per sync, s")
    ap.add_argument("--usable", type=float, default=0.8,
                    help="usable fraction of rated capacity (cut-off ~3.3 V for a 3.0 V REG0 rail)")
    ap.add_argument("--self-discharge", type=float, default=3.0,
                    help="LiPo self-discharge, %% of capacity per month (UNVERIFIED typical value)")
    ap.add_argument("--extra-sleep-ua", type=float, default=0.0,
                    help="extra always-on current, uA (e.g. 20 = panel left in RAM-retaining sleep)")
    a = ap.parse_args()

    print("Sleep floor:")
    for k, v in SLEEP_UA.items():
        print(f"  {k:40s} {v:6.3f} uA")
    if a.extra_sleep_ua:
        print(f"  {'extra (--extra-sleep-ua)':40s} {a.extra_sleep_ua:6.3f} uA")
    print(f"  {'total':40s} {sum(SLEEP_UA.values()) + a.extra_sleep_ua:6.3f} uA")
    print(f"Per page turn (avg, full every {a.full_every}): {page_turn_mas(a.full_every):.3f} mA*s"
          f" = {page_turn_mas(a.full_every) / 3.6:.3f} uAh")
    print(f"Daily anti-ghosting full refreshes: {a.daily_full:g} x {full_refresh_mas():.3f} mA*s")
    print(f"Per sync ({a.adv_s:g} s adv + {a.conn_s:g} s connected): {sync_mas(a.adv_s, a.conn_s):.2f} mA*s"
          f" = {sync_mas(a.adv_s, a.conn_s) / 3.6:.2f} uAh")
    print()

    for turns in a.turns:
        print(f"## {turns:g} page turns/day, {a.syncs:g} sync(s)/day")
        print(f"{'battery':28s} {'mAh':>5s} {'mm':>4s} {'sleep':>7s} {'turns':>7s} {'sync':>7s} {'self-d':>7s}"
              f" {'mAh/day':>8s} {'days':>6s} {'days*':>6s}")
        for name, cap, mm in BATTERIES:
            d = daily_mah(turns, a.syncs, a.full_every, a.adv_s, a.conn_s, a.self_discharge, cap,
                          a.extra_sleep_ua, a.daily_full)
            usable = cap * a.usable
            days = usable / d["total"]
            days_no_sd = usable / (d["total"] - d["self"])
            print(f"{name:28s} {cap:5d} {mm:4.1f} {d['sleep']:7.3f} {d['turns']:7.3f} {d['sync']:7.3f}"
                  f" {d['self']:7.3f} {d['total']:8.3f} {days:6.0f} {days_no_sd:6.0f}")
        print()
    print("days  = including self-discharge; days* = electrical load only.")
    print("Real life is also capped by the owner charging it; anything over ~90 days is 'months'.")


if __name__ == "__main__":
    main()
