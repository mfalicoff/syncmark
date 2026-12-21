//! SyncMark companion core, shared by the iOS and Android apps.
//!
//! Page events come from either the [`VirtualBookmark`] (software-only product) or SyncMark
//! hardware over BLE. Both arrive as protocol frames, go through [`SyncReceiver`] into the
//! [`Companion`], and leave through the [`Outbox`] to BookOrbit.

pub mod book;
pub mod bookorbit;
pub mod companion;
pub mod epub;
pub mod koreader_hash;
pub mod layout;
pub mod outbox;
pub mod reading;
pub mod virtual_bookmark;

pub use book::{Anchor, Book, BookError, StoryMapping};
pub use bookorbit::{
    BookOrbitClient, BookStats, CatalogBook, CatalogFile, CatalogPage, Cover, Credentials, DeviceInfo, ProgressSync, ProgressUpdate,
    ReadingStatsSync, RemoteProgress, StatsUploadResult, SyncError,
};
pub use companion::{Accepted, Companion, CompletedSync, SyncReceiver, UpdateBookError};
pub use outbox::{FlushReport, Outbox};
pub use reading::{PageStat, ReadingPolicy, Session};
pub use virtual_bookmark::VirtualBookmark;
