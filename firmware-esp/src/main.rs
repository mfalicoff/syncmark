//! SyncMark firmware for the Xteink X4 e-reader (ESP32-C3), so the bookmark can be tested end
//! to end on hardware the owner already has.
//!
//! Tasks (Embassy on esp-rtos):
//!
//! - `buttons`: the two ADC button ladders (polled) and the power button;
//! - `app`: the bookmark state machine, flash persistence and battery readings (**shared** with
//!   the nRF firmware: `../firmware/src/app.rs`);
//! - `display`: the SSD1677 4.26" panel, in portrait;
//! - `ble`: TrouBLE on the ESP32-C3's BLE controller (esp-radio), the same GATT service, pairing
//!   and sync flow as the nRF boards (**shared**: `../firmware/src/ble.rs`).
//!
//! The nRF firmware's chip-independent modules (`app`, `ble`, `storage`, `clock`, `log`) are
//! compiled into this crate from `../firmware/src` with `#[path]`: they reach the hardware only
//! through names this crate defines the same way (`Flash`, `BleController`, `battery::Battery`,
//! `display::VIEW`, `board::LAYOUT`, `textlog::log`). See README.md.
#![no_std]
#![no_main]

#[macro_use]
#[path = "../../firmware/src/log.rs"]
mod log;
mod analog;
#[path = "../../firmware/src/app.rs"]
mod app;
mod battery;
#[path = "../../firmware/src/ble.rs"]
mod ble;
mod board;
mod buttons;
#[path = "../../firmware/src/clock.rs"]
#[allow(dead_code, reason = "instant_ms serves the nRF button task; this one polls")]
mod clock;
mod display;
mod flash;
mod power;
#[path = "../../firmware/src/storage.rs"]
mod storage;
mod textlog;
#[cfg(feature = "serial-keys")]
mod serialkeys;

use embassy_embedded_hal::adapter::BlockingAsync;
use embassy_executor::Spawner;
use embassy_sync::mutex::Mutex;
use embassy_sync::once_lock::OnceLock;
use embassy_time::Delay;
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_radio::ble::controller::BleConnector;
use esp_storage::FlashStorage;
use static_cell::StaticCell;
use syncmark_core::Bookmark;
use syncmark_display::ssd1677::Ssd1677;
use trouble_host::prelude::ExternalController;
use {esp_alloc as _, esp_backtrace as _};

use crate::analog::{Analog, SharedAnalog};
use crate::app::SharedBookmark;
use crate::flash::FencedFlash;
use crate::storage::{FlashMutex, Storage};

esp_bootloader_esp_idf::esp_app_desc!();

/// The SPI flash as the shared storage code sees it (fenced to SyncMark's region).
pub type Flash = BlockingAsync<FencedFlash>;

/// HCI commands TrouBLE may have in flight to the controller.
const HCI_SLOTS: usize = 20;
/// The BLE controller `ble.rs` runs TrouBLE on.
pub type BleController = ExternalController<BleConnector<'static>, HCI_SLOTS>;

/// The bookmark, for switching off (waits for a save in progress).
pub static BOOKMARK: OnceLock<&'static SharedBookmark> = OnceLock::new();

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    textlog::init_forward();

    // First of all keep the battery switched on (GPIO13 high), as CrossPoint does.
    let latch = Output::new(p.GPIO13, Level::High, OutputConfig::default());
    // The microSD card shares the panel's SPI lines: keep it deselected (GPIO12 high) forever.
    static SD_CS: StaticCell<Output<'static>> = StaticCell::new();
    SD_CS.init(Output::new(p.GPIO12, Level::High, OutputConfig::default()));

    // esp-radio's heap: 64 KiB in RAM the second-stage bootloader used, plus some regular RAM.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 16 * 1024);

    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    info!("SyncMark firmware {} on the {} (reset: {:?})", env!("CARGO_PKG_VERSION"), board::NAME, esp_hal::system::reset_reason());
    // GPIO20 reads high while USB power is present (CrossPoint's `usbDetect`); only logged.
    let usb = Input::new(p.GPIO20, InputConfig::default()).is_high();
    info!("power: USB {}", if usb { "connected" } else { "not connected (battery)" });
    power::init(latch, p.LPWR);
    info!(
        "flash: app0 {:x}..{:x}, storage {:x}..{:x}",
        board::LAYOUT.app.start,
        board::LAYOUT.app.end,
        board::LAYOUT.storage().start,
        board::LAYOUT.storage().end
    );

    // --- Flash ------------------------------------------------------------------------------
    let (fenced, check) = FencedFlash::new(FlashStorage::new(p.FLASH));
    match check {
        Ok(()) => info!("flash: partition table checked, storage enabled"),
        Err(why) => warn!("flash: {}; NOT saving anything (see firmware-esp/README.md)", why),
    }
    static FLASH: StaticCell<FlashMutex<Flash>> = StaticCell::new();
    let flash = FLASH.init(Mutex::new(BlockingAsync::new(fenced)));

    // --- Restore the bookmark ---------------------------------------------------------------
    let mut storage = Storage::new(flash);
    let header = storage.load_header().await;
    let bond = storage.load_bond().await;
    info!("paired phone: {}", if bond.is_some() { "yes" } else { "none" });
    // The bookmark (~48 KiB) is built in its static, not on the stack: building it in this
    // task and moving it overflowed the C3's ~96 KiB stack before `esp_hal::init` returned.
    static SHARED: SharedBookmark = Mutex::new(Bookmark::empty());
    let bookmark: &'static SharedBookmark = &SHARED;
    let _ = BOOKMARK.init(bookmark);
    {
        let mut bm = bookmark.lock().await;
        if let Some(saved) = &header {
            bm.reset_from(saved);
        }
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

    // --- Display ----------------------------------------------------------------------------
    let spi_config = SpiConfig::default().with_frequency(Rate::from_mhz(board::PANEL_SPI_MHZ)).with_mode(Mode::_0);
    let spi = unwrap(Spi::new(p.SPI2, spi_config), "panel spi").with_sck(p.GPIO8).with_mosi(p.GPIO10).into_async();
    let cs = Output::new(p.GPIO21, Level::High, OutputConfig::default());
    let spi = unwrap(ExclusiveDevice::new(spi, cs, Delay), "spi device");
    let epd = Ssd1677::new(
        spi,
        Output::new(p.GPIO4, Level::Low, OutputConfig::default()),  // DC
        Output::new(p.GPIO5, Level::High, OutputConfig::default()), // RST
        Input::new(p.GPIO6, InputConfig::default()),                // BUSY (driven by the panel)
        Delay,
    );
    spawner.spawn(unwrap(display::task(epd), "spawn display"));

    // --- Buttons, battery, app --------------------------------------------------------------
    let analog = Analog::new(p.ADC1, p.GPIO0, p.GPIO1, p.GPIO2);
    static ANALOG: StaticCell<SharedAnalog> = StaticCell::new();
    let analog: &'static SharedAnalog = ANALOG.init(Mutex::new(analog));
    let power_button = Input::new(p.GPIO3, InputConfig::default().with_pull(Pull::Up));
    spawner.spawn(unwrap(buttons::task(analog, power_button), "spawn buttons"));
    spawner.spawn(unwrap(app::task(bookmark, storage, battery::Battery::new(analog)), "spawn app"));
    #[cfg(feature = "serial-keys")]
    spawner.spawn(unwrap(serialkeys::task(), "spawn serial-keys"));

    // --- BLE --------------------------------------------------------------------------------
    let connector = unwrap(BleConnector::new(p.BT, Default::default()), "ble controller");
    let controller: BleController = ExternalController::new(connector);
    spawner.spawn(unwrap(ble::task(controller, device_address(), bookmark, bond), "spawn ble"));
}

/// The chip's factory MAC (eFuse) as a static random address: the same on every boot, so a
/// bonded phone recognises the bookmark. Little-endian, the two top bits set.
fn device_address() -> [u8; 6] {
    let mac = esp_hal::efuse::base_mac_address();
    let mut addr = [0u8; 6];
    for (i, b) in mac.as_bytes().iter().rev().enumerate().take(6) {
        addr[i] = *b;
    }
    addr[5] |= 0xC0;
    addr
}

/// Startup errors are fatal: log what failed, then panic (esp-backtrace prints it on USB serial).
fn unwrap<T, E>(result: Result<T, E>, what: &'static str) -> T {
    match result {
        Ok(value) => value,
        Err(_) => {
            warn!("startup failed: {}", what);
            panic!("startup failed")
        }
    }
}
