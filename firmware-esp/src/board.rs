//! The Xteink X4: pins, flash layout and the facts the rest of the firmware relies on.
//!
//! Pin map cross-checked between Adafruit's "CircuitPython on the Xteink X4 eReader" pinout
//! page, CircuitPython's `ports/espressif/boards/xteink_x4`, CrossPoint Reader (its FreeInk SDK
//! board profile `XTEINK_X4`) and a community reverse-engineered schematic; disagreements and
//! unverified items are in firmware-esp/README.md.
//!
//! | Signal | GPIO | Notes |
//! |---|---|---|
//! | Panel SCLK / MOSI | 8 / 10 | shared with the microSD card; GPIO8 is a strapping pin (driven only after boot) |
//! | Panel CS | 21 | also U0TXD: the ROM prints its boot banner on it (harmless, no clock) |
//! | Panel DC / RST / BUSY | 4 / 5 / 6 | BUSY high while the controller works |
//! | microSD CS | 12 | **held high** so the card ignores panel traffic (SPIHD: needs DIO flash mode) |
//! | microSD MISO | 7 | not used |
//! | Buttons, ladder 1 (Back, Confirm, Left, Right) | 1 | ADC1 channel 1 |
//! | Buttons, ladder 2 (Side Up, Side Down) | 2 | ADC1 channel 2; strapping pin, idles high through the ladder |
//! | Power button | 3 | active low, internal pull-up; deep-sleep wake source |
//! | Battery | 0 | ADC1 channel 0, 10k / 10k divider (x2) |
//! | USB present | 20 | high while USB power is connected (CrossPoint `usbDetect`) |
//! | Battery power latch | 13 | high keeps the battery switched on; low cuts it (SPIWP: DIO flash mode) |
//! | USB D- / D+ | 18 / 19 | USB-Serial-JTAG: **never touched** by this firmware |
//! | GPIO9 (BOOT strap) | 9 | not connected on the X4 (internal pull-up: always boots from flash) |

use syncmark_core::layout::{self, FlashLayout};

pub const NAME: &str = "Xteink X4";

/// Partition table as stock / CrossPoint; SyncMark in `app0`, storage in `spiffs`.
pub const LAYOUT: FlashLayout = layout::X4;

/// The storage must never overlap the image slot or the bootloader / partition table.
const _: () = match LAYOUT.check() {
    Ok(()) => (),
    Err(why) => panic!("{}", why),
};

/// Display SPI clock. Sources disagree (GxEPD2 10 MHz, CircuitPython and the community SDK
/// 40 MHz, current CrossPoint 16 MHz by default); 16 MHz is what the most-used X4 firmware runs.
pub const PANEL_SPI_MHZ: u32 = 16;

/// Battery voltage over pin voltage (10k / 10k divider).
pub const BATTERY_DIVIDER: u32 = 2;
