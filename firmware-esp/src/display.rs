//! The e-paper task: renders the latest [`View`] for the 4.26" panel in portrait and drives the
//! SSD1677: a partial refresh per change, a full one after
//! `PARTIALS_BEFORE_FULL_426` partials and at least daily (measured on an X4: full ~3.9 s, partial
//! ~0.75 s). A view that renders to the image already on the glass is not drawn at all.
//!
//! The two 48 000-byte frames (new and on-glass, the latter for the differential waveform) are
//! static, zero-initialised (`.bss`) and whitened at start.

use embassy_futures::select::{Either, Either3, select, select3};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_time::{Delay, Duration, Timer, with_timeout};
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::Async;
use esp_hal::gpio::{Input, Output};
use esp_hal::spi::master::Spi;
use static_cell::ConstStaticCell;
use syncmark_core::refresh::{PARTIALS_BEFORE_FULL_426, Refresh, RefreshPolicy};
use syncmark_display::screen426::{self, BUFFER_LEN, Framebuffer, X4_LABELS};
use syncmark_display::ssd1677::{self, Ssd1677};
use syncmark_display::{Bitmap, Ebook, View};

use crate::clock;

pub type Epd = Ssd1677<ExclusiveDevice<Spi<'static, Async>, Output<'static>, Delay>, Output<'static>, Output<'static>, Input<'static>, Delay>;

/// The newest view to show.
pub static VIEW: Signal<CriticalSectionRawMutex, View> = Signal::new();

/// Held for the length of a panel update (switching off waits for it).
pub static PANEL: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// Switching off: draw the sleep screen (full refresh), then answer on [`ASLEEP`] and show
/// nothing more until [`AWAKE`] (only if switching off failed).
pub static SLEEP: Signal<CriticalSectionRawMutex, ()> = Signal::new();
pub static ASLEEP: Signal<CriticalSectionRawMutex, ()> = Signal::new();
pub static AWAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

enum Next {
    Show(View),
    Sleep,
}

/// Longest one update may take before the task gives up on it.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(20);

static FRAMES: ConstStaticCell<[Framebuffer; 2]> = ConstStaticCell::new([Bitmap([0; BUFFER_LEN]), Bitmap([0; BUFFER_LEN])]);

#[embassy_executor::task]
pub async fn task(mut epd: Epd) {
    let [next, shown] = FRAMES.take();
    // What the panel shows is unknown at boot; the policy's first refresh is a full one.
    shown.clear_white();
    let (mut next, mut shown) = (next, shown);
    let mut policy = RefreshPolicy::with_partials_before_full(PARTIALS_BEFORE_FULL_426);
    let mut last: Option<View> = None;
    loop {
        let next_up = match (policy.full_due_at(), last) {
            (Some(due), Some(last)) => match select3(VIEW.wait(), Timer::at(clock::instant_at(due)), SLEEP.wait()).await {
                Either3::First(view) => Next::Show(view),
                Either3::Second(()) => Next::Show(last),
                Either3::Third(()) => Next::Sleep,
            },
            _ => match select(VIEW.wait(), SLEEP.wait()).await {
                Either::First(view) => Next::Show(view),
                Either::Second(()) => Next::Sleep,
            },
        };
        let view = match next_up {
            Next::Show(view) => view,
            Next::Sleep => {
                // The newest view, for the book and page the sleep screen names.
                let newest = VIEW.try_take().or(last);
                if let Some(view) = newest {
                    screen426::render_sleep(&view, next);
                    {
                        let _panel = PANEL.lock().await;
                        let started = embassy_time::Instant::now();
                        // Full: the sleep screen stays on the glass for hours, without ghosts.
                        match with_timeout(UPDATE_TIMEOUT, epd.update(next, shown, Refresh::Full)).await {
                            Ok(Ok(())) => info!("display: sleep screen ({} ms)", started.elapsed().as_millis()),
                            Ok(Err(e)) => warn!("display: sleep screen failed ({})", error_name(e)),
                            Err(_) => warn!("display: sleep screen timed out"),
                        }
                    }
                    core::mem::swap(&mut next, &mut shown);
                }
                ASLEEP.signal(());
                AWAKE.wait().await;
                // Still on: show the page again.
                policy = RefreshPolicy::with_partials_before_full(PARTIALS_BEFORE_FULL_426);
                last = None;
                if let Some(view) = newest
                    && !VIEW.signaled()
                {
                    VIEW.signal(view);
                }
                continue;
            }
        };
        let now = clock::now_s();
        let daily_due = policy.full_due_at().is_some_and(|due| now >= due);
        if last == Some(view) && !daily_due {
            continue;
        }

        let rendering = embassy_time::Instant::now();
        screen426::render(&view, next, &X4_LABELS);
        let render_ms = rendering.elapsed().as_millis();
        // A view that changes nothing on the glass (the link state behind "SYNCING", the same
        // battery percent) is not drawn; only the daily full refresh redraws the same image.
        let Some(kind) = policy.plan(next.0 == shown.0, now) else {
            info!("display: unchanged, no refresh (render {} ms, {})", render_ms, EbookLog(&view));
            last = Some(view);
            continue;
        };
        let name = match kind {
            Refresh::Full => "full",
            Refresh::Partial => "partial",
        };
        {
            let _panel = PANEL.lock().await;
            let started = embassy_time::Instant::now();
            match with_timeout(UPDATE_TIMEOUT, epd.update(next, shown, kind)).await {
                Ok(Ok(())) => info!("display: {} refresh ({} ms, render {} ms, {})", name, started.elapsed().as_millis(), render_ms, EbookLog(&view)),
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

/// What the screen says about the ebook, for the log: `ebook ahead, go to 143`, `ebook in sync`
/// or `ebook quiet`.
struct EbookLog<'a>(&'a View);

impl core::fmt::Display for EbookLog<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match syncmark_display::ebook(self.0) {
            Ebook::Ahead { page, by } => write!(f, "ebook ahead by {}, go to {}", by, page),
            Ebook::InSync => f.write_str("ebook in sync"),
            Ebook::Quiet => f.write_str("ebook quiet"),
        }
    }
}
