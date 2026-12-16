//! Renode build: text logs on UARTE0, a loopback "phone" and a flash model.
//!
//! Renode's nRF52840 model has no SAADC or NVMC and only an initial BLE radio model, so this build
//! leaves the SoftDevice Controller out. The rest (buttons, state machine, flash layout and
//! diffing, display driver, refresh policy, sync session) is the same code as on the DK.

use core::cell::RefCell;
use core::fmt::Write;

use embassy_futures::select::{Either, select};
use embassy_nrf::uarte::UarteTx;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Instant, Timer};
use embedded_storage_async::nor_flash::{ErrorType, MultiwriteNorFlash, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash};
use syncmark_core::protocol::{self, Control, MAX_FRAME};
use syncmark_display::{Link, Pairing};

use crate::app::{AppEvent, EVENTS, PAIR_REQUEST, SESSION, SYNC_REQUEST, SharedBookmark};
use crate::storage::{MAP_SIZE, MAP_START, QUEUE_START};

/// Flash for Renode, which models the nRF52840's flash as plain writable memory without the NVMC.
///
/// Bytes are stored inverted, so Renode's zero-filled memory reads as erased flash (0xFF) and an
/// erase writes zeros. Writes AND into the existing bits like real NOR flash.
pub struct SimFlash;

#[derive(Debug)]
pub struct OutOfBounds;

impl NorFlashError for OutOfBounds {
    fn kind(&self) -> NorFlashErrorKind {
        NorFlashErrorKind::OutOfBounds
    }
}

impl SimFlash {
    const START: u32 = QUEUE_START;
    const END: u32 = MAP_START + MAP_SIZE;

    fn check(offset: u32, len: usize) -> Result<*mut u8, OutOfBounds> {
        let end = offset.checked_add(len as u32).ok_or(OutOfBounds)?;
        if offset < Self::START || end > Self::END {
            return Err(OutOfBounds);
        }
        Ok(offset as usize as *mut u8)
    }
}

impl ErrorType for SimFlash {
    type Error = OutOfBounds;
}

impl ReadNorFlash for SimFlash {
    const READ_SIZE: usize = 1;

    async fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), OutOfBounds> {
        let base = Self::check(offset, bytes.len())?;
        for (i, b) in bytes.iter_mut().enumerate() {
            // SAFETY: inside the storage region, which only this driver touches.
            *b = !unsafe { base.add(i).read_volatile() };
        }
        Ok(())
    }

    fn capacity(&self) -> usize {
        Self::END as usize
    }
}

impl NorFlash for SimFlash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = 4096;

    async fn erase(&mut self, from: u32, to: u32) -> Result<(), OutOfBounds> {
        let base = Self::check(from, (to - from) as usize)?;
        for i in 0..(to - from) as usize {
            // SAFETY: as in `read`.
            unsafe { base.add(i).write_volatile(0) };
        }
        Ok(())
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), OutOfBounds> {
        let base = Self::check(offset, bytes.len())?;
        for (i, b) in bytes.iter().enumerate() {
            // SAFETY: as in `read`. Stored inverted: clearing bits of the value sets stored bits.
            unsafe {
                let p = base.add(i);
                p.write_volatile(p.read_volatile() | !*b);
            }
        }
        Ok(())
    }
}

impl MultiwriteNorFlash for SimFlash {}

/// Renode's GPIO model lacks the LATCH / DETECTMODE registers that embassy-nrf's pin wakeups
/// (SENSE + PORT event) rely on, so the simulation polls pins instead. Sim only: on the DK pins
/// wake the CPU without polling.
pub const POLL_MS: u64 = 5;

pub struct PolledInput(pub embassy_nrf::gpio::Input<'static>);

impl embedded_hal::digital::ErrorType for PolledInput {
    type Error = core::convert::Infallible;
}

impl embedded_hal_async::digital::Wait for PolledInput {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
        while self.0.is_low() {
            Timer::after_millis(POLL_MS).await;
        }
        Ok(())
    }

    async fn wait_for_low(&mut self) -> Result<(), Self::Error> {
        while self.0.is_high() {
            Timer::after_millis(POLL_MS).await;
        }
        Ok(())
    }

    async fn wait_for_rising_edge(&mut self) -> Result<(), Self::Error> {
        self.wait_for_low().await?;
        self.wait_for_high().await
    }

    async fn wait_for_falling_edge(&mut self) -> Result<(), Self::Error> {
        self.wait_for_high().await?;
        self.wait_for_low().await
    }

    async fn wait_for_any_edge(&mut self) -> Result<(), Self::Error> {
        if self.0.is_high() { self.wait_for_low().await } else { self.wait_for_high().await }
    }
}

/// Renode's SPI model is the legacy SPI peripheral without EasyDMA (SPIM), so the panel's bus is
/// a sink in the simulation. The SSD1681 command stream itself is tested on the host
/// (`crates/syncmark-display`).
pub struct NullSpi;

impl embedded_hal_async::spi::ErrorType for NullSpi {
    type Error = core::convert::Infallible;
}

impl embedded_hal_async::spi::SpiBus<u8> for NullSpi {
    async fn read(&mut self, words: &mut [u8]) -> Result<(), Self::Error> {
        words.fill(0);
        Ok(())
    }

    async fn write(&mut self, _words: &[u8]) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn transfer(&mut self, read: &mut [u8], _write: &[u8]) -> Result<(), Self::Error> {
        read.fill(0);
        Ok(())
    }

    async fn transfer_in_place(&mut self, _words: &mut [u8]) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Wait until some button's level differs from `pressed` (sim stand-in for pin wakeups).
pub async fn wait_for_button_change(pins: &[embassy_nrf::gpio::Input<'static>; 4], pressed: &[bool; 4]) {
    while pins.iter().zip(pressed).all(|(pin, &down)| pin.is_low() == down) {
        Timer::after_millis(POLL_MS).await;
    }
}

static UART: Mutex<CriticalSectionRawMutex, RefCell<Option<UarteTx<'static>>>> = Mutex::new(RefCell::new(None));

pub fn init_log(uart: UarteTx<'static>) {
    UART.lock(|u| *u.borrow_mut() = Some(uart));
}

/// One log line: `[seconds.millis] LEVEL message`.
pub fn log(level: &str, args: core::fmt::Arguments<'_>) {
    // Room for a full sync frame as hex (see log_frame) plus the prefix.
    let mut line: heapless::String<{ 2 * protocol::MAX_FRAME + 64 }> = heapless::String::new();
    let ms = Instant::now().as_millis();
    let _ = write!(line, "[{:>4}.{:03}] {} ", ms / 1000, ms % 1000, level);
    let _ = line.write_fmt(args);
    let _ = line.push_str("\r\n");
    UART.lock(|u| {
        if let Some(uart) = u.borrow_mut().as_mut() {
            let _ = uart.blocking_write(line.as_bytes());
        }
    });
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    log("PANIC", format_args!("{}", info));
    loop {
        cortex_m::asm::wfe();
    }
}

/// Fake passkey shown by the simulated pairing.
pub const SIM_PASSKEY: u32 = 123_456;

/// Stands in for the BLE link: on a Sync request it "connects", logs every frame as hex and
/// acknowledges all events, as the companion app would.
///
/// The pairing gesture has no radio to pair over: the link shows the pairing screen with a fixed
/// fake passkey ([`SIM_PASSKEY`]) so the screen path runs, then reports a failed pairing.
#[embassy_executor::task]
pub async fn link_task(bookmark: &'static SharedBookmark) {
    loop {
        if let Either::Second(()) = select(SYNC_REQUEST.wait(), PAIR_REQUEST.wait()).await {
            EVENTS.send(AppEvent::Pairing(Some(Pairing::Waiting))).await;
            EVENTS.send(AppEvent::Link(Link::Searching)).await;
            Timer::after_millis(500).await;
            info!("sim link: pairing passkey {}", SIM_PASSKEY);
            EVENTS.send(AppEvent::Pairing(Some(Pairing::Passkey(SIM_PASSKEY)))).await;
            Timer::after_millis(1000).await;
            info!("sim link: no radio, pairing failed");
            EVENTS.send(AppEvent::Link(Link::Off)).await;
            EVENTS.send(AppEvent::Pairing(Some(Pairing::Failed))).await;
            Timer::after_millis(1000).await;
            EVENTS.send(AppEvent::Pairing(None)).await;
            continue;
        }
        EVENTS.send(AppEvent::Link(Link::Searching)).await;
        Timer::after_millis(500).await;
        EVENTS.send(AppEvent::Link(Link::Connected)).await;

        SESSION.reset();
        EVENTS.send(AppEvent::StartSync).await;
        let control = match SESSION.wait().await {
            Some(sync) => {
                let per_frame = protocol::EVENTS_PER_FRAME;
                let mut buf = [0u8; MAX_FRAME];
                for index in 0..sync.frame_count(per_frame) {
                    let bm = bookmark.lock().await;
                    let Some(frame) = sync.frame(&bm, index, per_frame, &mut buf) else { break };
                    log_frame(index, frame);
                }
                Control::Ack { count: sync.status().pending }
            }
            None => Control::SyncFailed,
        };
        Timer::after_millis(200).await;
        info!(
            "sim link: ack {}",
            match control {
                Control::Ack { count } => count,
                Control::SyncFailed => 0,
            }
        );
        EVENTS.send(AppEvent::Control(control)).await;
        EVENTS.send(AppEvent::Link(Link::Off)).await;
    }
}

/// Logs the whole frame as hex, so a captured UART log can be replayed into the companion
/// (see e2e/README.md).
fn log_frame(index: usize, frame: &[u8]) {
    let mut hex: heapless::String<{ 2 * protocol::MAX_FRAME }> = heapless::String::new();
    for b in frame {
        let _ = write!(hex, "{:02x}", b);
    }
    info!("sim link: frame {} ({} bytes) {}", index, frame.len(), hex.as_str());
}
