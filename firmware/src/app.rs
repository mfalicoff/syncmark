//! The application task: owns the flash and the battery, applies every input to the
//! bookmark, saves it and asks the display for a redraw. Shared with firmware-esp (Xteink X4),
//! which compiles this file with `#[path]`: no nRF types here.
//!
//! Sync flow (see firmware/README.md for the diagram):
//!
//! 1. A short Sync press asks the link task to advertise ([`SYNC_REQUEST`]).
//! 2. When the bonded phone has connected, encrypted the link and subscribed, the link task
//!    sends [`AppEvent::StartSync`]: the battery is read, `Bookmark::start_sync` closes the
//!    current page interval and the [`SyncSession`] goes back through [`SESSION`].
//! 3. The link task pulls frames from the session and notifies them.
//! 4. The phone's Ack (or a failure) comes back as [`AppEvent::Control`].
//!
//! Pairing: Up + Down held 5 s ([`Input::Pair`]) erases the stored bond and asks the link task
//! to advertise for pairing ([`PAIR_REQUEST`]). The link task shows the passkey through
//! [`AppEvent::Pairing`] and hands the new bond back as [`AppEvent::Bonded`] to be saved.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use syncmark_core::persist::BondRecord;
use syncmark_core::protocol::{Control, RemotePage, Title};
use syncmark_core::{Bookmark, Display, Input, SLOTS, Screen, SyncSession, Transmitter};
use syncmark_display::{Link, Pairing, View};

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
    /// The phone is connected, authorized and subscribed: start the sync and reply on
    /// [`SESSION`].
    StartSync,
    /// The phone's answer (or `SyncFailed` when the link gave up).
    Control(Control),
    /// Show the pairing screen (`None`: back to the page).
    Pairing(Option<Pairing>),
    /// The companion sent a slot's book title: save it and show it.
    #[cfg_attr(feature = "sim", allow(dead_code, reason = "the simulation has no radio to receive it over"))]
    Title(Title),
    /// The companion sent where a slot's ebook is: save it and show "ahead" / "in sync".
    #[cfg_attr(feature = "sim", allow(dead_code, reason = "the simulation has no radio to receive it over"))]
    RemotePage(RemotePage),
    /// A phone paired (authenticated, bonding): save its keys.
    #[cfg_attr(feature = "sim", allow(dead_code, reason = "the simulation has no radio to pair over"))]
    Bonded(BondRecord),
}

pub static EVENTS: Channel<CriticalSectionRawMutex, AppEvent, 16> = Channel::new();
/// Raised by a Sync press; the link task advertises for the bonded phone.
pub static SYNC_REQUEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by the pairing gesture once the stored bond is erased; the link task forgets its bond
/// and advertises for pairing.
pub static PAIR_REQUEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();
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

/// What the screen shows besides the bookmark itself.
#[derive(Clone, Copy)]
struct Status {
    link: Link,
    battery_mv: u16,
    pairing: Option<Pairing>,
    titles: [Title; SLOTS],
    /// Per slot, where the ebook is as a paper page (0: unknown).
    ebook: [u16; SLOTS],
}

#[embassy_executor::task]
pub async fn task(bookmark: &'static SharedBookmark, mut storage: Storage<Flash>, mut battery: Battery) {
    let titles = storage.load_titles().await;
    let ebook = storage.load_ebook_pages().await;
    let mut status = Status { link: Link::Off, battery_mv: battery.read_mv().await, pairing: None, titles, ebook };
    show(&*bookmark.lock().await, status);

    loop {
        let input = match EVENTS.receive().await {
            AppEvent::Input(Input::Sync) => {
                if status.link == Link::Off {
                    info!("sync requested");
                    status.pairing = None;
                    SYNC_REQUEST.signal(());
                }
                continue;
            }
            AppEvent::Input(Input::Pair) => {
                if status.link == Link::Off {
                    storage.clear_bond().await;
                    info!("pair: bond cleared, pairing mode");
                    PAIR_REQUEST.signal(());
                } else {
                    info!("pair: ignored while the radio is busy");
                }
                continue;
            }
            AppEvent::Input(Input::Jump) => {
                // Not while the radio is busy: a jump clears the pairing screen (with its
                // passkey) and moves the page under a running sync.
                if status.link != Link::Off {
                    info!("jump: ignored while the radio is busy");
                    continue;
                }
                let bm = bookmark.lock().await;
                let screen = bm.screen();
                let ebook = status.ebook[usize::from(screen.slot)];
                drop(bm);
                if ebook <= screen.page {
                    info!("jump: ebook not ahead (page {}, ebook {})", screen.page, ebook);
                    continue;
                }
                status.pairing = None;
                Input::GoTo { page: ebook }
            }
            AppEvent::Input(input) => {
                // Any button outside a sync puts the page back on screen.
                if status.link == Link::Off {
                    status.pairing = None;
                }
                input
            }
            AppEvent::Control(control) => control.input(),
            AppEvent::Link(new) => {
                status.link = new;
                // Connecting is part of "SYNCING", which is on screen since the search. (Drawn,
                // it also showed the last sync's "SYNCED" again until this sync started.)
                if new != Link::Connected {
                    show(&*bookmark.lock().await, status);
                }
                continue;
            }
            AppEvent::Pairing(pairing) => {
                status.pairing = pairing;
                show(&*bookmark.lock().await, status);
                continue;
            }
            // Titles and ebook pages arrive during a sync, just before the phone's answer: the
            // answer's redraw shows them. Drawing each on arrival cost a partial refresh apiece.
            AppEvent::Title(title) => {
                let slot = usize::from(title.slot);
                if slot < SLOTS && status.titles[slot] != title {
                    status.titles[slot] = title;
                    storage.save_title(&title).await;
                    info!("title: slot {} \"{}\"", slot + 1, title.as_str());
                    if status.link == Link::Off {
                        show(&*bookmark.lock().await, status);
                    }
                }
                continue;
            }
            AppEvent::RemotePage(remote) => {
                let slot = usize::from(remote.slot);
                if slot < SLOTS && status.ebook[slot] != remote.page {
                    status.ebook[slot] = remote.page;
                    storage.save_ebook_page(&remote).await;
                    info!("ebook: slot {} at page {}", slot + 1, remote.page);
                    if status.link == Link::Off {
                        show(&*bookmark.lock().await, status);
                    }
                }
                continue;
            }
            AppEvent::Bonded(bond) => {
                storage.save_bond(&bond).await;
                info!("pair: bond saved");
                continue;
            }
            AppEvent::StartSync => {
                status.battery_mv = battery.read_mv().await;
                let mut bm = bookmark.lock().await;
                bm.set_battery_mv(status.battery_mv);
                let session = bm.start_sync(clock::now_s());
                info!("sync: {} events, battery {} mV", session.status().pending, status.battery_mv);
                SESSION.signal(Some(session));
                storage.save(&bm).await;
                // No redraw: the screen already says "SYNCING" (since the search), and a new
                // battery percent alone is not worth a refresh; the answer's redraw shows it.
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
        show(&bm, status);
        storage.save(&bm).await;
    }
}

fn show(bookmark: &Bookmark<LOG_LEN>, status: Status) {
    let screen = bookmark.screen();
    let title = status.titles.get(usize::from(screen.slot)).copied().unwrap_or(Title::empty(screen.slot));
    let ebook_page = status.ebook.get(usize::from(screen.slot)).copied().unwrap_or(0);
    display::VIEW.signal(View { screen, battery_mv: status.battery_mv, link: status.link, pairing: status.pairing, title, ebook_page });
}
