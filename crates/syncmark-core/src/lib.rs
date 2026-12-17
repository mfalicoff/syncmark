//! Hardware-independent SyncMark logic, shared by the firmware and the phone companion.
//!
//! - [`bookmark`]: the button state machine and its page-event log.
//! - [`protocol`]: the frames the bookmark sends to the companion over BLE, and the companion's
//!   control messages back.
//! - [`buttons`]: debounced button edges to inputs (short / long press, auto-repeat).
//! - [`refresh`]: when the e-paper panel needs a full refresh.
//! - [`persist`]: the flash layout of the saved state (and the bond), and the minimal writes to keep it.
//! - [`layout`]: where the firmware and the saved state sit in flash on each board, and the checks
//!   that keep the storage away from the bootloader.
//! - [`pairing`]: which BLE connections may sync (bonded phone only; pairing mode).
//! - [`esp_partition`]: the ESP-IDF partition table, checked by the ESP32-C3 firmware (Xteink X4)
//!   before it writes its storage.
//! - [`ladder`]: the Xteink X4's resistor-ladder buttons (ADC readings to pressed buttons).
//!
//! The companion's software-only "virtual bookmark" runs this same state machine, so both
//! products produce identical page events.
#![no_std]

pub mod bookmark;
pub mod buttons;
pub mod esp_partition;
pub mod ladder;
pub mod layout;
pub mod pairing;
pub mod persist;
pub mod protocol;
pub mod refresh;

pub use bookmark::{Bookmark, Display, Input, PageEvent, Saved, Screen, SyncSession, SyncStatus, Transmitter};

/// Number of book slots a bookmark holds.
pub const SLOTS: usize = 4;

/// Highest page number the bookmark will count to.
pub const MAX_PAGE: u16 = 9999;
