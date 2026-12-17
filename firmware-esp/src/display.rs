//! The e-paper task: renders the latest [`View`] for the 4.26" panel in portrait and drives the
//! SSD1677, with the same refresh policy as the nRF boards (partial per change, full after 5
//! partials and at least daily; a full refresh takes ~1.6 s, a partial ~0.5 s: both unverified).
//!
//! The two 48 000-byte frames (new and on-glass, the latter for the differential waveform) are
//! static, zero-initialised (`.bss`) and whitened at start.

use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_time::{Delay, Duration, Timer, with_timeout};
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::Async;
use esp_hal::gpio::{Input, Output};
use esp_hal::spi::master::Spi;
use static_cell::ConstStaticCell;
use syncmark_core::refresh::{Refresh, RefreshPolicy};
use syncmark_display::screen426::{self, BUFFER_LEN, Framebuffer, X4_LABELS};
use syncmark_display::ssd1677::{self, Ssd1677};
use syncmark_display::{Bitmap, View};

use crate::clock;

pub type Epd = Ssd1677<ExclusiveDevice<Spi<'static, Async>, Output<'static>, Delay>, Output<'static>, Output<'static>, Input<'static>, Delay>;

/// The newest view to show.
pub static VIEW: Signal<CriticalSectionRawMutex, View> = Signal::new();

/// Held for the length of a panel update (switching off waits for it).
pub static PANEL: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// Longest one update may take before the task gives up on it.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(20);

static FRAMES: ConstStaticCell<[Framebuffer; 2]> = ConstStaticCell::new([Bitmap([0; BUFFER_LEN]), Bitmap([0; BUFFER_LEN])]);

#[embassy_executor::task]
pub async fn task(mut epd: Epd) {
    let [next, shown] = FRAMES.take();
    // What the panel shows is unknown at boot; the policy's first refresh is a full one.
    shown.clear_white();
    let (mut next, mut shown) = (next, shown);
    let mut policy = RefreshPolicy::new();
    let mut last: Option<View> = None;
    loop {
        let view = match (policy.full_due_at(), last) {
            (Some(due), Some(last)) => match select(VIEW.wait(), Timer::at(clock::instant_at(due))).await {
                Either::First(view) => view,
                Either::Second(()) => last,
            },
            _ => VIEW.wait().await,
        };
        let now = clock::now_s();
        let daily_due = policy.full_due_at().is_some_and(|due| now >= due);
        if last == Some(view) && !daily_due {
            continue;
        }

        screen426::render(&view, next, &X4_LABELS);
        let kind = policy.next(now);
        let name = match kind {
            Refresh::Full => "full",
            Refresh::Partial => "partial",
        };
        {
            let _panel = PANEL.lock().await;
            let started = embassy_time::Instant::now();
            match with_timeout(UPDATE_TIMEOUT, epd.update(next, shown, kind)).await {
                Ok(Ok(())) => info!("display: {} refresh ({} ms)", name, started.elapsed().as_millis()),
                Ok(Err(e)) => warn!("display: {} refresh failed ({})", name, error_name(e)),
                Err(_) => warn!("display: {} refresh timed out", name),
            }
        }
        core::mem::swap(&mut next, &mut shown);
        last = Some(view);
    }
}

fn error_name(e: ssd1677::Error) -> &'static str {
    match e {
        ssd1677::Error::Spi(_) => "spi",
        ssd1677::Error::Pin(_) => "pin",
        ssd1677::Error::BusyTimeout => "busy timeout",
    }
}
