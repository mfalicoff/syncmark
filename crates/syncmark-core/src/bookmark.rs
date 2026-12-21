//! The bookmark state machine.
//!
//! Time is seconds since boot (`now_s`), supplied by the caller with each input. The companion
//! turns it into wall-clock time when it syncs (see [`crate::protocol::Status::now_s`]).

use crate::protocol::{self, FrameWriter};
use crate::{MAX_PAGE, SLOTS};

/// Time spent on one page of one slot's book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageEvent {
    pub slot: u8,
    pub page: u16,
    /// Seconds since boot when the page was reached.
    pub start_s: u32,
    pub duration_s: u32,
}

/// A button press or a message from the companion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Up,
    Down,
    /// Switch to the next book slot.
    NextSlot,
    Sync,
    /// The companion stored the first `count` pending events; drop them.
    Acked {
        count: u16,
    },
    /// The companion could not complete the sync; keep everything.
    SyncFailed,
    /// Enter pairing mode (Up + Down held, see [`crate::buttons`]). The bookmark state is
    /// unchanged; the firmware forgets its bonded phone and advertises for a new one.
    Pair,
    /// "Take me to the ebook's page" (the X4's Back key). The bookmark does not know where the
    /// ebook is, so it ignores this; the firmware, which keeps the companion's
    /// [`crate::protocol::RemotePage`]s, answers it with [`Input::GoTo`].
    Jump,
    /// Move straight to `page` of the current slot (the ebook's page): a jump, not reading. The
    /// time on the page left is logged and closed the way a sync closes it, so neither it nor
    /// the pages skipped count as paper reading; the slot's page in the next Status frame is
    /// `page`. See [`Bookmark::handle`].
    GoTo { page: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncStatus {
    Idle,
    Syncing,
    Synced,
    Failed,
}

/// What the e-ink display should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub slot: u8,
    pub page: u16,
    pub sync: SyncStatus,
    /// Events waiting to be synced.
    pub pending: u16,
    /// Events lost because the log filled up before a sync.
    pub dropped: u16,
}

pub trait Display {
    /// Draw `screen`. E-ink drivers may coalesce rapid calls.
    fn show(&mut self, screen: &Screen);
}

/// Sends frames to the companion: BLE on hardware, a channel in the virtual bookmark.
pub trait Transmitter {
    type Error;
    fn send(&mut self, frame: &[u8]) -> Result<(), Self::Error>;
}

/// The bookmark: per-slot pages, the open reading interval and a log of `N` page events.
pub struct Bookmark<const N: usize> {
    pages: [u16; SLOTS],
    slot: u8,
    /// When the current page of the current slot was reached.
    page_since_s: u32,
    log: [PageEvent; N],
    log_len: usize,
    dropped: u16,
    sync: SyncStatus,
    /// Times the clock restarted since the last acknowledged sync.
    resets: u8,
    /// Last battery reading, 0 if unknown.
    battery_mv: u16,
}

/// What the firmware keeps in flash so a reset loses nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved<'a> {
    pub pages: [u16; SLOTS],
    pub slot: u8,
    pub page_since_s: u32,
    pub resets: u8,
    pub dropped: u16,
    pub events: &'a [PageEvent],
}

const EMPTY_EVENT: PageEvent = PageEvent { slot: 0, page: 0, start_s: 0, duration_s: 0 };

impl<const N: usize> Bookmark<N> {
    /// A bookmark with every slot on page 1, starting at `now_s`.
    pub fn new(now_s: u32) -> Self {
        Self::restore([1; SLOTS], 0, now_s)
    }

    /// Restore saved pages without any pending events. `page_since_s` is when the current page
    /// was reached; pass the current time if it is unknown.
    pub fn restore(pages: [u16; SLOTS], slot: u8, page_since_s: u32) -> Self {
        Self {
            pages: pages.map(|p| p.clamp(1, MAX_PAGE)),
            slot: slot % SLOTS as u8,
            page_since_s,
            log: [EMPTY_EVENT; N],
            log_len: 0,
            dropped: 0,
            sync: SyncStatus::Idle,
            resets: 0,
            battery_mv: 0,
        }
    }

    /// What to write to flash (after every input that changes it).
    pub fn saved(&self) -> Saved<'_> {
        Saved {
            pages: self.pages,
            slot: self.slot,
            page_since_s: self.page_since_s,
            resets: self.resets,
            dropped: self.dropped,
            events: self.pending(),
        }
    }

    /// Rebuild the bookmark after a reset (watchdog, firmware update, flat battery).
    ///
    /// The hardware clock restarts at zero, so the firmware must continue its seconds count from
    /// [`Self::clock_floor`] of the returned bookmark: `now_s = clock_floor + seconds since boot`.
    /// Saved events then keep their order and spacing; only the time spent powered off is lost,
    /// which the companion learns from the reset count in the next status frame.
    pub fn after_reset(saved: &Saved<'_>) -> Self {
        let mut bookmark = Self::restore(saved.pages, saved.slot, saved.page_since_s);
        bookmark.reset_from(saved);
        bookmark
    }

    /// The same bookmark as `Bookmark::new(0)`, built at compile time. For a `static` that
    /// [`Self::reset_from`] then restores in place: with a large `N` the bookmark is too big to
    /// build on a small stack and move into place (the ESP32-C3 has about 96 KiB of stack).
    pub const fn empty() -> Self {
        Self {
            pages: [1; SLOTS],
            slot: 0,
            page_since_s: 0,
            log: [EMPTY_EVENT; N],
            log_len: 0,
            dropped: 0,
            sync: SyncStatus::Idle,
            resets: 0,
            battery_mv: 0,
        }
    }

    /// [`Self::after_reset`] in place: afterwards `self` equals `Bookmark::after_reset(saved)`,
    /// without a second copy of the log on the stack.
    pub fn reset_from(&mut self, saved: &Saved<'_>) {
        self.pages = saved.pages.map(|p| p.clamp(1, MAX_PAGE));
        self.slot = saved.slot % SLOTS as u8;
        self.page_since_s = saved.page_since_s;
        self.log_len = 0;
        self.dropped = saved.dropped;
        self.sync = SyncStatus::Idle;
        self.resets = saved.resets.saturating_add(1);
        self.battery_mv = 0;
        for event in saved.events {
            self.restore_event(*event);
        }
    }

    /// Append one saved event, oldest first, to a bookmark just built by [`Self::after_reset`]
    /// from a [`Saved`] with no events. For firmware that reads its log from flash one event at a
    /// time instead of holding a second copy in RAM. Past `N` events the oldest are dropped and
    /// counted, as in [`Self::after_reset`].
    pub fn restore_event(&mut self, event: PageEvent) {
        self.push(event);
    }

    /// The latest time this bookmark has recorded; the clock must never run below it.
    pub fn clock_floor(&self) -> u32 {
        let last_event_end = self.pending().iter().map(|e| e.start_s.saturating_add(e.duration_s)).max().unwrap_or(0);
        self.page_since_s.max(last_event_end)
    }

    /// Record a battery reading to report with the next sync.
    pub fn set_battery_mv(&mut self, battery_mv: u16) {
        self.battery_mv = battery_mv;
    }

    pub fn pages(&self) -> [u16; SLOTS] {
        self.pages
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }

    /// When the current page was reached; save it with [`Self::pages`] to restore later.
    pub fn page_since_s(&self) -> u32 {
        self.page_since_s
    }

    pub fn pending(&self) -> &[PageEvent] {
        &self.log[..self.log_len]
    }

    pub fn screen(&self) -> Screen {
        Screen {
            slot: self.slot,
            page: self.pages[self.slot as usize],
            sync: self.sync,
            pending: self.log_len as u16,
            dropped: self.dropped,
        }
    }

    /// Apply one input at `now_s`, update the display and, on Sync, send frames.
    pub fn handle<D: Display, T: Transmitter>(&mut self, input: Input, now_s: u32, display: &mut D, link: &mut T) {
        match input {
            Input::Up => self.turn(now_s, 1),
            Input::Down => self.turn(now_s, -1),
            Input::NextSlot => {
                self.close_interval(now_s);
                self.slot = (self.slot + 1) % SLOTS as u8;
                self.sync = SyncStatus::Idle;
            }
            Input::Sync => {
                let session = self.start_sync(now_s);
                if session.send_all(self, protocol::EVENTS_PER_FRAME, link).is_err() {
                    self.sync = SyncStatus::Failed;
                }
            }
            Input::Acked { count } => {
                self.drop_oldest(count as usize);
                self.dropped = 0;
                self.resets = 0;
                self.sync = SyncStatus::Synced;
            }
            Input::SyncFailed => self.sync = SyncStatus::Failed,
            Input::Pair | Input::Jump => {}
            Input::GoTo { page } => self.jump(now_s, page),
        }
        display.show(&self.screen());
    }

    fn turn(&mut self, now_s: u32, delta: i32) {
        let current = self.pages[self.slot as usize];
        let next = (current as i32 + delta).clamp(1, MAX_PAGE as i32) as u16;
        if next == current {
            return;
        }
        self.close_interval(now_s);
        self.pages[self.slot as usize] = next;
        self.sync = SyncStatus::Idle;
    }

    /// [`Input::GoTo`]. The companion counts an event's time as reading when the slot's next
    /// event (or its page now) is a later page, spread over the pages up to there
    /// (`syncmark_companion::reading`). A jump is not reading, so it ends the page left the way
    /// a sync does: that page's time (even 0 s) as one event, then a 0 s event on the same page.
    /// The same page twice reads as "ended by a sync", so no reading is credited to the page
    /// left, to the pages skipped, or to a click burst before the jump (whose last event now
    /// turns to the page left, not to the jump's target). The time stays in the log, not
    /// counted as reading. The slot was read, so the companion pushes the new page.
    fn jump(&mut self, now_s: u32, page: u16) {
        let slot = self.slot;
        let current = self.pages[usize::from(slot)];
        let next = page.clamp(1, MAX_PAGE);
        if next == current {
            return;
        }
        let duration_s = now_s.saturating_sub(self.page_since_s);
        self.push(PageEvent { slot, page: current, start_s: self.page_since_s, duration_s });
        self.push(PageEvent { slot, page: current, start_s: now_s, duration_s: 0 });
        self.page_since_s = now_s;
        self.pages[usize::from(slot)] = next;
        self.sync = SyncStatus::Idle;
    }

    /// Log the time spent on the current page since it was reached, and restart the clock.
    fn close_interval(&mut self, now_s: u32) {
        let duration_s = now_s.saturating_sub(self.page_since_s);
        if duration_s > 0 {
            self.push(PageEvent { slot: self.slot, page: self.pages[self.slot as usize], start_s: self.page_since_s, duration_s });
        }
        self.page_since_s = now_s;
    }

    /// Append an event; when the log is full the oldest event is lost.
    fn push(&mut self, event: PageEvent) {
        if N == 0 {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        if self.log_len == N {
            self.drop_oldest(1);
            self.dropped = self.dropped.saturating_add(1);
        }
        self.log[self.log_len] = event;
        self.log_len += 1;
    }

    fn drop_oldest(&mut self, count: usize) {
        let count = count.min(self.log_len);
        self.log.copy_within(count..self.log_len, 0);
        self.log_len -= count;
    }

    /// Start a sync at `now_s` without sending anything: count the time on the current page up to
    /// now (and keep timing it from now), show "syncing", and return the frames to send.
    ///
    /// [`Self::handle`] with [`Input::Sync`] does this and sends every frame at once. Firmware
    /// that sends frames asynchronously (BLE notifications) calls this when the link is ready,
    /// then pulls frames one at a time with [`SyncSession::frame`]. Redraw the display after it.
    pub fn start_sync(&mut self, now_s: u32) -> SyncSession {
        self.close_interval(now_s);
        self.sync = SyncStatus::Syncing;
        SyncSession {
            status: protocol::Status {
                slot: self.slot,
                pages: self.pages,
                now_s,
                pending: self.log_len as u16,
                dropped: self.dropped,
                resets: self.resets,
                battery_mv: self.battery_mv,
            },
        }
    }
}

/// The frames of one sync: a Status frame, then the `status.pending` oldest events of the log.
///
/// Events reached after [`Bookmark::start_sync`] are appended behind the ones this session
/// sends, so page turns during a sync are kept for the next one. Only a log overflow during the
/// session (the oldest events dropped) shifts what [`Self::frame`] returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncSession {
    status: protocol::Status,
}

impl SyncSession {
    pub fn status(&self) -> &protocol::Status {
        &self.status
    }

    /// Number of frames when each Events frame holds at most `per_frame` events (see
    /// [`protocol::events_per_frame`]).
    pub fn frame_count(&self, per_frame: usize) -> usize {
        1 + usize::from(self.status.pending).div_ceil(per_frame.max(1))
    }

    /// Encode frame `index` (0 = Status) into `buf`; `None` past the last frame.
    pub fn frame<'b, const N: usize>(
        &self,
        bookmark: &Bookmark<N>,
        index: usize,
        per_frame: usize,
        buf: &'b mut [u8; protocol::MAX_FRAME],
    ) -> Option<&'b [u8]> {
        if index == 0 {
            return Some(self.status.encode(buf));
        }
        let per_frame = per_frame.clamp(1, protocol::EVENTS_PER_FRAME);
        let start = (index - 1) * per_frame;
        let end = (start + per_frame).min(usize::from(self.status.pending)).min(bookmark.log_len);
        if start >= end {
            return None;
        }
        let mut writer = FrameWriter::events(buf);
        for event in &bookmark.pending()[start..end] {
            writer.push(event);
        }
        Some(writer.finish())
    }

    /// Send every frame through `link`, stopping at the first error.
    pub fn send_all<const N: usize, T: Transmitter>(&self, bookmark: &Bookmark<N>, per_frame: usize, link: &mut T) -> Result<(), T::Error> {
        let mut buf = [0u8; protocol::MAX_FRAME];
        for index in 0..self.frame_count(per_frame) {
            if let Some(frame) = self.frame(bookmark, index, per_frame, &mut buf) {
                link.send(frame)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;
    use crate::protocol::{Frame, decode};

    #[derive(Default)]
    struct MockDisplay(Vec<Screen>);
    impl Display for MockDisplay {
        fn show(&mut self, screen: &Screen) {
            self.0.push(*screen);
        }
    }

    #[derive(Default)]
    struct MockLink {
        frames: Vec<Vec<u8>>,
        fail: bool,
    }
    impl Transmitter for MockLink {
        type Error = ();
        fn send(&mut self, frame: &[u8]) -> Result<(), ()> {
            if self.fail {
                return Err(());
            }
            self.frames.push(frame.to_vec());
            Ok(())
        }
    }

    fn rig<const N: usize>() -> (Bookmark<N>, MockDisplay, MockLink) {
        (Bookmark::new(0), MockDisplay::default(), MockLink::default())
    }

    #[test]
    fn pressing_up_100_times_reaches_page_101_and_redraws_each_time() {
        let (mut bm, mut d, mut l) = rig::<256>();
        for t in 1..=100 {
            bm.handle(Input::Up, t * 30, &mut d, &mut l);
        }
        assert_eq!(bm.pages()[0], 101);
        assert_eq!(d.0.len(), 100);
        assert_eq!(d.0.last().unwrap().page, 101);
        assert_eq!(bm.pending().len(), 100);
        assert!(bm.pending().iter().all(|e| e.duration_s == 30));
        assert!(l.frames.is_empty(), "page turns never transmit");
    }

    #[test]
    fn page_turns_record_time_on_the_page_being_left() {
        let (mut bm, mut d, mut l) = rig::<8>();
        bm.handle(Input::Up, 40, &mut d, &mut l);
        bm.handle(Input::Up, 100, &mut d, &mut l);
        assert_eq!(
            bm.pending(),
            &[PageEvent { slot: 0, page: 1, start_s: 0, duration_s: 40 }, PageEvent { slot: 0, page: 2, start_s: 40, duration_s: 60 },]
        );
    }

    #[test]
    fn down_stops_at_page_1_without_logging() {
        let (mut bm, mut d, mut l) = rig::<8>();
        bm.handle(Input::Down, 10, &mut d, &mut l);
        assert_eq!(bm.pages()[0], 1);
        assert!(bm.pending().is_empty());
    }

    #[test]
    fn up_stops_at_max_page() {
        let mut bm = Bookmark::<8>::restore([MAX_PAGE, 1, 1, 1], 0, 0);
        let (mut d, mut l) = (MockDisplay::default(), MockLink::default());
        bm.handle(Input::Up, 10, &mut d, &mut l);
        assert_eq!(bm.pages()[0], MAX_PAGE);
    }

    #[test]
    fn slots_keep_their_own_pages() {
        let (mut bm, mut d, mut l) = rig::<16>();
        bm.handle(Input::Up, 10, &mut d, &mut l);
        bm.handle(Input::NextSlot, 20, &mut d, &mut l);
        bm.handle(Input::Up, 30, &mut d, &mut l);
        bm.handle(Input::Up, 40, &mut d, &mut l);
        assert_eq!(bm.pages(), [2, 3, 1, 1]);
        assert_eq!(bm.slot(), 1);
        let slots: Vec<u8> = bm.pending().iter().map(|e| e.slot).collect();
        assert_eq!(slots, [0, 0, 1, 1]);
        for _ in 0..SLOTS {
            bm.handle(Input::NextSlot, 50, &mut d, &mut l);
        }
        assert_eq!(bm.slot(), 1, "slot selection wraps around");
    }

    #[test]
    fn sync_sends_status_then_events_and_ack_clears_them() {
        let (mut bm, mut d, mut l) = rig::<64>();
        for t in 1..=30 {
            bm.handle(Input::Up, t * 10, &mut d, &mut l);
        }
        bm.handle(Input::Sync, 305, &mut d, &mut l);
        assert_eq!(bm.screen().sync, SyncStatus::Syncing);
        // 30 turns + the 5 s on page 31 closed by Sync.
        assert_eq!(bm.pending().len(), 31);

        let frames: Vec<Frame> = l.frames.iter().map(|f| decode(f).unwrap()).collect();
        let Frame::Status(status) = &frames[0] else { panic!("first frame must be status") };
        assert_eq!((status.pages[0], status.now_s, status.pending), (31, 305, 31));
        let events: Vec<PageEvent> = frames[1..]
            .iter()
            .flat_map(|f| match f {
                Frame::Events(ev) => ev.iter().collect::<Vec<_>>(),
                Frame::Status(_) => panic!("only one status frame"),
            })
            .collect();
        assert_eq!(events, bm.pending());
        assert!(l.frames.iter().all(|f| f.len() <= protocol::MAX_FRAME));

        bm.handle(Input::Acked { count: 31 }, 306, &mut d, &mut l);
        assert!(bm.pending().is_empty());
        assert_eq!(d.0.last().unwrap().sync, SyncStatus::Synced);
    }

    #[test]
    fn partial_ack_keeps_newer_events() {
        let (mut bm, mut d, mut l) = rig::<8>();
        for t in 1..=3 {
            bm.handle(Input::Up, t * 10, &mut d, &mut l);
        }
        bm.handle(Input::Acked { count: 2 }, 40, &mut d, &mut l);
        assert_eq!(bm.pending(), &[PageEvent { slot: 0, page: 3, start_s: 20, duration_s: 10 }]);
    }

    #[test]
    fn failed_send_keeps_events_and_shows_failure() {
        let (mut bm, mut d, mut l) = rig::<8>();
        bm.handle(Input::Up, 10, &mut d, &mut l);
        l.fail = true;
        bm.handle(Input::Sync, 20, &mut d, &mut l);
        assert_eq!(bm.screen().sync, SyncStatus::Failed);
        assert_eq!(bm.pending().len(), 2);
        bm.handle(Input::SyncFailed, 21, &mut d, &mut l);
        assert_eq!(bm.pending().len(), 2);
    }

    #[test]
    fn full_log_drops_oldest_and_counts_it() {
        let (mut bm, mut d, mut l) = rig::<3>();
        for t in 1..=5 {
            bm.handle(Input::Up, t, &mut d, &mut l);
        }
        assert_eq!(bm.pending().iter().map(|e| e.page).collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(bm.screen().dropped, 2);
    }

    #[test]
    fn reset_keeps_events_and_clock_continues_from_last_record() {
        let (mut bm, mut d, mut l) = rig::<8>();
        bm.handle(Input::Up, 100, &mut d, &mut l);
        bm.handle(Input::Up, 160, &mut d, &mut l);
        let events: Vec<PageEvent> = bm.pending().to_vec();
        let saved = Saved { events: &events, ..bm.saved() };

        let mut bm = Bookmark::<8>::after_reset(&saved);
        assert_eq!(bm.pending(), events.as_slice());
        assert_eq!(bm.pages()[0], 3);
        let floor = bm.clock_floor();
        assert_eq!(floor, 160);

        // 45 s after boot on the continued clock.
        bm.set_battery_mv(3912);
        bm.handle(Input::Sync, floor + 45, &mut d, &mut l);
        let Ok(Frame::Status(status)) = decode(&l.frames[0]) else { panic!() };
        assert_eq!((status.resets, status.battery_mv, status.now_s, status.pending), (1, 3912, 205, 3));

        bm.handle(Input::Acked { count: 3 }, floor + 46, &mut d, &mut l);
        assert_eq!(bm.saved().resets, 0, "a completed sync re-anchors the clock");
    }

    #[test]
    fn reset_with_more_saved_events_than_room_keeps_newest() {
        let events: Vec<PageEvent> =
            (0..5).map(|n| PageEvent { slot: 0, page: n + 1, start_s: u32::from(n) * 10, duration_s: 10 }).collect();
        let saved = Saved { pages: [6, 1, 1, 1], slot: 0, page_since_s: 50, resets: 0, dropped: 0, events: &events };
        let bm = Bookmark::<3>::after_reset(&saved);
        assert_eq!(bm.pending().iter().map(|e| e.page).collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(bm.screen().dropped, 2);
    }

    #[test]
    fn empty_and_reset_from_match_new_and_after_reset() {
        let fresh = Bookmark::<3>::empty();
        assert_eq!((fresh.saved(), fresh.screen()), (Bookmark::<3>::new(0).saved(), Bookmark::<3>::new(0).screen()));

        let events: Vec<PageEvent> =
            (0..5).map(|n| PageEvent { slot: 1, page: n + 1, start_s: u32::from(n) * 10, duration_s: 10 }).collect();
        let saved = Saved { pages: [0, 9, 1, 1], slot: 5, page_since_s: 50, resets: 2, dropped: 1, events: &events };
        let rebuilt = Bookmark::<3>::after_reset(&saved);
        // Reset a used bookmark in place: nothing of its previous state may survive.
        let (mut in_place, mut d, mut l) = rig::<3>();
        for t in 1..=4 {
            in_place.handle(Input::Up, t * 10, &mut d, &mut l);
        }
        in_place.set_battery_mv(3700);
        in_place.reset_from(&saved);
        assert_eq!((in_place.saved(), in_place.screen()), (rebuilt.saved(), rebuilt.screen()));
        assert_eq!(in_place.clock_floor(), rebuilt.clock_floor());
    }

    #[test]
    fn session_frames_match_handle_sync_and_follow_small_mtu() {
        let (mut a, mut d, mut l) = rig::<64>();
        for t in 1..=25 {
            a.handle(Input::Up, t * 10, &mut d, &mut l);
        }
        let mut b = Bookmark::<64>::after_reset(&Saved { events: &[], ..a.saved() });
        for e in a.pending() {
            b.restore_event(*e);
        }
        b.resets = a.resets;
        a.handle(Input::Sync, 300, &mut d, &mut l);

        let session = b.start_sync(300);
        assert_eq!(b.screen().sync, SyncStatus::Syncing);
        assert_eq!(session.status().pending, 26);
        let mut buf = [0u8; protocol::MAX_FRAME];
        let full: Vec<Vec<u8>> = (0..session.frame_count(protocol::EVENTS_PER_FRAME))
            .map(|i| session.frame(&b, i, protocol::EVENTS_PER_FRAME, &mut buf).unwrap().to_vec())
            .collect();
        assert_eq!(full, l.frames, "same frames as handle(Sync)");
        assert!(session.frame(&b, full.len(), protocol::EVENTS_PER_FRAME, &mut buf).is_none());

        // A small MTU: 4 events per frame, 1 + ceil(26 / 4) = 8 frames, same events.
        let per_frame = protocol::events_per_frame(50).unwrap();
        assert_eq!((per_frame, session.frame_count(per_frame)), (4, 8));
        let mut events = Vec::new();
        for i in 1..session.frame_count(per_frame) {
            let frame = session.frame(&b, i, per_frame, &mut buf).unwrap();
            assert!(frame.len() <= 50);
            let Ok(Frame::Events(ev)) = decode(frame) else { panic!() };
            events.extend(ev.iter());
        }
        assert_eq!(events, b.pending());
    }

    #[test]
    fn page_turns_during_a_session_are_kept_for_the_next_sync() {
        let (mut bm, mut d, mut l) = rig::<16>();
        bm.handle(Input::Up, 10, &mut d, &mut l);
        let session = bm.start_sync(20);
        bm.handle(Input::Up, 30, &mut d, &mut l);
        let mut buf = [0u8; protocol::MAX_FRAME];
        let Ok(Frame::Events(ev)) = decode(session.frame(&bm, 1, 21, &mut buf).unwrap()) else { panic!() };
        assert_eq!(ev.len(), 2, "only the events pending at start_sync");
        bm.handle(Input::Acked { count: session.status().pending }, 31, &mut d, &mut l);
        assert_eq!(bm.pending(), &[PageEvent { slot: 0, page: 2, start_s: 20, duration_s: 10 }]);
    }

    #[test]
    fn restore_event_matches_after_reset() {
        let events: Vec<PageEvent> =
            (0..5).map(|n| PageEvent { slot: 0, page: n + 1, start_s: u32::from(n) * 10, duration_s: 10 }).collect();
        let saved = Saved { pages: [6, 1, 1, 1], slot: 0, page_since_s: 50, resets: 1, dropped: 4, events: &events };
        let whole = Bookmark::<3>::after_reset(&saved);
        let mut one_by_one = Bookmark::<3>::after_reset(&Saved { events: &[], ..saved });
        for e in &events {
            one_by_one.restore_event(*e);
        }
        assert_eq!(whole.saved(), one_by_one.saved());
        assert_eq!(whole.screen(), one_by_one.screen());
        assert_eq!(whole.screen().dropped, 6);
        assert_eq!(whole.saved().resets, 2);
    }

    #[test]
    fn repeated_sync_at_same_instant_adds_no_empty_events() {
        let (mut bm, mut d, mut l) = rig::<8>();
        bm.handle(Input::Sync, 10, &mut d, &mut l);
        bm.handle(Input::Sync, 10, &mut d, &mut l);
        assert_eq!(bm.pending().len(), 1);
    }

    #[test]
    fn go_to_jumps_and_closes_the_page_left_like_a_sync() {
        let (mut bm, mut d, mut l) = rig::<16>();
        bm.handle(Input::Up, 60, &mut d, &mut l);
        bm.handle(Input::GoTo { page: 143 }, 200, &mut d, &mut l);
        assert_eq!(bm.screen().page, 143);
        assert_eq!(bm.page_since_s(), 200);
        // The page left (2) twice, as before a sync: its 140 s are logged but end on the same
        // page, which the companion does not count as reading, nor pages 3..=142.
        assert_eq!(bm.pending(), &[
            PageEvent { slot: 0, page: 1, start_s: 0, duration_s: 60 },
            PageEvent { slot: 0, page: 2, start_s: 60, duration_s: 140 },
            PageEvent { slot: 0, page: 2, start_s: 200, duration_s: 0 },
        ]);
        // Same page, or the bookmark-only Jump: nothing changes.
        bm.handle(Input::GoTo { page: 143 }, 300, &mut d, &mut l);
        bm.handle(Input::Jump, 300, &mut d, &mut l);
        assert_eq!(bm.pending().len(), 3);
        assert_eq!(bm.page_since_s(), 200);
        // Right after a click (0 s on the page left), the page left is still closed twice.
        bm.handle(Input::Up, 400, &mut d, &mut l);
        bm.handle(Input::GoTo { page: 300 }, 400, &mut d, &mut l);
        assert_eq!(&bm.pending()[3..], &[
            PageEvent { slot: 0, page: 143, start_s: 200, duration_s: 200 },
            PageEvent { slot: 0, page: 144, start_s: 400, duration_s: 0 },
            PageEvent { slot: 0, page: 144, start_s: 400, duration_s: 0 },
        ]);
        // The Status frame carries the jump's page for the slot.
        assert_eq!(bm.start_sync(500).status().pages[0], 300);
        bm.handle(Input::GoTo { page: 60_000 }, 600, &mut d, &mut l);
        assert_eq!(bm.screen().page, MAX_PAGE);
    }
}
