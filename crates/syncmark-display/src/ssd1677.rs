//! Async driver for the SSD1677 e-paper controller driving the Good Display GDEQ0426T82
//! (4.26", 800 x 480, black / white) as fitted to the Xteink X4.
//!
//! Like the SSD1681 driver, every update wakes the panel with a hardware reset, configures it,
//! writes both RAM banks, runs the waveform and puts the controller into deep sleep mode 1.
//! Both banks are rewritten on every update, so nothing relies on RAM surviving the sleep.
//!
//! **Sources** (no datasheet was used; every byte below comes from drivers that run on this
//! panel, and where they disagree the choice is named):
//!
//! - GxEPD2 `GxEPD2_426_GDEQ0426T82` (derived from Good Display's demo code), **GX**;
//! - CrossPoint Reader's current panel driver (FreeInk SDK `Ssd1677Driver`, X4 profile), **FI**;
//! - the older CrossPoint / open-x4 community SDK `EInkDisplay`, **CS**;
//! - CircuitPython's `xteink_x4` board definition, **CPY**.
//!
//! | Step | Bytes | Agreement |
//! |---|---|---|
//! | reset | RST low 10 ms, high 10 ms | FI (CS: 2 ms low, 20 ms settle) |
//! | software reset | `12`, 10 ms, wait BUSY | all |
//! | temperature sensor | `18 80` (internal) | all |
//! | booster soft start | `0C AE C7 C3 C0 80` | GX, FI (CS, CPY: last byte `40`) |
//! | driver output | `01 DF 01 02` (480 gates, SM = 1) | all |
//! | border | `3C 01` full; `3C C0` partial | full: GX, CPY, CS; partial: FI (HiZ border, no flashing) |
//! | data entry | `11 01`: X increments, **Y decrements** | all ("gates are reversed on this display") |
//! | RAM window | `44 00 00 1F 03`, `45 DF 01 00 00` (X 0..799 in pixels, Y 479..0) | all |
//! | RAM cursor | `4E 00 00`, `4F DF 01` | all |
//! | full refresh | `21 40 00`, `22 F7`, `20`, wait (~1.6 s) | GX, CPY (FI: `21 40` one byte) |
//! | partial refresh | `21 00 00`, `22 FC`, `20`, wait (~0.5 s), then power off `22 83`, `20`, wait | GX (CS: `1C`/`DC`) |
//! | deep sleep | `10 01` (mode 1) | GX, CPY, CS (FI: `10 03`) |
//!
//! Because the window runs Y from 479 down to 0, the first row sent lands on the top of the
//! panel: the [`Framebuffer`] is written as is, row 0 first (the RAM layout CrossPoint uses, so
//! its portrait mapping holds; see [`crate::screen426`]).
//!
//! **Unverified** (nothing has run on a panel): the whole sequence, that `0xFC` + `0x26` holding
//! the previous image gives a clean differential update with the OTP waveform, the border
//! choices, and the timings. FreeInk also reports that newer X4-family batches may carry an
//! UltraChip UC8179 controller instead of the SSD1677; this driver would not work on those.

use embedded_hal::digital::OutputPin;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::spi::SpiDevice;
use syncmark_core::refresh::Refresh;

pub use crate::bus::Error;
use crate::bus::EpdBus;
use crate::Panel;
use crate::screen426::{Framebuffer, NATIVE_HEIGHT, NATIVE_WIDTH};

pub mod cmd {
    pub const DRIVER_OUTPUT: u8 = 0x01;
    pub const BOOSTER_SOFT_START: u8 = 0x0C;
    pub const DEEP_SLEEP: u8 = 0x10;
    pub const DATA_ENTRY_MODE: u8 = 0x11;
    pub const SW_RESET: u8 = 0x12;
    pub const TEMP_SENSOR: u8 = 0x18;
    pub const MASTER_ACTIVATION: u8 = 0x20;
    pub const UPDATE_CONTROL_1: u8 = 0x21;
    pub const UPDATE_CONTROL_2: u8 = 0x22;
    pub const WRITE_RAM_BW: u8 = 0x24;
    pub const WRITE_RAM_RED: u8 = 0x26;
    pub const BORDER_WAVEFORM: u8 = 0x3C;
    pub const RAM_X_RANGE: u8 = 0x44;
    pub const RAM_Y_RANGE: u8 = 0x45;
    pub const RAM_X_COUNTER: u8 = 0x4E;
    pub const RAM_Y_COUNTER: u8 = 0x4F;
}

/// Booster soft start (GX and FI; FI calls it the stock X4 value).
pub const BOOSTER: [u8; 5] = [0xAE, 0xC7, 0xC3, 0xC0, 0x80];
/// Display update control 2: full refresh with the OTP waveform, then analog and clock off.
pub const SEQUENCE_FULL: u8 = 0xF7;
/// Display update control 2: differential (mode 2) refresh; leaves the analog circuits on.
pub const SEQUENCE_PARTIAL: u8 = 0xFC;
/// Display update control 2: analog off, clock off (GX `_PowerOff`, CPY stop sequence).
pub const SEQUENCE_POWER_OFF: u8 = 0x83;
/// Update control 1, full refresh: RED RAM bypassed as 0 (the new image alone decides).
pub const CONTROL_1_FULL: [u8; 2] = [0x40, 0x00];
/// Update control 1, partial refresh: normal RAM content (RED holds the previous image).
pub const CONTROL_1_PARTIAL: [u8; 2] = [0x00, 0x00];
pub const BORDER_FULL: u8 = 0x01;
pub const BORDER_PARTIAL: u8 = 0xC0;
/// Longest a reset or waveform may keep BUSY high (a full refresh takes ~1.6-1.8 s at room
/// temperature, longer in the cold).
pub const BUSY_TIMEOUT_MS: u32 = 10_000;

pub struct Ssd1677<SPI, DC, RST, BUSY, D> {
    bus: EpdBus<SPI, DC, RST, BUSY, D>,
}

impl<SPI, DC, RST, BUSY, D> Ssd1677<SPI, DC, RST, BUSY, D>
where
    SPI: SpiDevice,
    DC: OutputPin,
    RST: OutputPin,
    BUSY: Wait,
    D: DelayNs,
{
    /// `spi` must drive CS (SPI mode 0, MSB first); BUSY is active high.
    pub fn new(spi: SPI, dc: DC, rst: RST, busy: BUSY, delay: D) -> Self {
        Self { bus: EpdBus::new(spi, dc, rst, busy, delay) }
    }

    /// Show `new`. For [`Refresh::Partial`], `previous` must be what the panel shows now.
    /// Leaves the controller in deep sleep.
    pub async fn update(&mut self, new: &Framebuffer, previous: &Framebuffer, refresh: Refresh) -> Result<(), Error> {
        self.wake().await?;
        let border = match refresh {
            Refresh::Full => BORDER_FULL,
            Refresh::Partial => BORDER_PARTIAL,
        };
        self.bus.command(cmd::BORDER_WAVEFORM, &[border]).await?;
        self.write_ram(cmd::WRITE_RAM_BW, new).await?;
        // The differential waveform compares BW (new) with RED (what is on the glass); after a
        // full refresh RED must hold the same image so the next partial starts from it.
        let base = match refresh {
            Refresh::Full => new,
            Refresh::Partial => previous,
        };
        self.write_ram(cmd::WRITE_RAM_RED, base).await?;
        match refresh {
            Refresh::Full => {
                self.bus.command(cmd::UPDATE_CONTROL_1, &CONTROL_1_FULL).await?;
                self.activate(SEQUENCE_FULL).await?;
            }
            Refresh::Partial => {
                self.bus.command(cmd::UPDATE_CONTROL_1, &CONTROL_1_PARTIAL).await?;
                self.activate(SEQUENCE_PARTIAL).await?;
                // 0xFC leaves the booster running; switch it off before sleeping.
                self.activate(SEQUENCE_POWER_OFF).await?;
            }
        }
        // Mode 1. Only a hardware reset wakes it, which every update starts with.
        self.bus.command(cmd::DEEP_SLEEP, &[0x01]).await
    }

    /// Hardware reset, software reset and the 800 x 480 configuration.
    async fn wake(&mut self) -> Result<(), Error> {
        self.bus.reset(10, 10, BUSY_TIMEOUT_MS).await?;
        self.bus.command(cmd::SW_RESET, &[]).await?;
        self.bus.delay_ms(10).await;
        self.bus.wait_idle(BUSY_TIMEOUT_MS).await?;
        self.bus.command(cmd::TEMP_SENSOR, &[0x80]).await?;
        self.bus.command(cmd::BOOSTER_SOFT_START, &BOOSTER).await?;
        let [rows_lo, rows_hi] = ((NATIVE_HEIGHT - 1) as u16).to_le_bytes();
        self.bus.command(cmd::DRIVER_OUTPUT, &[rows_lo, rows_hi, 0x02]).await?;
        self.bus.command(cmd::DATA_ENTRY_MODE, &[0x01]).await?;
        let [x_end_lo, x_end_hi] = ((NATIVE_WIDTH - 1) as u16).to_le_bytes();
        self.bus.command(cmd::RAM_X_RANGE, &[0x00, 0x00, x_end_lo, x_end_hi]).await?;
        self.bus.command(cmd::RAM_Y_RANGE, &[rows_lo, rows_hi, 0x00, 0x00]).await
    }

    async fn write_ram(&mut self, bank: u8, image: &Framebuffer) -> Result<(), Error> {
        let [rows_lo, rows_hi] = ((NATIVE_HEIGHT - 1) as u16).to_le_bytes();
        self.bus.command(cmd::RAM_X_COUNTER, &[0x00, 0x00]).await?;
        self.bus.command(cmd::RAM_Y_COUNTER, &[rows_lo, rows_hi]).await?;
        self.bus.command(bank, image.bytes()).await
    }

    async fn activate(&mut self, sequence: u8) -> Result<(), Error> {
        self.bus.command(cmd::UPDATE_CONTROL_2, &[sequence]).await?;
        self.bus.command(cmd::MASTER_ACTIVATION, &[]).await?;
        self.bus.wait_idle(BUSY_TIMEOUT_MS).await
    }

    /// Give back the bus and pins.
    pub fn release(self) -> (SPI, DC, RST, BUSY, D) {
        self.bus.release()
    }
}

impl<SPI, DC, RST, BUSY, D> Panel for Ssd1677<SPI, DC, RST, BUSY, D>
where
    SPI: SpiDevice,
    DC: OutputPin,
    RST: OutputPin,
    BUSY: Wait,
    D: DelayNs,
{
    type Frame = Framebuffer;
    type Error = Error;

    async fn update(&mut self, new: &Framebuffer, previous: &Framebuffer, refresh: Refresh) -> Result<(), Error> {
        Ssd1677::update(self, new, previous, refresh).await
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec;
    use std::vec::Vec;

    use embassy_futures::block_on;

    use super::*;
    use crate::testbus::*;

    type TestDriver = Ssd1677<Spi, Dc, Rst, Busy, NoDelay>;

    fn driver(stuck: bool) -> (TestDriver, Shared) {
        let bus = shared();
        (Ssd1677::new(Spi(bus.clone()), Dc(bus.clone()), Rst(bus.clone()), Busy { stuck }, NoDelay), bus)
    }

    fn frames() -> (Framebuffer, Framebuffer) {
        let mut new = Framebuffer::white();
        new.0[0] = 0x00;
        new.0[47_999] = 0x0f;
        let mut old = Framebuffer::white();
        old.0[100] = 0xf0;
        (new, old)
    }

    /// The configuration every update starts with, in order.
    fn expected_wake() -> Vec<(u8, Vec<u8>)> {
        vec![
            (cmd::SW_RESET, vec![]),
            (cmd::TEMP_SENSOR, vec![0x80]),
            (cmd::BOOSTER_SOFT_START, vec![0xAE, 0xC7, 0xC3, 0xC0, 0x80]),
            (cmd::DRIVER_OUTPUT, vec![0xDF, 0x01, 0x02]),
            (cmd::DATA_ENTRY_MODE, vec![0x01]),
            (cmd::RAM_X_RANGE, vec![0x00, 0x00, 0x1F, 0x03]),
            (cmd::RAM_Y_RANGE, vec![0xDF, 0x01, 0x00, 0x00]),
        ]
    }

    #[test]
    fn full_update_command_stream() {
        let (mut epd, bus) = driver(false);
        let (new, old) = frames();
        block_on(epd.update(&new, &old, Refresh::Full)).unwrap();
        let bus = bus.borrow();
        assert_eq!(bus.resets, 1, "woken by a hardware reset");

        let mut expected = expected_wake();
        expected.extend([
            (cmd::BORDER_WAVEFORM, vec![0x01]),
            (cmd::RAM_X_COUNTER, vec![0x00, 0x00]),
            (cmd::RAM_Y_COUNTER, vec![0xDF, 0x01]),
            (cmd::WRITE_RAM_BW, new.0.to_vec()),
            (cmd::RAM_X_COUNTER, vec![0x00, 0x00]),
            (cmd::RAM_Y_COUNTER, vec![0xDF, 0x01]),
            (cmd::WRITE_RAM_RED, new.0.to_vec()),
            (cmd::UPDATE_CONTROL_1, vec![0x40, 0x00]),
            (cmd::UPDATE_CONTROL_2, vec![0xF7]),
            (cmd::MASTER_ACTIVATION, vec![]),
            (cmd::DEEP_SLEEP, vec![0x01]),
        ]);
        assert_eq!(commands(&bus.log), commands(&expected));
        assert!(bus.log == expected, "same commands, different data");
    }

    #[test]
    fn partial_update_diffs_against_the_previous_image_and_powers_off() {
        let (mut epd, bus) = driver(false);
        let (new, old) = frames();
        block_on(epd.update(&new, &old, Refresh::Partial)).unwrap();
        let bus = bus.borrow();
        assert_eq!(data_of(&bus.log, cmd::WRITE_RAM_BW), [&new.0.to_vec()]);
        assert_eq!(data_of(&bus.log, cmd::WRITE_RAM_RED), [&old.0.to_vec()]);
        assert_eq!(data_of(&bus.log, cmd::BORDER_WAVEFORM), [&vec![0xC0]]);
        assert_eq!(data_of(&bus.log, cmd::UPDATE_CONTROL_1), [&vec![0x00, 0x00]]);
        assert_eq!(data_of(&bus.log, cmd::UPDATE_CONTROL_2), [&vec![0xFC], &vec![0x83]]);
        let tail: Vec<u8> = commands(&bus.log).into_iter().rev().take(5).collect();
        assert_eq!(
            tail,
            [cmd::DEEP_SLEEP, cmd::MASTER_ACTIVATION, cmd::UPDATE_CONTROL_2, cmd::MASTER_ACTIVATION, cmd::UPDATE_CONTROL_2],
            "refresh, power off, then sleep"
        );
    }

    #[test]
    fn whole_frame_goes_out_in_each_bank() {
        let (mut epd, bus) = driver(false);
        let (new, old) = frames();
        block_on(epd.update(&new, &old, Refresh::Partial)).unwrap();
        for bank in [cmd::WRITE_RAM_BW, cmd::WRITE_RAM_RED] {
            assert_eq!(data_of(&bus.borrow().log, bank)[0].len(), 48_000);
        }
    }

    #[test]
    fn stuck_busy_times_out_instead_of_hanging() {
        let (mut epd, _) = driver(true);
        let fb = Framebuffer::white();
        assert_eq!(block_on(epd.update(&fb, &fb, Refresh::Full)), Err(Error::BusyTimeout));
    }
}
