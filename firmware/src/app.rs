//! The application task: owns the flash and the battery, applies every input to the
//! bookmark, saves it and asks the display for a redraw.
//!
//! Sync flow (see firmware/README.md for the diagram):
//!
//! 1. A short Sync press asks the link task to advertise ([`SYNC_REQUEST`]).
//! 2. When the phone has connected and subscribed, the link task sends
//!    [`AppEvent::StartSync`]: the battery is read, `Bookmark::start_sync` closes the current
//!    page interval and the [`SyncSession`] goes back through [`SESSION`].
//! 3. The link task pulls frames from the session and notifies them.
//! 4. The phone's Ack (or a failure) comes back as [`AppEvent::Control`].

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use syncmark_core::protocol::Control;
use syncmark_core::{Bookmark, Display, Input, Screen, SyncSession, Transmitter};
use syncmark_display::{Link, View};

use crate::battery::Battery;
use crate::log::{input_name, sync_name};
use crate::storage::Storage;
use crate::{Flash, clock, display};

/// Page events kept on the device between syncs (requirement F7: >= 4096, 45 KB at 11 bytes).
pub const LOG_LEN: usize = 4096;

pub type SharedBookmark = Mutex<CriticalSectionRawMutex, Bookmark<LOG_LEN>>;

pub enum AppEvent {
    /// A decoded button input.
    Input(Input),
    /// The radio's state changed.
    Link(Link),
    /// The phone is connected and subscribed: start the sync and reply on [`SESSION`].
    StartSync,
    /// The phone's answer (or `SyncFailed` when the link gave up).
    Control(Control),
}

pub static EVENTS: Channel<CriticalSectionRawMutex, AppEvent, 16> = Channel::new();
/// Raised by a Sync press; the link task advertises.
pub static SYNC_REQUEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The app's answer to [`AppEvent::StartSync`] (`None`: not now).
pub static SESSION: Signal<CriticalSectionRawMutex, Option<SyncSession>> = Signal::new();

/// The state machine draws through [`display::VIEW`] instead; its own callbacks are unused.
struct Unused;
impl Display for Unused {
    fn show(&mut self, _: &Screen) {}
}
impl Transmitter for Unused {
    type Error = ();
    fn send(&mut self, _: &[u8]) -> Result<(), ()> {
        Err(())
    }
}

#[embassy_executor::task]
pub async fn task(bookmark: &'static SharedBookmark, mut storage: Storage<Flash>, mut battery: Battery) {
    let mut link = Link::Off;
    let mut battery_mv = battery.read_mv().await;
    show(&*bookmark.lock().await, link, battery_mv);

    loop {
        let input = match EVENTS.receive().await {
            AppEvent::Input(Input::Sync) => {
                if link == Link::Off {
                    info!("sync requested");
                    SYNC_REQUEST.signal(());
                }
                continue;
            }
            AppEvent::Input(input) => input,
            AppEvent::Control(control) => control.input(),
            AppEvent::Link(new) => {
                link = new;
                show(&*bookmark.lock().await, link, battery_mv);
                continue;
            }
            AppEvent::StartSync => {
                battery_mv = battery.read_mv().await;
                let mut bm = bookmark.lock().await;
                bm.set_battery_mv(battery_mv);
                let session = bm.start_sync(clock::now_s());
                info!("sync: {} events, battery {} mV", session.status().pending, battery_mv);
                SESSION.signal(Some(session));
                storage.save(&bm).await;
                show(&bm, link, battery_mv);
                continue;
            }
        };

        let mut bm = bookmark.lock().await;
        bm.handle(input, clock::now_s(), &mut Unused, &mut Unused);
        let screen = bm.screen();
        info!(
            "{}: page {} slot {} sync {} pending {}",
            input_name(input),
            screen.page,
            screen.slot + 1,
            sync_name(screen.sync),
            screen.pending
        );
        show(&bm, link, battery_mv);
        storage.save(&bm).await;
    }
}

fn show(bookmark: &Bookmark<LOG_LEN>, link: Link, battery_mv: u16) {
    display::VIEW.signal(View { screen: bookmark.screen(), battery_mv, link });
}
