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
        let keep = saved.events.len().min(N);
        let skipped = saved.events.len() - keep;
        bookmark.log[..keep].copy_from_slice(&saved.events[skipped..]);
        bookmark.log_len = keep;
        bookmark.dropped = saved.dropped.saturating_add(skipped as u16);
        bookmark.resets = saved.resets.saturating_add(1);
        bookmark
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
                // Count time on the current page up to now, then keep timing it from now.
                self.close_interval(now_s);
                self.sync = match self.send_all(now_s, link) {
                    Ok(()) => SyncStatus::Syncing,
                    Err(_) => SyncStatus::Failed,
                };
            }
            Input::Acked { count } => {
                self.drop_oldest(count as usize);
                self.dropped = 0;
                self.resets = 0;
                self.sync = SyncStatus::Synced;
            }
            Input::SyncFailed => self.sync = SyncStatus::Failed,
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

    fn send_all<T: Transmitter>(&self, now_s: u32, link: &mut T) -> Result<(), T::Error> {
        let status = protocol::Status {
            slot: self.slot,
            pages: self.pages,
            now_s,
            pending: self.log_len as u16,
            dropped: self.dropped,
            resets: self.resets,
            battery_mv: self.battery_mv,
        };
        let mut buf = [0u8; protocol::MAX_FRAME];
        link.send(status.encode(&mut buf))?;
        for chunk in self.pending().chunks(protocol::EVENTS_PER_FRAME) {
            let mut writer = FrameWriter::events(&mut buf);
            for event in chunk {
                writer.push(event);
            }
            link.send(writer.finish())?;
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
    fn repeated_sync_at_same_instant_adds_no_empty_events() {
        let (mut bm, mut d, mut l) = rig::<8>();
        bm.handle(Input::Sync, 10, &mut d, &mut l);
        bm.handle(Input::Sync, 10, &mut d, &mut l);
        assert_eq!(bm.pending().len(), 1);
    }
}
