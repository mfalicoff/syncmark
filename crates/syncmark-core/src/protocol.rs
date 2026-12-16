//! Frames sent from the bookmark to the companion (one BLE notification each).
//!
//! All integers are little-endian. Every frame starts with `[VERSION, kind]`.
//!
//! - Status (`kind = 1`): `slot u8, pages [u16; SLOTS], now_s u32, pending u16, dropped u16,
//!   resets u8, battery_mv u16`
//! - Events (`kind = 2`): `count u8`, then `count` events of `slot u8, page u16, start_s u32, duration_s u32`
//!
//! A sync is one Status frame followed by Events frames holding the `pending` events in order.

use crate::SLOTS;
use crate::bookmark::PageEvent;

/// Version 2 added `resets` and `battery_mv` to Status.
pub const VERSION: u8 = 2;
/// Largest frame; fits the 244-byte payload of a 247-byte BLE ATT MTU.
pub const MAX_FRAME: usize = 244;
const KIND_STATUS: u8 = 1;
const KIND_EVENTS: u8 = 2;
const EVENT_LEN: usize = 11;
const EVENTS_HEADER: usize = 3;
pub const EVENTS_PER_FRAME: usize = (MAX_FRAME - EVENTS_HEADER) / EVENT_LEN;
const STATUS_LEN: usize = 2 + 1 + 2 * SLOTS + 4 + 2 + 2 + 1 + 2;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
