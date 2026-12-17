//! The 4-wire SPI interface the Solomon e-paper controllers share (SSD1681, SSD1677): command
//! bytes with DC low, data with DC high, an active-low reset line, and BUSY (high while the
//! controller works). The CPU sleeps while BUSY is high: it is awaited as a pin edge, never
//! polled, and always under a timeout so a missing or unpowered panel cannot hang the caller.

use embassy_futures::select::{Either, select};
use embedded_hal::digital::OutputPin;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::spi::SpiDevice;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Spi(embedded_hal::spi::ErrorKind),
    Pin(embedded_hal::digital::ErrorKind),
    /// BUSY stayed high: panel missing, unpowered or miswired.
    BusyTimeout,
}

/// The panel's lines. `spi` must drive CS.
pub struct EpdBus<SPI, DC, RST, BUSY, D> {
    pub(crate) spi: SPI,
    pub(crate) dc: DC,
    pub(crate) rst: RST,
    pub(crate) busy: BUSY,
    pub(crate) delay: D,
}

impl<SPI, DC, RST, BUSY, D> EpdBus<SPI, DC, RST, BUSY, D>
where
    SPI: SpiDevice,
    DC: OutputPin,
    RST: OutputPin,
    BUSY: Wait,
    D: DelayNs,
{
    pub fn new(spi: SPI, dc: DC, rst: RST, busy: BUSY, delay: D) -> Self {
        Self { spi, dc, rst, busy, delay }
    }

    /// Hardware reset: RST low for `low_ms`, then high for `settle_ms`, then wait for BUSY.
    pub async fn reset(&mut self, low_ms: u32, settle_ms: u32, timeout_ms: u32) -> Result<(), Error> {
        self.rst.set_low().map_err(pin)?;
        self.delay.delay_ms(low_ms).await;
        self.rst.set_high().map_err(pin)?;
        self.delay.delay_ms(settle_ms).await;
        self.wait_idle(timeout_ms).await
    }

    /// One command byte (DC low), then its data (DC high), if any.
    pub async fn command(&mut self, command: u8, data: &[u8]) -> Result<(), Error> {
        self.dc.set_low().map_err(pin)?;
        self.spi.write(&[command]).await.map_err(spi)?;
        if !data.is_empty() {
            self.dc.set_high().map_err(pin)?;
            self.spi.write(data).await.map_err(spi)?;
        }
        Ok(())
    }

    /// Wait until BUSY is low, at most `timeout_ms`.
    pub async fn wait_idle(&mut self, timeout_ms: u32) -> Result<(), Error> {
        match select(self.busy.wait_for_low(), self.delay.delay_ms(timeout_ms)).await {
            Either::First(r) => r.map_err(pin),
            Either::Second(()) => Err(Error::BusyTimeout),
        }
    }

    pub async fn delay_ms(&mut self, ms: u32) {
        self.delay.delay_ms(ms).await;
    }

    /// Give back the bus and pins.
    pub fn release(self) -> (SPI, DC, RST, BUSY, D) {
        (self.spi, self.dc, self.rst, self.busy, self.delay)
    }
}

fn spi<E: embedded_hal::spi::Error>(e: E) -> Error {
    Error::Spi(e.kind())
}

fn pin<E: embedded_hal::digital::Error>(e: E) -> Error {
    Error::Pin(e.kind())
}
