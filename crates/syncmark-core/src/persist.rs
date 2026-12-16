//! Flash layout of [`Saved`], independent of the flash library.
//!
//! The firmware keeps two records in flash:
//!
//! - one **header** ([`encode_header`]): pages, slot, `page_since_s`, `resets`, `dropped`;
//!   rewritten after every input that changes it;
//! - a FIFO **queue of events** ([`encode_event`], 11 bytes each, the same layout as on the
//!   wire): each page turn appends one, an Ack removes the oldest;
//! - at most one **bond** ([`encode_bond`]): the keys of the paired phone, in the same map as the
//!   header under its own key, with its own format byte. Added in firmware 0.1 with pairing; a
//!   flash without one (older firmware) simply has no paired phone.
//!
//! Rewriting the whole log (up to 45 KB) on every page turn would wear the flash out, so the
//! firmware writes only the difference since the last save. [`StoredLog`] works it out from the
//! bookmark's pending events: events only ever leave from the front (Ack, overflow) and arrive
//! at the back (page turns), and their start times strictly increase.

use crate::bookmark::{PageEvent, Saved};
use crate::{MAX_PAGE, SLOTS};

/// Bumped when the header layout changes; an unknown header is ignored (fresh start).
pub const FORMAT: u8 = 1;
pub const HEADER_LEN: usize = 1 + 2 * SLOTS + 1 + 4 + 1 + 2;
pub const EVENT_LEN: usize = 11;

pub fn encode_header(saved: &Saved<'_>) -> [u8; HEADER_LEN] {
    let mut buf = [0u8; HEADER_LEN];
    buf[0] = FORMAT;
    let mut i = 1;
    for page in saved.pages {
        buf[i..i + 2].copy_from_slice(&page.to_le_bytes());
        i += 2;
    }
    buf[i] = saved.slot;
    buf[i + 1..i + 5].copy_from_slice(&saved.page_since_s.to_le_bytes());
    buf[i + 5] = saved.resets;
    buf[i + 6..i + 8].copy_from_slice(&saved.dropped.to_le_bytes());
    buf
}

/// The header as a [`Saved`] with no events (restore those with
/// [`crate::Bookmark::restore_event`]). `None` if it is not a header this firmware wrote.
pub fn decode_header(bytes: &[u8]) -> Option<Saved<'static>> {
    if bytes.len() != HEADER_LEN || bytes[0] != FORMAT {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let mut pages = [1u16; SLOTS];
    for (n, page) in pages.iter_mut().enumerate() {
        *page = u16_at(1 + 2 * n).clamp(1, MAX_PAGE);
    }
    let i = 1 + 2 * SLOTS;
    Some(Saved {
        pages,
        slot: bytes[i] % SLOTS as u8,
        page_since_s: u32::from_le_bytes([bytes[i + 1], bytes[i + 2], bytes[i + 3], bytes[i + 4]]),
        resets: bytes[i + 5],
        dropped: u16_at(i + 6),
        events: &[],
    })
}

/// The paired phone's keys (one bond: the bookmark has a single user).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BondRecord {
    /// The phone's identity address type (0 public, 1 random) and address, little endian.
    pub peer_addr_kind: u8,
    pub peer_addr: [u8; 6],
    /// The phone's identity resolving key, if it sent one (phones use resolvable addresses).
    pub peer_irk: Option<u128>,
    /// LE Secure Connections long-term key.
    pub ltk: u128,
    /// MITM-protected (passkey) pairing.
    pub authenticated: bool,
}

/// Bumped when the bond layout changes; an unknown bond is ignored (the phone must pair again).
pub const BOND_FORMAT: u8 = 1;
pub const BOND_LEN: usize = 1 + 1 + 6 + 1 + 16 + 16 + 1;

pub fn encode_bond(bond: &BondRecord) -> [u8; BOND_LEN] {
    let mut buf = [0u8; BOND_LEN];
    buf[0] = BOND_FORMAT;
    buf[1] = bond.peer_addr_kind;
    buf[2..8].copy_from_slice(&bond.peer_addr);
    buf[8] = u8::from(bond.peer_irk.is_some());
    buf[9..25].copy_from_slice(&bond.peer_irk.unwrap_or(0).to_le_bytes());
    buf[25..41].copy_from_slice(&bond.ltk.to_le_bytes());
    buf[41] = u8::from(bond.authenticated);
    buf
}

/// `None` if it is not a bond this firmware wrote.
pub fn decode_bond(bytes: &[u8]) -> Option<BondRecord> {
    let b: &[u8; BOND_LEN] = bytes.try_into().ok()?;
    if b[0] != BOND_FORMAT || b[8] > 1 || b[41] > 1 {
        return None;
    }
    let u128_at = |i: usize| u128::from_le_bytes(b[i..i + 16].try_into().unwrap_or([0; 16]));
    Some(BondRecord {
        peer_addr_kind: b[1],
        peer_addr: [b[2], b[3], b[4], b[5], b[6], b[7]],
        peer_irk: (b[8] == 1).then(|| u128_at(9)),
        ltk: u128_at(25),
        authenticated: b[41] == 1,
    })
}

pub fn encode_event(e: &PageEvent) -> [u8; EVENT_LEN] {
    let mut buf = [0u8; EVENT_LEN];
    buf[0] = e.slot;
    buf[1..3].copy_from_slice(&e.page.to_le_bytes());
    buf[3..7].copy_from_slice(&e.start_s.to_le_bytes());
    buf[7..11].copy_from_slice(&e.duration_s.to_le_bytes());
    buf
}

pub fn decode_event(bytes: &[u8]) -> Option<PageEvent> {
    let b: &[u8; EVENT_LEN] = bytes.try_into().ok()?;
    Some(PageEvent {
        slot: b[0],
        page: u16::from_le_bytes([b[1], b[2]]),
        start_s: u32::from_le_bytes([b[3], b[4], b[5], b[6]]),
        duration_s: u32::from_le_bytes([b[7], b[8], b[9], b[10]]),
    })
}

/// What to change in the flash queue to match the bookmark's pending events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogDiff {
    /// Remove this many events from the front of the queue.
    pub pop: usize,
    /// Then append `pending[push_from..]`.
    pub push_from: usize,
}

impl LogDiff {
    pub fn is_empty(&self, pending: &[PageEvent]) -> bool {
        self.pop == 0 && self.push_from >= pending.len()
    }
}

/// What the flash queue holds: its length and the newest start time ever written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoredLog {
    len: usize,
    last_start_s: Option<u32>,
}

impl StoredLog {
    /// The queue as read back at boot (`events` oldest first).
    pub fn from_events(events: impl IntoIterator<Item = PageEvent>) -> Self {
        let mut log = Self::default();
        for event in events {
            log.record(&event);
        }
        log
    }

    /// Count one more event read back from the queue (oldest first).
    pub fn record(&mut self, event: &PageEvent) {
        self.len += 1;
        self.last_start_s = Some(event.start_s);
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The changes that turn the stored queue into `pending`.
    pub fn diff(&self, pending: &[PageEvent]) -> LogDiff {
        // Pending events up to the newest stored start are already in flash.
        let push_from = match self.last_start_s {
            None => 0,
            Some(last) => pending.partition_point(|e| e.start_s <= last),
        };
        LogDiff { pop: self.len.saturating_sub(push_from), push_from }
    }

    /// Record that `diff` was written for `pending`.
    pub fn apply(&mut self, diff: LogDiff, pending: &[PageEvent]) {
        self.len = self.len - diff.pop.min(self.len) + pending.len().saturating_sub(diff.push_from);
        if let Some(newest) = pending.last()
            && pending.len() > diff.push_from
        {
            self.last_start_s = Some(newest.start_s);
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::collections::VecDeque;
    use std::vec::Vec;

    use super::*;
    use crate::Bookmark;
    use crate::bookmark::{Display, Input, Screen, Transmitter};

    struct Nop;
    impl Display for Nop {
        fn show(&mut self, _: &Screen) {}
    }
    impl Transmitter for Nop {
        type Error = ();
        fn send(&mut self, _: &[u8]) -> Result<(), ()> {
            Ok(())
        }
    }

    #[test]
    fn header_round_trips() {
        let saved = Saved { pages: [1, 250, 9999, 7], slot: 3, page_since_s: 123_456, resets: 2, dropped: 300, events: &[] };
        assert_eq!(decode_header(&encode_header(&saved)), Some(saved));
    }

    #[test]
    fn foreign_header_is_ignored() {
        assert_eq!(decode_header(&[0xff; HEADER_LEN]), None);
        assert_eq!(decode_header(&[FORMAT; 3]), None);
        let mut bytes = encode_header(&Saved { pages: [0, 60000, 1, 1], slot: 9, page_since_s: 0, resets: 0, dropped: 0, events: &[] });
        let saved = decode_header(&bytes).unwrap();
        assert_eq!((saved.pages, saved.slot), ([1, MAX_PAGE, 1, 1], 1), "out-of-range values clamped");
        bytes[0] = FORMAT + 1;
        assert_eq!(decode_header(&bytes), None);
    }

    #[test]
    fn bond_round_trips() {
        let bond = BondRecord {
            peer_addr_kind: 1,
            peer_addr: [1, 2, 3, 4, 5, 0xC6],
            peer_irk: Some(0x0011_2233_4455_6677_8899_aabb_ccdd_eeff),
            ltk: u128::MAX - 7,
            authenticated: true,
        };
        assert_eq!(decode_bond(&encode_bond(&bond)), Some(bond));
        let no_irk = BondRecord { peer_irk: None, authenticated: false, ..bond };
        assert_eq!(decode_bond(&encode_bond(&no_irk)), Some(no_irk));
    }

    #[test]
    fn foreign_bond_is_ignored() {
        let mut bytes = encode_bond(&BondRecord { peer_addr_kind: 0, peer_addr: [0; 6], peer_irk: None, ltk: 1, authenticated: true });
        assert_eq!(decode_bond(&bytes[..BOND_LEN - 1]), None);
        assert_eq!(decode_bond(&[0xff; BOND_LEN]), None, "erased flash");
        bytes[0] = BOND_FORMAT + 1;
        assert_eq!(decode_bond(&bytes), None);
        assert_ne!(BOND_LEN, HEADER_LEN, "header and bond records cannot be confused");
    }

    #[test]
    fn event_round_trips() {
        let e = PageEvent { slot: 2, page: 345, start_s: 0x0102_0304, duration_s: 600 };
        assert_eq!(decode_event(&encode_event(&e)), Some(e));
        assert_eq!(decode_event(&[0; 10]), None);
    }

    /// A fake flash queue driven by `StoredLog`, checked against the bookmark after every input.
    struct Flash {
        queue: VecDeque<[u8; EVENT_LEN]>,
        header: [u8; HEADER_LEN],
        stored: StoredLog,
        writes: usize,
    }

    impl Flash {
        fn new<const N: usize>(bm: &Bookmark<N>) -> Self {
            let mut f = Self { queue: VecDeque::new(), header: [0; HEADER_LEN], stored: StoredLog::default(), writes: 0 };
            f.save(bm);
            f.writes = 0;
            f
        }

        fn save<const N: usize>(&mut self, bm: &Bookmark<N>) {
            let pending = bm.pending();
            let diff = self.stored.diff(pending);
            for _ in 0..diff.pop {
                self.queue.pop_front().unwrap();
                self.writes += 1;
            }
            for e in &pending[diff.push_from..] {
                self.queue.push_back(encode_event(e));
                self.writes += 1;
            }
            self.stored.apply(diff, pending);
            self.header = encode_header(&bm.saved());
            assert_eq!(self.stored.len(), self.queue.len());
        }

        fn events(&self) -> Vec<PageEvent> {
            self.queue.iter().map(|b| decode_event(b).unwrap()).collect()
        }

        fn reboot<const N: usize>(&self) -> (Bookmark<N>, StoredLog) {
            let header = decode_header(&self.header).unwrap();
            let mut bm = Bookmark::<N>::after_reset(&header);
            for e in self.events() {
                bm.restore_event(e);
            }
            (bm, StoredLog::from_events(self.events()))
        }
    }

    #[test]
    fn flash_tracks_the_log_with_one_write_per_turn() {
        let mut bm = Bookmark::<8>::new(0);
        let mut flash = Flash::new(&bm);
        for t in 1..=5 {
            bm.handle(Input::Up, t * 10, &mut Nop, &mut Nop);
            flash.save(&bm);
            assert_eq!(flash.events(), bm.pending());
        }
        assert_eq!(flash.writes, 5, "one append per page turn");

        bm.handle(Input::Sync, 55, &mut Nop, &mut Nop);
        flash.save(&bm);
        bm.handle(Input::Acked { count: 4 }, 56, &mut Nop, &mut Nop);
        flash.save(&bm);
        assert_eq!(flash.events(), bm.pending());
        assert_eq!(flash.events().len(), 2);

        bm.handle(Input::Acked { count: 2 }, 57, &mut Nop, &mut Nop);
        flash.save(&bm);
        assert!(flash.events().is_empty());
        bm.handle(Input::Up, 70, &mut Nop, &mut Nop);
        flash.save(&bm);
        assert_eq!(flash.events(), bm.pending(), "appends continue after the queue emptied");
    }

    #[test]
    fn flash_follows_overflow_and_reboots() {
        let mut bm = Bookmark::<3>::new(0);
        let mut flash = Flash::new(&bm);
        for t in 1..=7 {
            bm.handle(Input::Up, t * 10, &mut Nop, &mut Nop);
            flash.save(&bm);
            assert_eq!(flash.events(), bm.pending());
        }
        assert_eq!(bm.screen().dropped, 4);

        let (mut after, stored) = flash.reboot::<3>();
        flash.stored = stored;
        assert_eq!(after.pending(), bm.pending());
        assert_eq!(after.pages(), bm.pages());
        assert_eq!(after.screen().dropped, 4);
        assert_eq!(after.saved().resets, 1);
        let now = after.clock_floor() + 5;
        after.handle(Input::Down, now, &mut Nop, &mut Nop);
        flash.save(&after);
        assert_eq!(flash.events(), after.pending());
    }

    #[test]
    fn unchanged_log_means_no_writes() {
        let mut bm = Bookmark::<8>::new(0);
        let mut flash = Flash::new(&bm);
        bm.handle(Input::Up, 10, &mut Nop, &mut Nop);
        flash.save(&bm);
        let diff = flash.stored.diff(bm.pending());
        assert!(diff.is_empty(bm.pending()));
        bm.handle(Input::Down, 10, &mut Nop, &mut Nop);
        assert!(flash.stored.diff(bm.pending()).is_empty(bm.pending()), "a turn in the same second logs nothing");
    }
}
