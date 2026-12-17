//! SyncMark firmware for the nRF52840 DK and the Seeed XIAO ePaper Display Board EN04.
//!
//! Tasks:
//!
//! - `buttons`: the board's buttons to bookmark inputs (debounce, long press, auto-repeat);
//! - `app`: the bookmark state machine, flash persistence and battery readings;
//! - `display`: the SSD1681 e-paper panel;
//! - `ble` (or `sim::link_task` in the Renode build): the sync link to the phone;
//! - EN04 only: `usb` (log lines over USB serial while a cable is plugged in).
//!
//! Everything idles in the executor's WFE between events. The board (pins, flash layout) is a
//! cargo feature, see `board`. Pins: firmware/README.md.
#![no_std]
#![no_main]

#[cfg(all(feature = "ble", feature = "sim"))]
compile_error!("features `ble` and `sim` are mutually exclusive (build the simulation with `cargo build-sim`)");
#[cfg(not(any(feature = "ble", feature = "sim")))]
compile_error!("enable `ble` (the default) or `sim`");
#[cfg(any(
    all(feature = "rtt", feature = "usb"),
    all(feature = "rtt", feature = "sim"),
    all(feature = "usb", feature = "sim"),
    not(any(feature = "rtt", feature = "usb", feature = "sim")),
))]
compile_error!("pick exactly one log output: `rtt` (DK), `usb` (EN04) or `sim` (Renode)");
#[cfg(all(feature = "usb", not(feature = "ble")))]
compile_error!("`usb` needs `ble` (it borrows the crystal from MPSL)");

#[macro_use]
mod log;
#[macro_use]
mod board;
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
#[cfg(not(feature = "rtt"))]
mod textlog;
#[cfg(feature = "usb")]
mod usb;

use embassy_executor::Spawner;
use embassy_nrf::config::{Config, LfclkSource};
use embassy_nrf::gpio::{Input, Level, Output, OutputDrive, Pull};
use embassy_nrf::interrupt::{InterruptExt, Priority};
use embassy_nrf::spim;
#[cfg(feature = "ble")]
use embassy_nrf::spim::Spim;
use embassy_nrf::{bind_interrupts, interrupt, peripherals};
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Timer};
use embedded_hal_bus::spi::ExclusiveDevice;
use static_cell::StaticCell;
use syncmark_core::Bookmark;
use syncmark_display::ssd1681::Ssd1681;
#[cfg(feature = "rtt")]
use {defmt_rtt as _, panic_probe as _};

use crate::app::SharedBookmark;
use crate::storage::{FlashMutex, Storage};

#[cfg(all(feature = "ble", not(feature = "usb")))]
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

// CLOCK_POWER is shared: MPSL's clock events and the POWER peripheral's USB (VBUS) events. Our
// VBUS listener must run before embassy-nrf's handler, which clears the events.
#[cfg(all(feature = "ble", feature = "usb"))]
bind_interrupts!(pub struct Irqs {
    SPI2 => spim::InterruptHandler<peripherals::SPI2>;
    SAADC => embassy_nrf::saadc::InterruptHandler;
    RNG => embassy_nrf::rng::InterruptHandler<peripherals::RNG>;
    EGU0_SWI0 => nrf_sdc::mpsl::LowPrioInterruptHandler;
    CLOCK_POWER => nrf_sdc::mpsl::ClockInterruptHandler, usb::VbusInterruptHandler, embassy_nrf::usb::vbus_detect::InterruptHandler;
    RADIO => nrf_sdc::mpsl::HighPrioInterruptHandler;
    TIMER0 => nrf_sdc::mpsl::HighPrioInterruptHandler;
    RTC0 => nrf_sdc::mpsl::HighPrioInterruptHandler;
    USBD => embassy_nrf::usb::InterruptHandler<peripherals::USBD>;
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

/// The BLE controller `ble.rs` runs TrouBLE on (that file is shared with firmware-esp).
#[cfg(feature = "ble")]
pub type BleController = nrf_sdc::SoftdeviceController<'static>;

/// SoftDevice Controller memory; the builder logs the exact need if this is too small.
#[cfg(feature = "ble")]
const SDC_MEM: usize = 8192;

/// After switching the panel's supply on (EN04): the load switch turns on in about a
/// millisecond; the SSD1681 wants ~10 ms of stable supply before its reset.
const PANEL_POWER_UP_MS: u64 = 10;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let mut config = Config::default();
    // Both boards have a 32.768 kHz crystal: the bookmark clock and BLE timing run from it.
    config.lfclk_source = LfclkSource::ExternalXtal;
    // Priorities 0 and 1 belong to MPSL / the SoftDevice Controller.
    config.gpiote_interrupt_priority = Priority::P2;
    config.time_interrupt_priority = Priority::P2;
    let p = embassy_nrf::init(config);
    interrupt::SPI2.set_priority(Priority::P3);

    #[cfg(feature = "sim")]
    {
        interrupt::UARTE0.set_priority(Priority::P3);
        // P0.06: the DK's VCOM TX. The Renode build only, on either board's pin map.
        let uart = embassy_nrf::uarte::UarteTx::new(p.UARTE0, Irqs, p.P0_06, Default::default());
        textlog::init_uart(uart);
    }
    let reset = reset_reason();
    info!("SyncMark firmware {} on the {} (reset: {})", env!("CARGO_PKG_VERSION"), board::NAME, reset);
    #[cfg(feature = "usb")]
    if let Some(panic) = textlog::take_last_panic() {
        warn!("previous run panicked: {}", panic.as_str());
    }
    info!(
        "flash: image {:x}..{:x}, storage {:x}..{:x}",
        board::LAYOUT.app.start,
        board::LAYOUT.app.end,
        board::LAYOUT.storage().start,
        board::LAYOUT.storage().end
    );
    let pins = board_pins!(p);

    // --- Radio and flash -------------------------------------------------------------------
    #[cfg(feature = "ble")]
    let (flash, controller, mpsl) = {
        use embassy_nrf::rng::Rng;
        use nrf_sdc::mpsl::{self, MultiprotocolServiceLayer};

        interrupt::SAADC.set_priority(Priority::P3);
        let mpsl_p = mpsl::Peripherals::new(p.RTC0, p.TIMER0, p.TEMP, p.PPI_CH19, p.PPI_CH30, p.PPI_CH31);
        let lfclk = mpsl::raw::mpsl_clock_lfclk_cfg_t {
            source: mpsl::raw::MPSL_CLOCK_LF_SRC_XTAL as u8,
            rc_ctiv: 0,
            rc_temp_ctiv: 0,
            accuracy_ppm: board::LFXO_PPM,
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
        (flash, controller, &*mpsl)
    };
    #[cfg(feature = "sim")]
    let flash = sim::SimFlash;

    #[cfg(feature = "usb")]
    {
        interrupt::USBD.set_priority(Priority::P3);
        usb::start(spawner, p.USBD, mpsl);
    }
    #[cfg(all(feature = "ble", not(feature = "usb")))]
    let _ = mpsl;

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
    let panel = pins.panel;
    if let Some(power) = panel.power {
        // Stays on: the panel keeps its image RAM (needed for partial updates) in deep sleep
        // (~1 uA), which a power cut would lose. Kept in a static so the pin is never released
        // (dropping an Output disconnects it, and the board's pull-down would cut the rail).
        static PANEL_POWER: StaticCell<Output<'static>> = StaticCell::new();
        PANEL_POWER.init(Output::new(power, Level::High, OutputDrive::Standard));
        Timer::after_millis(PANEL_POWER_UP_MS).await;
        info!("display: panel supply on");
    }
    #[cfg(feature = "ble")]
    let spim = {
        let mut spi_config = spim::Config::default();
        spi_config.frequency = spim::Frequency::M8;
        Spim::new_txonly(p.SPI2, Irqs, panel.sck, panel.mosi, spi_config)
    };
    #[cfg(feature = "sim")]
    let spim = {
        let _ = (panel.sck, panel.mosi);
        sim::NullSpi
    };
    let cs = Output::new(panel.cs, Level::High, OutputDrive::Standard);
    let spi = unwrap(ExclusiveDevice::new(spim, cs, Delay), "spi device");
    let epd = Ssd1681::new(
        spi,
        Output::new(panel.dc, Level::Low, OutputDrive::Standard),   // DC
        Output::new(panel.rst, Level::High, OutputDrive::Standard), // RST
        busy(Input::new(panel.busy, Pull::None)),                   // BUSY
        Delay,
    );
    spawner.spawn(unwrap(display::task(epd), "spawn display"));

    // --- Buttons, app, link ----------------------------------------------------------------
    let buttons = pins.buttons.map(|pin| Input::new(pin, Pull::Up));
    spawner.spawn(unwrap(buttons::task(buttons), "spawn buttons"));

    #[cfg(feature = "ble")]
    let battery = battery::Battery::new(p.SAADC, pins.battery);
    #[cfg(feature = "sim")]
    let battery = {
        let _ = pins.battery;
        battery::Battery
    };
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

/// Why the chip last reset (POWER.RESETREAS, cleared after reading, as the UF2 bootloader
/// leaves it for the application). A panic on the EN04 shows up as `soft reset`.
fn reset_reason() -> &'static str {
    let power = embassy_nrf::pac::POWER;
    let r = power.resetreas().read();
    power.resetreas().write_value(r); // write 1 to clear
    if r.resetpin() {
        "reset pin"
    } else if r.dog() {
        "watchdog"
    } else if r.sreq() {
        "soft reset"
    } else if r.lockup() {
        "lockup"
    } else if r.off() || r.vbus() {
        "wake from off"
    } else {
        "power on"
    }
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
