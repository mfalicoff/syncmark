//! Async driver for the SSD1681 e-paper controller (200 x 200, 4-wire SPI).
//!
//! Every update wakes the panel with a hardware reset, writes both RAM banks, runs the
//! waveform and puts the panel back into deep sleep mode 1 (~1 uA). The CPU sleeps while BUSY is
//! high: BUSY is awaited as a pin edge, never polled.
//!
//! - Full refresh: display update sequence `0xF7` (built-in waveform, mode 1, ~2 s, flashes).
//! - Partial refresh: `0xFF` (built-in mode 2, ~0.3 s). Mode 2 compares the new image (RAM
//!   `0x24`) with the previous one (RAM `0x26`), so the caller keeps the previous frame.
//!
//! Command sequence from the GDEY0154D67 / SSD1681 datasheets and Good Display's sample code;
//! it has not run on a panel yet (see `firmware/README.md`).

use embedded_hal::digital::OutputPin;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::spi::SpiDevice;
use syncmark_core::refresh::Refresh;

pub use crate::bus::Error;
use crate::bus::EpdBus;
use crate::{Framebuffer, HEIGHT, Panel, WIDTH};

pub mod cmd {
    pub const DRIVER_OUTPUT: u8 = 0x01;
    pub const DEEP_SLEEP: u8 = 0x10;
    pub const DATA_ENTRY_MODE: u8 = 0x11;
    pub const SW_RESET: u8 = 0x12;
    pub const TEMP_SENSOR: u8 = 0x18;
    pub const MASTER_ACTIVATION: u8 = 0x20;
    pub const UPDATE_CONTROL_2: u8 = 0x22;
    pub const WRITE_RAM_BW: u8 = 0x24;
    pub const WRITE_RAM_RED: u8 = 0x26;
    pub const BORDER_WAVEFORM: u8 = 0x3C;
    pub const RAM_X_RANGE: u8 = 0x44;
    pub const RAM_Y_RANGE: u8 = 0x45;
    pub const RAM_X_COUNTER: u8 = 0x4E;
    pub const RAM_Y_COUNTER: u8 = 0x4F;
}

/// Display update sequences for [`cmd::UPDATE_CONTROL_2`].
pub const SEQUENCE_FULL: u8 = 0xF7;
pub const SEQUENCE_PARTIAL: u8 = 0xFF;
/// Longest a reset or waveform may keep BUSY high before giving up.
pub const BUSY_TIMEOUT_MS: u32 = 5_000;

pub struct Ssd1681<SPI, DC, RST, BUSY, D> {
    bus: EpdBus<SPI, DC, RST, BUSY, D>,
}

impl<SPI, DC, RST, BUSY, D> Ssd1681<SPI, DC, RST, BUSY, D>
where
    SPI: SpiDevice,
    DC: OutputPin,
    RST: OutputPin,
    BUSY: Wait,
    D: DelayNs,
{
    /// `spi` must drive CS; BUSY is active high.
    pub fn new(spi: SPI, dc: DC, rst: RST, busy: BUSY, delay: D) -> Self {
        Self { bus: EpdBus::new(spi, dc, rst, busy, delay) }
    }

    /// Show `new`. For [`Refresh::Partial`], `previous` must be what the panel shows now.
    /// Leaves the panel in deep sleep.
    pub async fn update(&mut self, new: &Framebuffer, previous: &Framebuffer, refresh: Refresh) -> Result<(), Error> {
        self.wake().await?;
        let border = match refresh {
            Refresh::Full => 0x05,
            Refresh::Partial => 0x80,
        };
        self.bus.command(cmd::BORDER_WAVEFORM, &[border]).await?;
        self.write_ram(cmd::WRITE_RAM_BW, new).await?;
        // Mode 2 diffs against the "red" bank; after a full refresh it must hold the same image.
        let base = match refresh {
            Refresh::Full => new,
            Refresh::Partial => previous,
        };
        self.write_ram(cmd::WRITE_RAM_RED, base).await?;
        let sequence = match refresh {
            Refresh::Full => SEQUENCE_FULL,
            Refresh::Partial => SEQUENCE_PARTIAL,
        };
        self.bus.command(cmd::UPDATE_CONTROL_2, &[sequence]).await?;
        self.bus.command(cmd::MASTER_ACTIVATION, &[]).await?;
        self.bus.wait_idle(BUSY_TIMEOUT_MS).await?;
        self.deep_sleep().await
    }

    /// Hardware reset, software reset and the 200 x 200 configuration.
    async fn wake(&mut self) -> Result<(), Error> {
        self.bus.reset(10, 10, BUSY_TIMEOUT_MS).await?;
        self.bus.command(cmd::SW_RESET, &[]).await?;
        self.bus.delay_ms(10).await;
        self.bus.wait_idle(BUSY_TIMEOUT_MS).await?;
        let last_row = (HEIGHT - 1) as u16;
        let [row_lo, row_hi] = last_row.to_le_bytes();
        self.bus.command(cmd::DRIVER_OUTPUT, &[row_lo, row_hi, 0x00]).await?;
        // X increments, then Y: the Framebuffer's row-major layout.
        self.bus.command(cmd::DATA_ENTRY_MODE, &[0x03]).await?;
        self.bus.command(cmd::RAM_X_RANGE, &[0x00, (WIDTH / 8 - 1) as u8]).await?;
        self.bus.command(cmd::RAM_Y_RANGE, &[0x00, 0x00, row_lo, row_hi]).await?;
        // Internal temperature sensor (selects the waveform).
        self.bus.command(cmd::TEMP_SENSOR, &[0x80]).await
    }

    async fn write_ram(&mut self, bank: u8, image: &Framebuffer) -> Result<(), Error> {
        self.bus.command(cmd::RAM_X_COUNTER, &[0x00]).await?;
        self.bus.command(cmd::RAM_Y_COUNTER, &[0x00, 0x00]).await?;
        self.bus.command(bank, image.bytes()).await
    }

    async fn deep_sleep(&mut self) -> Result<(), Error> {
        // Mode 1: keeps RAM, ~1 uA. Only a hardware reset wakes it.
        self.bus.command(cmd::DEEP_SLEEP, &[0x01]).await
    }

    /// Give back the bus and pins.
    pub fn release(self) -> (SPI, DC, RST, BUSY, D) {
        self.bus.release()
    }
}

impl<SPI, DC, RST, BUSY, D> Panel for Ssd1681<SPI, DC, RST, BUSY, D>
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
        Ssd1681::update(self, new, previous, refresh).await
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use embassy_futures::block_on;

    use super::*;
    use crate::testbus::*;

    type TestDriver = Ssd1681<Spi, Dc, Rst, Busy, NoDelay>;

    fn driver(stuck: bool) -> (TestDriver, Shared) {
        let bus = shared();
        (Ssd1681::new(Spi(bus.clone()), Dc(bus.clone()), Rst(bus.clone()), Busy { stuck }, NoDelay), bus)
    }

    #[test]
    fn full_update_writes_new_image_to_both_banks_and_sleeps() {
        let (mut epd, bus) = driver(false);
        let mut new = Framebuffer::white();
        new.0[0] = 0x00;
        let old = Framebuffer::white();
        block_on(epd.update(&new, &old, Refresh::Full)).unwrap();

        let bus = bus.borrow();
        assert_eq!(bus.resets, 1, "woken by a hardware reset");
        let commands: Vec<u8> = commands(&bus.log);
        assert_eq!(commands[0], cmd::SW_RESET);
        assert_eq!(*commands.last().unwrap(), cmd::DEEP_SLEEP);
        assert_eq!(data_of(&bus.log, cmd::DRIVER_OUTPUT), [&std::vec![0xC7, 0x00, 0x00]]);
        assert_eq!(data_of(&bus.log, cmd::RAM_X_RANGE), [&std::vec![0x00, 24]]);
        assert_eq!(data_of(&bus.log, cmd::RAM_Y_RANGE), [&std::vec![0x00, 0x00, 0xC7, 0x00]]);
        assert_eq!(data_of(&bus.log, cmd::WRITE_RAM_BW), [&new.0.to_vec()]);
        assert_eq!(data_of(&bus.log, cmd::WRITE_RAM_RED), [&new.0.to_vec()]);
        assert_eq!(data_of(&bus.log, cmd::UPDATE_CONTROL_2), [&std::vec![SEQUENCE_FULL]]);
        assert_eq!(data_of(&bus.log, cmd::BORDER_WAVEFORM), [&std::vec![0x05]]);
        assert_eq!(data_of(&bus.log, cmd::DEEP_SLEEP), [&std::vec![0x01]]);
        let activate = commands.iter().position(|&c| c == cmd::MASTER_ACTIVATION).unwrap();
        let sequence = commands.iter().position(|&c| c == cmd::UPDATE_CONTROL_2).unwrap();
        assert_eq!(activate, sequence + 1);
    }

    #[test]
    fn partial_update_diffs_against_the_previous_image() {
        let (mut epd, bus) = driver(false);
        let mut new = Framebuffer::white();
        new.0[100] = 0x0f;
        let mut old = Framebuffer::white();
        old.0[200] = 0xf0;
        block_on(epd.update(&new, &old, Refresh::Partial)).unwrap();
        let bus = bus.borrow();
        assert_eq!(data_of(&bus.log, cmd::WRITE_RAM_BW), [&new.0.to_vec()]);
        assert_eq!(data_of(&bus.log, cmd::WRITE_RAM_RED), [&old.0.to_vec()]);
        assert_eq!(data_of(&bus.log, cmd::UPDATE_CONTROL_2), [&std::vec![SEQUENCE_PARTIAL]]);
        assert_eq!(data_of(&bus.log, cmd::BORDER_WAVEFORM), [&std::vec![0x80]]);
    }

    #[test]
    fn stuck_busy_times_out_instead_of_hanging() {
        let (mut epd, _) = driver(true);
        let fb = Framebuffer::white();
        assert_eq!(block_on(epd.update(&fb, &fb, Refresh::Full)), Err(Error::BusyTimeout));
    }

    #[test]
    fn usable_through_the_panel_trait() {
        async fn show<P: Panel>(panel: &mut P, frame: &P::Frame) -> Result<(), P::Error> {
            panel.update(frame, frame, Refresh::Full).await
        }
        let (mut epd, bus) = driver(false);
        block_on(show(&mut epd, &Framebuffer::white())).unwrap();
        assert_eq!(data_of(&bus.borrow().log, cmd::UPDATE_CONTROL_2), [&std::vec![SEQUENCE_FULL]]);
    }
}
