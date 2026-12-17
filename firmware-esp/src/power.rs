//! The X4's battery power latch (GPIO13) and switching off.
//!
//! On the X4 the battery reaches the regulator through a P-FET (AO3401A) switched by an N-FET
//! (CJ3400) whose gate is driven, through two diodes, by GPIO13 **or** USB power (community
//! schematic; CrossPoint / FreeInk drive GPIO13 high first thing at boot, "hold power rails", and
//! low to power off: "Driving it LOW is the battery power-off"). FreeInk notes that most units
//! also self-latch while the power button is held, but at least one hardware revision needs the
//! pin driven, so this firmware drives it high from the first lines of `main` and never lets go.
//!
//! **Off** (power button held 2 s): draw the sleep screen (`screen426::render_sleep`: book,
//! page, what is left to sync, how to wake), wait for any flash write to finish, wait for the
//! button to be released, then drive GPIO13 low.
//!
//! - On battery that removes the supply: the chip stops, the e-paper keeps showing the page.
//!   Pressing the power button powers the board again (the button bridges the battery to the
//!   rail): a cold boot, which restores the saved state.
//! - On USB power the chip keeps running (the diode-OR keeps the rail up), so it goes into deep
//!   sleep with the power button (GPIO3, an RTC pad, low = pressed) as the only wake source. USB
//!   serial disappears while it sleeps; press the power button to wake it.
//!
//! **Unverified**: the latch circuit (from a community schematic and CrossPoint's code, not
//! measured), and esp-hal's deep-sleep GPIO wake on this board.

use core::cell::RefCell;

use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::gpio::{Event, Input, Output, WakeupConfig};
use esp_hal::peripherals::LPWR;
use esp_hal::rtc_cntl::sleep::{LowPower, RtcSleepConfig};

use crate::{BOOKMARK, display};

static LATCH: BlockingMutex<CriticalSectionRawMutex, RefCell<Option<Output<'static>>>> = BlockingMutex::new(RefCell::new(None));
static LOW_POWER: BlockingMutex<CriticalSectionRawMutex, RefCell<Option<LPWR<'static>>>> = BlockingMutex::new(RefCell::new(None));

/// Keep the latch (already driven high) and the low-power peripheral for [`off`].
pub fn init(latch: Output<'static>, lpwr: LPWR<'static>) {
    LATCH.lock(|l| *l.borrow_mut() = Some(latch));
    LOW_POWER.lock(|l| *l.borrow_mut() = Some(lpwr));
}

/// Switch the bookmark off. Returns only if there was nothing to switch off with.
pub async fn off(power_button: &mut Input<'static>) {
    info!("power: switching off (release the power button)");
    // The sleep screen first; after it the display task draws nothing more.
    display::SLEEP.signal(());
    if with_timeout(Duration::from_secs(25), display::ASLEEP.wait()).await.is_err() {
        warn!("power: no sleep screen");
    }
    // No refresh half-done, no flash write cut in the middle: the app saves while it holds the
    // bookmark, the display task updates while it holds the panel.
    let _panel = display::PANEL.lock().await;
    let _bookmark = match BOOKMARK.try_get() {
        Some(bookmark) => Some(bookmark.lock().await),
        None => None,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while power_button.is_low() && Instant::now() < deadline {
        Timer::after_millis(20).await;
    }
    Timer::after_millis(50).await;
    LATCH.lock(|l| {
        if let Some(latch) = l.borrow_mut().as_mut() {
            latch.set_low();
        }
    });
    // On battery the supply is gone by now.
    Timer::after_millis(500).await;
    info!("power: still on (USB power): deep sleep until the power button is pressed");
    Timer::after_millis(50).await;

    let Some(lpwr) = LOW_POWER.lock(|l| l.borrow_mut().take()) else {
        warn!("power: no low-power peripheral; staying on");
        display::AWAKE.signal(());
        return;
    };
    power_button.listen(Event::LowLevel);
    if power_button.apply_wakeup_config(&WakeupConfig::default().with_low_power_path(true)).is_err() {
        warn!("power: GPIO3 cannot wake from deep sleep; staying on");
        power_button.unlisten();
        display::AWAKE.signal(());
        return;
    }
    LowPower::new(lpwr).sleep_deep(RtcSleepConfig::deep());
}
