//! Frames sent from the bookmark to the companion (one BLE notification each).
//!
//! All integers are little-endian. Every frame starts with `[VERSION, kind]`.
//!
//! - Status (`kind = 1`): `slot u8, pages [u16; SLOTS], now_s u32, pending u16, dropped u16,
//!   resets u8, battery_mv u16`
//! - Events (`kind = 2`): `count u8`, then `count` events of `slot u8, page u16, start_s u32, duration_s u32`
//!
//! A sync is one Status frame followed by Events frames holding the `pending` events in order.
//! An Events frame may hold fewer than [`EVENTS_PER_FRAME`] events (e.g. on a link with a small
//! ATT MTU, see [`events_per_frame`]); the companion only counts events.
//!
//! The companion answers with one [`Control`] message (a GATT write, same `[VERSION, kind]`
//! header, kinds distinct from the frames above):
//!
//! - Ack (`kind = 3`): `count u16`: the companion stored the first `count` events.
//! - SyncFailed (`kind = 4`): no body; the companion could not take the sync.
//!
//! Before that answer it may write, per slot, a [`Title`] (`kind = 5`) and a [`RemotePage`]
//! (`kind = 6`: `slot u8, page u16`, where the ebook is, as a paper page; 0 = unknown).

use crate::SLOTS;
use crate::bookmark::{Input, PageEvent};

/// Version 2 added `resets` and `battery_mv` to Status.
pub const VERSION: u8 = 2;
/// Largest frame; fits the 244-byte payload of a 247-byte BLE ATT MTU.
pub const MAX_FRAME: usize = 244;
const KIND_STATUS: u8 = 1;
const KIND_EVENTS: u8 = 2;
const KIND_ACK: u8 = 3;
const KIND_SYNC_FAILED: u8 = 4;
const KIND_TITLE: u8 = 5;
const KIND_REMOTE_PAGE: u8 = 6;
const EVENT_LEN: usize = 11;
const EVENTS_HEADER: usize = 3;
pub const EVENTS_PER_FRAME: usize = (MAX_FRAME - EVENTS_HEADER) / EVENT_LEN;
/// Length of a Status frame, the smallest notification payload a sync needs.
pub const STATUS_LEN: usize = 2 + 1 + 2 * SLOTS + 4 + 2 + 2 + 1 + 2;
/// Longest book title a [`Title`] carries, in characters.
pub const TITLE_MAX: usize = 40;
/// Longest message the companion writes to the bookmark's control characteristic: a [`Title`]
/// (a [`Control`] takes at most 4 bytes).
pub const MAX_CONTROL: usize = 3 + TITLE_MAX;

/// How many events fit in one Events frame when a notification carries at most `max_payload`
/// bytes (ATT MTU - 3). `None` if not even a Status frame fits.
pub fn events_per_frame(max_payload: usize) -> Option<usize> {
    if max_payload < STATUS_LEN {
        return None;
    }
    Some(((max_payload.min(MAX_FRAME) - EVENTS_HEADER) / EVENT_LEN).max(1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub slot: u8,
    pub pages: [u16; SLOTS],
    /// The bookmark's clock (seconds since boot) when the frame was sent. The companion
    /// subtracts this from its own wall clock to place every event in real time.
    pub now_s: u32,
    pub pending: u16,
    pub dropped: u16,
    /// Clock restarts since the last acknowledged sync. When non-zero, events recorded before
    /// the reset are placed too late by however long the bookmark was off.
    pub resets: u8,
    /// Battery voltage in millivolts, 0 if unknown.
    pub battery_mv: u16,
}

impl Status {
    pub fn encode<'a>(&self, buf: &'a mut [u8; MAX_FRAME]) -> &'a [u8] {
        buf[0] = VERSION;
        buf[1] = KIND_STATUS;
        buf[2] = self.slot;
        let mut i = 3;
        for page in self.pages {
            buf[i..i + 2].copy_from_slice(&page.to_le_bytes());
            i += 2;
        }
        buf[i..i + 4].copy_from_slice(&self.now_s.to_le_bytes());
        buf[i + 4..i + 6].copy_from_slice(&self.pending.to_le_bytes());
        buf[i + 6..i + 8].copy_from_slice(&self.dropped.to_le_bytes());
        buf[i + 8] = self.resets;
        buf[i + 9..i + 11].copy_from_slice(&self.battery_mv.to_le_bytes());
        &buf[..STATUS_LEN]
    }
}

/// Builds one Events frame.
pub struct FrameWriter<'a> {
    buf: &'a mut [u8; MAX_FRAME],
    count: usize,
}

impl<'a> FrameWriter<'a> {
    pub fn events(buf: &'a mut [u8; MAX_FRAME]) -> Self {
        buf[0] = VERSION;
        buf[1] = KIND_EVENTS;
        Self { buf, count: 0 }
    }

    /// Add an event. Panics past [`EVENTS_PER_FRAME`].
    pub fn push(&mut self, e: &PageEvent) {
        assert!(self.count < EVENTS_PER_FRAME, "events frame is full");
        let i = EVENTS_HEADER + self.count * EVENT_LEN;
        self.buf[i] = e.slot;
        self.buf[i + 1..i + 3].copy_from_slice(&e.page.to_le_bytes());
        self.buf[i + 3..i + 7].copy_from_slice(&e.start_s.to_le_bytes());
        self.buf[i + 7..i + 11].copy_from_slice(&e.duration_s.to_le_bytes());
        self.count += 1;
    }

    pub fn finish(self) -> &'a [u8] {
        self.buf[2] = self.count as u8;
        &self.buf[..EVENTS_HEADER + self.count * EVENT_LEN]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    TooShort,
    UnsupportedVersion(u8),
    UnknownKind(u8),
    BadLength,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    Status(Status),
    Events(Events<'a>),
}

/// The events of one Events frame, decoded lazily.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Events<'a>(&'a [u8]);

impl<'a> Events<'a> {
    pub fn len(&self) -> usize {
        self.0.len() / EVENT_LEN
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = PageEvent> + 'a {
        self.0.as_chunks::<EVENT_LEN>().0.iter().map(|c| PageEvent {
            slot: c[0],
            page: u16::from_le_bytes([c[1], c[2]]),
            start_s: u32::from_le_bytes([c[3], c[4], c[5], c[6]]),
            duration_s: u32::from_le_bytes([c[7], c[8], c[9], c[10]]),
        })
    }
}

pub fn decode(frame: &[u8]) -> Result<Frame<'_>, DecodeError> {
    let [version, kind, ..] = *frame else { return Err(DecodeError::TooShort) };
    if version != VERSION {
        return Err(DecodeError::UnsupportedVersion(version));
    }
    match kind {
        KIND_STATUS => {
            if frame.len() != STATUS_LEN {
                return Err(DecodeError::BadLength);
            }
            let u16_at = |i: usize| u16::from_le_bytes([frame[i], frame[i + 1]]);
            let mut pages = [0u16; SLOTS];
            for (n, page) in pages.iter_mut().enumerate() {
                *page = u16_at(3 + 2 * n);
            }
            let i = 3 + 2 * SLOTS;
            Ok(Frame::Status(Status {
                slot: frame[2],
                pages,
                now_s: u32::from_le_bytes([frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]),
                pending: u16_at(i + 4),
                dropped: u16_at(i + 6),
                resets: frame[i + 8],
                battery_mv: u16_at(i + 9),
            }))
        }
        KIND_EVENTS => {
            let count = *frame.get(2).ok_or(DecodeError::TooShort)? as usize;
            let body = &frame[EVENTS_HEADER..];
            if count > EVENTS_PER_FRAME || body.len() != count * EVENT_LEN {
                return Err(DecodeError::BadLength);
            }
            Ok(Frame::Events(Events(body)))
        }
        other => Err(DecodeError::UnknownKind(other)),
    }
}

/// A message from the companion to the bookmark, written to the bookmark's control
/// characteristic after a sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// The companion stored the first `count` events of the sync.
    Ack { count: u16 },
    /// The companion could not take the sync; the bookmark keeps everything.
    SyncFailed,
}

impl Control {
    pub fn encode<'a>(&self, buf: &'a mut [u8; MAX_CONTROL]) -> &'a [u8] {
        buf[0] = VERSION;
        match *self {
            Control::Ack { count } => {
                buf[1] = KIND_ACK;
                buf[2..4].copy_from_slice(&count.to_le_bytes());
                &buf[..4]
            }
            Control::SyncFailed => {
                buf[1] = KIND_SYNC_FAILED;
                &buf[..2]
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let [version, kind, ref body @ ..] = *bytes else { return Err(DecodeError::TooShort) };
        if version != VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        match (kind, body) {
            (KIND_ACK, &[lo, hi]) => Ok(Control::Ack { count: u16::from_le_bytes([lo, hi]) }),
            (KIND_SYNC_FAILED, []) => Ok(Control::SyncFailed),
            (KIND_ACK | KIND_SYNC_FAILED, _) => Err(DecodeError::BadLength),
            (other, _) => Err(DecodeError::UnknownKind(other)),
        }
    }

    /// The bookmark input this message stands for.
    pub fn input(self) -> Input {
        match self {
            Control::Ack { count } => Input::Acked { count },
            Control::SyncFailed => Input::SyncFailed,
        }
    }
}

/// The title of the book in one slot, written by the companion to the bookmark's control
/// characteristic before its [`Control`] answer, so the bookmark can show it. Printable ASCII
/// only (the bookmark's font); an empty title means the slot has no book.
///
/// Layout: version, kind, slot, then the title's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Title {
    pub slot: u8,
    len: u8,
    bytes: [u8; TITLE_MAX],
}

impl Title {
    pub const fn empty(slot: u8) -> Self {
        Self { slot, len: 0, bytes: [0; TITLE_MAX] }
    }

    /// `text` reduced to what the bookmark's ASCII font can show: curly quotes and dashes become
    /// their ASCII forms, any other non-ASCII character `?`, runs of whitespace one space, and
    /// the result is cut to [`TITLE_MAX`] characters.
    pub fn new(slot: u8, text: &str) -> Self {
        let mut title = Self::empty(slot);
        let mut last_space = true;
        for c in text.chars() {
            if usize::from(title.len) == TITLE_MAX {
                break;
            }
            let b = match c {
                c if c.is_whitespace() => b' ',
                c if c.is_ascii() && !c.is_ascii_control() => c as u8,
                '\u{2018}' | '\u{2019}' => b'\'',
                '\u{201c}' | '\u{201d}' => b'"',
                '\u{2013}' | '\u{2014}' => b'-',
                _ => b'?',
            };
            if b == b' ' && last_space {
                continue;
            }
            last_space = b == b' ';
            title.bytes[usize::from(title.len)] = b;
            title.len += 1;
        }
        // Bytes past `len` stay zero, so equal titles compare equal.
        while title.len > 0 && title.bytes[usize::from(title.len) - 1] == b' ' {
            title.len -= 1;
            title.bytes[usize::from(title.len)] = 0;
        }
        title
    }

    pub fn as_str(&self) -> &str {
        // Only printable ASCII is ever stored.
        core::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn encode<'a>(&self, buf: &'a mut [u8; MAX_CONTROL]) -> &'a [u8] {
        let len = usize::from(self.len);
        buf[0] = VERSION;
        buf[1] = KIND_TITLE;
        buf[2] = self.slot;
        buf[3..3 + len].copy_from_slice(&self.bytes[..len]);
        &buf[..3 + len]
    }

    /// A Title message; [`DecodeError::UnknownKind`] for any other message (try [`Control`]).
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let [version, kind, ref body @ ..] = *bytes else { return Err(DecodeError::TooShort) };
        if version != VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        if kind != KIND_TITLE {
            return Err(DecodeError::UnknownKind(kind));
        }
        let [slot, ref text @ ..] = *body else { return Err(DecodeError::TooShort) };
        if usize::from(slot) >= SLOTS || text.len() > TITLE_MAX || !text.iter().all(|b| (0x20..0x7f).contains(b)) {
            return Err(DecodeError::BadLength);
        }
        let mut title = Self::empty(slot);
        title.bytes[..text.len()].copy_from_slice(text);
        title.len = text.len() as u8;
        Ok(title)
    }
}

/// Where the ebook is for one slot, as a paper page of that slot's book: what the companion
/// learned from the server during the sync. Written to the control characteristic after the
/// slot's [`Title`] and before the [`Control`] answer, one per assigned slot. The bookmark shows
/// "ebook ahead" while `page` is past its own page for that slot; `page == 0` means unknown and
/// clears it.
///
/// Layout (5 bytes): version, kind 6, slot u8, page u16 little-endian.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemotePage {
    pub slot: u8,
    pub page: u16,
}

impl RemotePage {
    pub const LEN: usize = 5;

    pub fn encode<'a>(&self, buf: &'a mut [u8; MAX_CONTROL]) -> &'a [u8] {
        buf[0] = VERSION;
        buf[1] = KIND_REMOTE_PAGE;
        buf[2] = self.slot;
        buf[3..5].copy_from_slice(&self.page.to_le_bytes());
        &buf[..Self::LEN]
    }

    /// A RemotePage message; [`DecodeError::UnknownKind`] for any other message.
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let [version, kind, ref body @ ..] = *bytes else { return Err(DecodeError::TooShort) };
        if version != VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        if kind != KIND_REMOTE_PAGE {
            return Err(DecodeError::UnknownKind(kind));
        }
        match *body {
            [slot, lo, hi] if usize::from(slot) < SLOTS => Ok(Self { slot, page: u16::from_le_bytes([lo, hi]) }),
            _ => Err(DecodeError::BadLength),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_page_round_trips_and_keeps_apart() {
        let mut buf = [0; MAX_CONTROL];
        let m = RemotePage { slot: 2, page: 0x0143 };
        let bytes = m.encode(&mut buf).to_vec();
        assert_eq!(bytes, [VERSION, KIND_REMOTE_PAGE, 2, 0x43, 0x01]);
        assert_eq!(RemotePage::decode(&bytes), Ok(m));
        let zero = RemotePage { slot: 0, page: 0 };
        assert_eq!(RemotePage::decode(zero.encode(&mut buf)), Ok(zero));
        assert_eq!(Control::decode(&bytes), Err(DecodeError::UnknownKind(KIND_REMOTE_PAGE)));
        assert_eq!(Title::decode(&bytes), Err(DecodeError::UnknownKind(KIND_REMOTE_PAGE)));
        let title = Title::new(0, "Dune").encode(&mut buf).to_vec();
        assert_eq!(RemotePage::decode(&title), Err(DecodeError::UnknownKind(KIND_TITLE)));
        assert_eq!(RemotePage::decode(&[VERSION, KIND_REMOTE_PAGE, 4, 1, 0]), Err(DecodeError::BadLength), "slot out of range");
        assert_eq!(RemotePage::decode(&[VERSION, KIND_REMOTE_PAGE, 0, 1]), Err(DecodeError::BadLength));
        assert_eq!(RemotePage::decode(&[VERSION, KIND_REMOTE_PAGE, 0, 1, 0, 0]), Err(DecodeError::BadLength));
        assert_eq!(RemotePage::decode(&[1, KIND_REMOTE_PAGE, 0, 1, 0]), Err(DecodeError::UnsupportedVersion(1)));
    }

    #[test]
    fn title_round_trips_and_is_reduced_to_ascii() {
        let t = Title::new(2, "  The  Will\tof the Many  ");
        assert_eq!(t.as_str(), "The Will of the Many");
        let mut buf = [0; MAX_CONTROL];
        let bytes = t.encode(&mut buf);
        assert_eq!(&bytes[..3], &[VERSION, KIND_TITLE, 2]);
        assert_eq!(Title::decode(bytes), Ok(t));
        assert_eq!(Title::new(0, "Caf\u{e9} \u{2014} L\u{2019}\u{e9}t\u{e9}").as_str(), "Caf? - L'?t?");
        let long = Title::new(0, &"x".repeat(100));
        assert_eq!(long.as_str().len(), TITLE_MAX);
        assert_eq!(Title::decode(long.encode(&mut buf)), Ok(long));
        assert!(Title::new(1, "").is_empty());
        assert_eq!(Title::decode(Title::empty(3).encode(&mut buf)), Ok(Title::empty(3)));
    }

    #[test]
    fn title_and_control_keep_apart() {
        let mut buf = [0; MAX_CONTROL];
        let ack = Control::Ack { count: 3 }.encode(&mut buf).to_vec();
        assert_eq!(Title::decode(&ack), Err(DecodeError::UnknownKind(KIND_ACK)));
        let title = Title::new(0, "Dune").encode(&mut buf).to_vec();
        assert_eq!(Control::decode(&title), Err(DecodeError::UnknownKind(KIND_TITLE)));
        assert_eq!(Title::decode(&[VERSION, KIND_TITLE, 4]), Err(DecodeError::BadLength), "slot out of range");
        assert_eq!(Title::decode(&[VERSION, KIND_TITLE, 0, 0x07]), Err(DecodeError::BadLength), "control character");
    }

    #[test]
    fn status_round_trips() {
        let s = Status { slot: 2, pages: [1, 250, 9999, 7], now_s: 123_456, pending: 42, dropped: 3, resets: 2, battery_mv: 3700 };
        let mut buf = [0; MAX_FRAME];
        let bytes = s.encode(&mut buf);
        assert_eq!(decode(bytes), Ok(Frame::Status(s)));
    }

    #[test]
    fn full_events_frame_round_trips_within_mtu() {
        let mut buf = [0; MAX_FRAME];
        let mut w = FrameWriter::events(&mut buf);
        for n in 0..EVENTS_PER_FRAME as u32 {
            w.push(&PageEvent { slot: (n % 4) as u8, page: n as u16 + 1, start_s: n * 60, duration_s: 59 });
        }
        let bytes = w.finish();
        assert!(bytes.len() <= MAX_FRAME);
        let Ok(Frame::Events(ev)) = decode(bytes) else { panic!() };
        assert_eq!(ev.len(), EVENTS_PER_FRAME);
        assert_eq!(ev.iter().nth(5).unwrap(), PageEvent { slot: 1, page: 6, start_s: 300, duration_s: 59 });
    }

    #[test]
    fn rejects_bad_frames() {
        assert_eq!(decode(&[]), Err(DecodeError::TooShort));
        assert_eq!(decode(&[9, 1]), Err(DecodeError::UnsupportedVersion(9)));
        assert_eq!(decode(&[VERSION, 7]), Err(DecodeError::UnknownKind(7)));
        assert_eq!(decode(&[VERSION, KIND_STATUS, 0]), Err(DecodeError::BadLength));
        assert_eq!(decode(&[VERSION, KIND_EVENTS, 2, 0, 0]), Err(DecodeError::BadLength));
    }

    #[test]
    fn control_messages_round_trip() {
        for msg in [Control::Ack { count: 0 }, Control::Ack { count: 4096 }, Control::Ack { count: u16::MAX }, Control::SyncFailed] {
            let mut buf = [0; MAX_CONTROL];
            let bytes = msg.encode(&mut buf);
            assert_eq!(Control::decode(bytes), Ok(msg));
        }
        let mut buf = [0; MAX_CONTROL];
        assert_eq!(Control::Ack { count: 0x0102 }.encode(&mut buf), &[VERSION, KIND_ACK, 0x02, 0x01]);
        assert_eq!(Control::Ack { count: 7 }.input(), Input::Acked { count: 7 });
        assert_eq!(Control::SyncFailed.input(), Input::SyncFailed);
    }

    #[test]
    fn rejects_bad_control_messages() {
        assert_eq!(Control::decode(&[VERSION]), Err(DecodeError::TooShort));
        assert_eq!(Control::decode(&[1, KIND_ACK, 0, 0]), Err(DecodeError::UnsupportedVersion(1)));
        assert_eq!(Control::decode(&[VERSION, KIND_ACK, 0]), Err(DecodeError::BadLength));
        assert_eq!(Control::decode(&[VERSION, KIND_SYNC_FAILED, 0]), Err(DecodeError::BadLength));
        assert_eq!(Control::decode(&[VERSION, KIND_STATUS, 0, 0]), Err(DecodeError::UnknownKind(KIND_STATUS)));
        // Frames and control messages never share a kind.
        assert_eq!(decode(&[VERSION, KIND_ACK, 0, 0]), Err(DecodeError::UnknownKind(KIND_ACK)));
    }

    #[test]
    fn events_per_frame_follows_the_mtu() {
        assert_eq!(events_per_frame(20), None, "default ATT MTU 23 cannot carry a status frame");
        assert_eq!(events_per_frame(STATUS_LEN), Some(1));
        assert_eq!(events_per_frame(244), Some(EVENTS_PER_FRAME));
        assert_eq!(events_per_frame(512), Some(EVENTS_PER_FRAME), "never above MAX_FRAME");
        assert_eq!(events_per_frame(100), Some(8));
    }
}
