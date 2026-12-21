//! The e-paper task: renders the latest [`View`] and drives the SSD1681.
//!
//! Views arrive through a [`Signal`], which keeps only the newest: page turns made while the
//! panel is busy (0.3 s partial, ~2 s full) collapse into one update. The refresh kind comes from
//! `syncmark_core::refresh::RefreshPolicy` (full after 5 partials and at least daily); the task
//! wakes on its own for the daily full refresh. A view that renders to the image already shown
//! (e.g. the link state behind an unchanged "SYNCING") is not drawn. Between updates the panel
//! is in deep sleep.

use embassy_futures::select::{Either, select};
#[cfg(feature = "ble")]
use embassy_nrf::gpio::Input;
use embassy_nrf::gpio::Output;
#[cfg(feature = "ble")]
use embassy_nrf::spim::Spim;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Delay, Duration, Timer, with_timeout};
use embedded_hal_bus::spi::ExclusiveDevice;
use static_cell::ConstStaticCell;
use syncmark_core::refresh::{Refresh, RefreshPolicy};
use syncmark_display::ssd1681::{self, Ssd1681};
use syncmark_display::{Framebuffer, View, render};

use crate::clock;

/// The panel's BUSY line.
#[cfg(feature = "ble")]
pub type Busy = Input<'static>;
#[cfg(feature = "sim")]
pub type Busy = crate::sim::PolledInput;

/// The panel's SPI bus.
#[cfg(feature = "ble")]
pub type PanelSpi = Spim<'static>;
#[cfg(feature = "sim")]
pub type PanelSpi = crate::sim::NullSpi;

pub type Epd = Ssd1681<ExclusiveDevice<PanelSpi, Output<'static>, Delay>, Output<'static>, Output<'static>, Busy, Delay>;

/// The newest view to show.
pub static VIEW: Signal<CriticalSectionRawMutex, View> = Signal::new();

/// Longest one update may take before the task gives up on it (a full refresh is ~2 s).
const UPDATE_TIMEOUT: Duration = Duration::from_secs(10);

static FRAMES: ConstStaticCell<[Framebuffer; 2]> = ConstStaticCell::new([Framebuffer::white(), Framebuffer::white()]);

#[embassy_executor::task]
pub async fn task(mut epd: Epd) {
    let [mut next, mut shown] = FRAMES.take().each_mut();
    let mut policy = RefreshPolicy::new();
    let mut last: Option<View> = None;
    loop {
        let view = match (policy.full_due_at(), last) {
            (Some(due), Some(last)) => match select(VIEW.wait(), Timer::at(clock::instant_at(due))).await {
                Either::First(view) => view,
                // A day without a full refresh: redraw the same screen in full.
                Either::Second(()) => last,
            },
            _ => VIEW.wait().await,
        };
        let now = clock::now_s();
        let daily_due = policy.full_due_at().is_some_and(|due| now >= due);
        if last == Some(view) && !daily_due {
            continue;
        }

        render(&view, next);
        // A view that changes nothing on the glass is not drawn (see `RefreshPolicy::plan`).
        let Some(kind) = policy.plan(next == shown, now) else {
            last = Some(view);
            continue;
        };
        let name = match kind {
            Refresh::Full => "full",
            Refresh::Partial => "partial",
        };
        match with_timeout(UPDATE_TIMEOUT, epd.update(next, shown, kind)).await {
            Ok(Ok(())) => info!("display: {} refresh", name),
            Ok(Err(e)) => warn!("display: {} refresh failed ({})", name, error_name(e)),
            Err(_) => warn!("display: {} refresh timed out", name),
        }
        // Whatever happened, the next partial update diffs against what was sent.
        core::mem::swap(&mut next, &mut shown);
        last = Some(view);
    }
}

fn error_name(e: ssd1681::Error) -> &'static str {
    match e {
        ssd1681::Error::Spi(_) => "spi",
        ssd1681::Error::Pin(_) => "pin",
        ssd1681::Error::BusyTimeout => "busy timeout",
    }
}
