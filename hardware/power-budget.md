# SyncMark power budget

Computed by [`power_budget.py`](power_budget.py) (standard library only):

```sh
nix shell nixpkgs#python3 -c python3 hardware/power_budget.py                    # defaults below
nix shell nixpkgs#python3 -c python3 hardware/power_budget.py --turns 150 --syncs 3 --full-every 20
nix shell nixpkgs#python3 -c python3 hardware/power_budget.py --extra-sleep-ua 20 # a sleep bug
```

## Model

The device is asleep almost all the time. Three things cost energy:

1. **Sleep floor**, 24 h a day: nRF52840 in System ON with the RTC running and RAM kept (the event
   log lives in RAM), the panel in deep sleep, the protector and the charger leakage.
2. **Page turn**: the button's port event wakes the CPU, it runs the state machine, appends the
   event to flash, resets and initialises the panel, writes both RAM banks and starts a partial
   update. The CPU sleeps while the panel's BUSY line is high. Every `--full-every` turns, a full
   refresh replaces the partial one (Good Display recommends one after 5 partials).
3. **Sync**: advertise at 20 ms until the phone connects, stay connected while Status, Events
   and the Ack go through, plus two partial updates ("syncing", "synced").

Battery self-discharge is added as its own column because it is larger than the electrical load.

### Figures and sources

| Figure | Value | Source |
|---|---|---|
| nRF52840 System ON, full RAM, RTC (ION_RAMON_RTC) | 3.16 uA | [nRF52840 PS, sleep](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_sleep.html) |
| Panel deep sleep (Idslp_VCI, typ) | 1.0 uA (max 5) | [GDEY0154D67 spec v1.2](https://evelta.com/content/datasheets/496-GDEY0154D67.pdf), section 7-2 |
| Protector S-82M1A operating current (typ) | 0.6 uA | [S-82M1A datasheet](https://www.mouser.com/datasheet/2/360/S82M1A_E-2492186.pdf) |
| Charger BQ25101 battery leakage (max) | 0.075 uA | [TI BQ25101](https://www.ti.com/product/BQ25101) |
| CPU running from flash, DC/DC (ICPU0) | 3.3 mA | [nRF52840 PS, CPU](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_cpu.html) |
| Panel current during an update (Iopr_VCI, typ) | 1.5 mA | GDEY0154D67 spec, section 7-2 |
| Partial / full update time | 0.26 s / 2.0 s | GDEY0154D67 spec, section 7-2 |
| Radio TX 0 dBm / RX 1 Mbps, DC/DC | 6.40 / 6.26 mA | [nRF52840 PS, radio](https://docs.nordicsemi.com/bundle/ps_nrf52840/page/_tmp/nrf52840/autodita/CURRENT/parameters.i_radio.html) |
| CPU awake per page turn | 30 ms | **estimate** (SPI writes 2 x 5000 bytes at 8 MHz = 10 ms, plus init and flash) |
| Panel reset/init before the waveform | 10 ms at 1.5 mA | **estimate** |
| Charge per advertising event (3 channels) | 14 uC | **estimate** from the radio currents: 3 x (0.3 ms TX + 0.2 ms RX + 0.15 ms ramp) x 6.4 mA + CPU |
| Average current while connected | 1.0 mA | **estimate**, conservative for a 15 ms interval with the CPU servicing GATT |
| Advertising / connected time per sync | 5 s / 5 s | **estimate**; app already open on the phone |
| Usable capacity | 80 % | **assumption**: stop at ~3.3 V so REG0 can still hold 3.0 V |
| LiPo self-discharge | 3 %/month | **unverified** typical figure; vendor datasheets give it as capacity retention after storage |

All currents are datasheet values at 3.0 V. The nRF52840 converts down from the 3.7 V cell with its
DC/DC, so battery-side current is about 3.0 / (3.7 x efficiency) of these figures. The model ignores
that saving, so it overstates consumption by roughly 10-20 %.

## Results

Defaults: 1 sync/day, full refresh every 5 page turns, 5 s advertising + 5 s connected.

Per action: **0.285 uAh per page turn** (average incl. full refreshes; 0.14 uAh for a partial alone),
**2.6 uAh per sync**. Sleep floor: **4.8 uA = 0.116 mAh/day**.

| Page turns/day | Battery | mAh | Cell mm | Sleep | Turns | Sync | Self-dis. | mAh/day | **Days** | Days, no self-dis. |
|---|---|---|---|---|---|---|---|---|---|---|
| 50 | GM201030-PCB | 43 | 2.0 | 0.116 | 0.014 | 0.003 | 0.043 | 0.176 | **196** | 259 |
| 50 | DNK302030 | 120 | 3.0 | 0.116 | 0.014 | 0.003 | 0.120 | 0.253 | **380** | 722 |
| 50 | PGEB016144 | 200 | 1.0 | 0.116 | 0.014 | 0.003 | 0.200 | 0.333 | **481** | 1204 |
| 150 | GM201030-PCB | 43 | 2.0 | 0.116 | 0.043 | 0.003 | 0.043 | 0.204 | **168** | 213 |
| 150 | DNK302030 | 120 | 3.0 | 0.116 | 0.043 | 0.003 | 0.120 | 0.281 | **341** | 595 |
| 150 | PGEB016144 | 200 | 1.0 | 0.116 | 0.043 | 0.003 | 0.200 | 0.361 | **443** | 991 |
| 300 | GM201030-PCB | 43 | 2.0 | 0.116 | 0.086 | 0.003 | 0.043 | 0.247 | **139** | 168 |
| 300 | DNK302030 | 120 | 3.0 | 0.116 | 0.086 | 0.003 | 0.120 | 0.324 | **296** | 470 |
| 300 | PGEB016144 | 200 | 1.0 | 0.116 | 0.086 | 0.003 | 0.200 | 0.404 | **396** | 784 |

Stress cases (150 turns/day unless noted):

| Case | GM201030-PCB 43 mAh | PGEB016144 200 mAh |
|---|---|---|
| Default | 168 d | 443 d |
| 300 turns, 3 syncs/day, 30 s advertising + 10 s connected each | 127 d | 374 d |
| Panel left in RAM-retaining sleep (+20 uA, `--extra-sleep-ua 20`) | 50 d | 190 d |

## What this means

- **"Weeks" is easily met; months is realistic.** At 150 turns/day even the 43 mAh, 2 mm cell lasts
  about 5 months. The cell can be picked for thickness, not capacity.
- **The sleep floor dominates**, then self-discharge. Page turns are ~20 % of the load at 150/day,
  sync is noise. So the design effort goes into the floor: panel in deep sleep (not "sleep",
  which is 20 uA), buttons on GPIOTE PORT events (a plain GPIOTE IN channel costs 17 uA),
  low-leakage charger and protector, no dividers.
- RAM retention costs ~1.7 uA of the 3.16 uA. Keeping only the RAM blocks the log uses (or
  persisting the log to flash and turning RAM off) can cut the floor by ~1 uA.
- Full refreshes are about half of page-turn energy at "every 5". Running them every 20 turns or on
  slot change only is a UX decision, not a battery one.
- Validate on the prototype with the PPK2: sleep floor, one page turn, one sync. Replace the
  estimates above with measured charges.
