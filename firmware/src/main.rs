//! SyncMark firmware for the nRF52840 DK prototype.
//!
//! Tasks:
//!
//! - `buttons`: DK buttons 1-4 to bookmark inputs (debounce, long press, auto-repeat);
//! - `app`: the bookmark state machine, flash persistence and battery readings;
//! - `display`: the SSD1681 e-paper panel;
//! - `ble` (or `sim::link_task` in the Renode build): the sync link to the phone.
//!
//! Everything idles in the executor's WFE between events. Pins: firmware/README.md.
#![no_std]
#![no_main]

#[cfg(all(feature = "ble", feature = "sim"))]
compile_error!("features `ble` and `sim` are mutually exclusive (build the simulation with --no-default-features --features sim)");
#[cfg(not(any(feature = "ble", feature = "sim")))]
compile_error!("enable `ble` (the default) or `sim`");

#[macro_use]
mod log;
mod app;
mod battery;
#[cfg(feature = "ble")]
mod ble;
mod buttons;
mod clock;
mod display;
#[cfg(feature = "sim")]
mod sim;
mod storage;

use embassy_executor::Spawner;
use embassy_nrf::config::{Config, LfclkSource};
use embassy_nrf::gpio::{Input, Level, Output, OutputDrive, Pull};
use embassy_nrf::interrupt::{InterruptExt, Priority};
use embassy_nrf::spim;
#[cfg(feature = "ble")]
use embassy_nrf::spim::Spim;
use embassy_nrf::{bind_interrupts, interrupt, peripherals};
use embassy_sync::mutex::Mutex;
use embassy_time::Delay;
use embedded_hal_bus::spi::ExclusiveDevice;
use static_cell::StaticCell;
use syncmark_core::Bookmark;
use syncmark_display::ssd1681::Ssd1681;
#[cfg(feature = "rtt")]
use {defmt_rtt as _, panic_probe as _};

use crate::app::SharedBookmark;
use crate::storage::{FlashMutex, Storage};

#[cfg(feature = "ble")]
bind_interrupts!(pub struct Irqs {
    SPI2 => spim::InterruptHandler<peripherals::SPI2>;
    SAADC => embassy_nrf::saadc::InterruptHandler;
    RNG => embassy_nrf::rng::InterruptHandler<peripherals::RNG>;
    EGU0_SWI0 => nrf_sdc::mpsl::LowPrioInterruptHandler;
    CLOCK_POWER => nrf_sdc::mpsl::ClockInterruptHandler;
    RADIO => nrf_sdc::mpsl::HighPrioInterruptHandler;
    TIMER0 => nrf_sdc::mpsl::HighPrioInterruptHandler;
    RTC0 => nrf_sdc::mpsl::HighPrioInterruptHandler;
});

#[cfg(feature = "sim")]
bind_interrupts!(pub struct Irqs {
    SPI2 => spim::InterruptHandler<peripherals::SPI2>;
    UARTE0 => embassy_nrf::uarte::InterruptHandler<peripherals::UARTE0>;
});

/// Internal flash, as the storage sees it.
#[cfg(feature = "ble")]
pub type Flash = nrf_sdc::mpsl::Flash<'static>;
#[cfg(feature = "sim")]
pub type Flash = sim::SimFlash;

/// SoftDevice Controller memory; the builder logs the exact need if this is too small.
#[cfg(feature = "ble")]
const SDC_MEM: usize = 8192;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let mut config = Config::default();
    // The DK has a 32.768 kHz crystal: the bookmark clock and BLE timing run from it.
    config.lfclk_source = LfclkSource::ExternalXtal;
    // Priorities 0 and 1 belong to MPSL / the SoftDevice Controller.
    config.gpiote_interrupt_priority = Priority::P2;
    config.time_interrupt_priority = Priority::P2;
    let p = embassy_nrf::init(config);
    interrupt::SPI2.set_priority(Priority::P3);

    #[cfg(feature = "sim")]
    {
        interrupt::UARTE0.set_priority(Priority::P3);
        let uart = embassy_nrf::uarte::UarteTx::new(p.UARTE0, Irqs, p.P0_06, Default::default());
        sim::init_log(uart);
    }
    info!("SyncMark firmware {}", env!("CARGO_PKG_VERSION"));

    // --- Radio and flash -------------------------------------------------------------------
    #[cfg(feature = "ble")]
    let (flash, controller) = {
        use embassy_nrf::rng::Rng;
        use nrf_sdc::mpsl::{self, MultiprotocolServiceLayer};

        interrupt::SAADC.set_priority(Priority::P3);
        let mpsl_p = mpsl::Peripherals::new(p.RTC0, p.TIMER0, p.TEMP, p.PPI_CH19, p.PPI_CH30, p.PPI_CH31);
        let lfclk = mpsl::raw::mpsl_clock_lfclk_cfg_t {
            source: mpsl::raw::MPSL_CLOCK_LF_SRC_XTAL as u8,
            rc_ctiv: 0,
            rc_temp_ctiv: 0,
            // The DK's crystal is 20 ppm (requirement F9 asks for <= 23 ppm).
            accuracy_ppm: 20,
            skip_wait_lfclk_started: mpsl::raw::MPSL_DEFAULT_SKIP_WAIT_LFCLK_STARTED != 0,
        };
        static MPSL: StaticCell<MultiprotocolServiceLayer> = StaticCell::new();
        let mpsl = MPSL.init(unwrap(MultiprotocolServiceLayer::new(mpsl_p, Irqs, lfclk), "mpsl"));
        spawner.spawn(unwrap(mpsl_task(mpsl), "spawn mpsl"));

        let flash = mpsl::Flash::take(mpsl, p.NVMC);

        let sdc_p = nrf_sdc::Peripherals::new(
            p.PPI_CH17, p.PPI_CH18, p.PPI_CH20, p.PPI_CH21, p.PPI_CH22, p.PPI_CH23, p.PPI_CH24, p.PPI_CH25, p.PPI_CH26, p.PPI_CH27,
            p.PPI_CH28, p.PPI_CH29,
        );
        static RNG: StaticCell<Rng<'static, embassy_nrf::mode::Async>> = StaticCell::new();
        let rng = RNG.init(Rng::new(p.RNG, Irqs));
        static MEM: StaticCell<nrf_sdc::Mem<SDC_MEM>> = StaticCell::new();
        let mem = MEM.init(nrf_sdc::Mem::new());
        use trouble_host::prelude::{DefaultPacketPool, PacketPool};
        let mtu = DefaultPacketPool::MTU as u16;
        let controller = unwrap(
            nrf_sdc::Builder::new()
                .map(|b| b.support_adv().support_peripheral())
                .and_then(|b| b.peripheral_count(1))
                .and_then(|b| b.buffer_cfg(mtu, mtu, 3, 3))
                .and_then(|b| b.build(sdc_p, rng, mpsl, mem)),
            "softdevice controller",
        );
        (flash, controller)
    };
    #[cfg(feature = "sim")]
    let flash = sim::SimFlash;

    static FLASH: StaticCell<FlashMutex<Flash>> = StaticCell::new();
    let flash = FLASH.init(Mutex::new(flash));

    // --- Restore the bookmark --------------------------------------------------------------
    let mut storage = Storage::new(flash);
    let header = storage.load_header().await;
    let bond = storage.load_bond().await;
    info!("paired phone: {}", if bond.is_some() { "yes" } else { "none" });
    #[cfg(feature = "sim")]
    let _ = bond;
    static BOOKMARK: StaticCell<SharedBookmark> = StaticCell::new();
    let bookmark: &'static SharedBookmark = BOOKMARK.init_with(|| {
        Mutex::new(match &header {
            Some(saved) => Bookmark::after_reset(saved),
            None => Bookmark::new(0),
        })
    });
    {
        let mut bm = bookmark.lock().await;
        let events = storage.load_events(&mut bm).await;
        clock::set_floor(bm.clock_floor());
        let screen = bm.screen();
        info!(
            "restored: {} (page {} slot {}, {} events, clock from {} s)",
            if header.is_some() { "saved state" } else { "fresh start" },
            screen.page,
            screen.slot + 1,
            events,
            bm.clock_floor()
        );
    }

    // --- Display ---------------------------------------------------------------------------
    #[cfg(feature = "ble")]
    let spim = {
        let mut spi_config = spim::Config::default();
        spi_config.frequency = spim::Frequency::M8;
        Spim::new_txonly(p.SPI2, Irqs, p.P1_15, p.P1_13, spi_config)
    };
    #[cfg(feature = "sim")]
    let spim = sim::NullSpi;
    let cs = Output::new(p.P1_12, Level::High, OutputDrive::Standard);
    let spi = unwrap(ExclusiveDevice::new(spim, cs, Delay), "spi device");
    let epd = Ssd1681::new(
        spi,
        Output::new(p.P1_11, Level::Low, OutputDrive::Standard),  // DC
        Output::new(p.P1_10, Level::High, OutputDrive::Standard), // RST
        busy(Input::new(p.P1_14, Pull::None)),                    // BUSY
        Delay,
    );
    spawner.spawn(unwrap(display::task(epd), "spawn display"));

    // --- Buttons, app, link ----------------------------------------------------------------
    let buttons = [
        Input::new(p.P0_11, Pull::Up), // Button 1: Up
        Input::new(p.P0_12, Pull::Up), // Button 2: Down
        Input::new(p.P0_24, Pull::Up), // Button 3: Sync (hold 1 s: next slot)
        Input::new(p.P0_25, Pull::Up), // Button 4: next slot (DK only)
    ];
    spawner.spawn(unwrap(buttons::task(buttons), "spawn buttons"));

    #[cfg(feature = "ble")]
    let battery = battery::Battery::new(p.SAADC);
    #[cfg(feature = "sim")]
    let battery = battery::Battery;
    spawner.spawn(unwrap(app::task(bookmark, storage, battery), "spawn app"));

    #[cfg(feature = "ble")]
    spawner.spawn(unwrap(ble::task(controller, device_address(), bookmark, bond), "spawn ble"));
    #[cfg(feature = "sim")]
    spawner.spawn(unwrap(sim::link_task(bookmark), "spawn link"));
}

#[cfg(feature = "ble")]
#[embassy_executor::task]
async fn mpsl_task(mpsl: &'static nrf_sdc::mpsl::MultiprotocolServiceLayer<'static>) -> ! {
    mpsl.run().await
}

#[cfg(feature = "ble")]
fn busy(pin: Input<'static>) -> display::Busy {
    pin
}

#[cfg(feature = "sim")]
fn busy(pin: Input<'static>) -> display::Busy {
    sim::PolledInput(pin)
}

/// The chip's factory random address (FICR), as a static random address: the same on every
/// boot, so a bonded phone recognises the bookmark (no resolvable private addresses yet).
#[cfg(feature = "ble")]
fn device_address() -> [u8; 6] {
    let ficr = embassy_nrf::pac::FICR;
    let lo = ficr.deviceaddr(0).read().to_le_bytes();
    let hi = ficr.deviceaddr(1).read().to_le_bytes();
    // The two top bits of a static random address are 1.
    [lo[0], lo[1], lo[2], lo[3], hi[0], hi[1] | 0xC0]
}

/// Startup errors are fatal: log what failed, then panic.
fn unwrap<T, E>(result: Result<T, E>, what: &'static str) -> T {
    match result {
        Ok(value) => value,
        Err(_) => {
            warn!("startup failed: {}", what);
            panic!("startup failed")
        }
    }
}
