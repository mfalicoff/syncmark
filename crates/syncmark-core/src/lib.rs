//! Hardware-independent SyncMark logic, shared by the firmware and the phone companion.
//!
//! - [`bookmark`]: the button state machine and its page-event log.
//! - [`protocol`]: the frames the bookmark sends to the companion over BLE.
//!
//! The companion's software-only "virtual bookmark" runs this same state machine, so both
//! products produce identical page events.
#![no_std]

pub mod bookmark;
pub mod protocol;

pub use bookmark::{Bookmark, Display, Input, PageEvent, Saved, Screen, SyncStatus, Transmitter};

/// Number of book slots a bookmark holds.
pub const SLOTS: usize = 4;

/// Highest page number the bookmark will count to.
pub const MAX_PAGE: u16 = 9999;
