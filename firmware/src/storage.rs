//! The bookmark in internal flash, with wear levelling (`sequential-storage`).
//!
//! Layout and diffing live in `syncmark_core::persist` (tested on the host):
//!
//! - a [`QueueStorage`] of page events (11 bytes each): a page turn appends one, an Ack pops
//!   the acknowledged ones (or erases the queue when all were acknowledged);
//! - a [`MapStorage`] holding one header record (pages, slot, `page_since_s`, resets, dropped),
//!   rewritten when it changes.
//!
//! Both rotate through their pages, so every page is erased about equally often. On the DK the
//! flash goes through `nrf-mpsl`'s `Flash`, which schedules each write and erase between radio
//! events.

use embassy_embedded_hal::flash::partition::Partition;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embedded_storage_async::nor_flash::MultiwriteNorFlash;
use sequential_storage::cache::Cache;
use sequential_storage::cache::Uncached;
use sequential_storage::cache::page_pointers::ArrayPagePointers;
use sequential_storage::cache::page_states::ArrayPageStates;
use sequential_storage::map::{MapConfig, MapStorage};
use sequential_storage::queue::{QueueConfig, QueueStorage};
use syncmark_core::persist::{self, HEADER_LEN, LogDiff, StoredLog};
use syncmark_core::{Bookmark, PageEvent, Saved};

/// Must match `memory.x`.
pub const QUEUE_START: u32 = 0x000D_C000;
pub const QUEUE_SIZE: u32 = 128 * 1024;
pub const MAP_START: u32 = QUEUE_START + QUEUE_SIZE;
pub const MAP_SIZE: u32 = 16 * 1024;
const PAGE_SIZE: u32 = 4096;
const QUEUE_PAGES: usize = (QUEUE_SIZE / PAGE_SIZE) as usize;
const HEADER_KEY: u8 = 1;

pub type FlashMutex<F> = Mutex<CriticalSectionRawMutex, F>;
type Part<F> = Partition<'static, CriticalSectionRawMutex, F>;
type QueueCache = Cache<ArrayPageStates<QUEUE_PAGES>, ArrayPagePointers<QUEUE_PAGES>, Uncached, ()>;
type MapCache = Cache<Uncached, Uncached, Uncached, u8>;
type StorageError<F> = sequential_storage::Error<<Part<F> as embedded_storage_async::nor_flash::ErrorType>::Error>;

pub struct Storage<F: MultiwriteNorFlash + 'static> {
    queue: QueueStorage<Part<F>, QueueCache>,
    map: MapStorage<u8, Part<F>, MapCache>,
    stored: StoredLog,
    header: Option<[u8; HEADER_LEN]>,
    buf: [u8; 32],
}

/// Short error names for logs.
fn err<E>(e: &sequential_storage::Error<E>) -> &'static str {
    use sequential_storage::Error::*;
    match e {
        Storage { .. } => "flash",
        FullStorage => "full",
        Corrupted { .. } => "corrupted",
        BufferTooBig | BufferTooSmall(_) => "buffer",
        SerializationError(_) => "serialization",
        _ => "other",
    }
}

impl<F: MultiwriteNorFlash + 'static> Storage<F> {
    pub fn new(flash: &'static FlashMutex<F>) -> Self {
        let queue_part = Partition::new(flash, QUEUE_START, QUEUE_SIZE);
        let map_part = Partition::new(flash, MAP_START, MAP_SIZE);
        Self {
            queue: QueueStorage::new(
                queue_part,
                QueueConfig::new(0..QUEUE_SIZE),
                Cache::new(ArrayPageStates::new(), ArrayPagePointers::new(), Uncached),
            ),
            map: MapStorage::new(map_part, MapConfig::new(0..MAP_SIZE), Cache::new_uncached()),
            stored: StoredLog::default(),
            header: None,
            buf: [0; 32],
        }
    }

    /// The saved header, if this firmware wrote one.
    pub async fn load_header(&mut self) -> Option<Saved<'static>> {
        match self.map.fetch_item::<&[u8]>(&mut self.buf, &HEADER_KEY).await {
            Ok(Some(bytes)) => {
                let saved = persist::decode_header(bytes);
                if saved.is_some() {
                    self.header = bytes.try_into().ok();
                }
                saved
            }
            Ok(None) => None,
            Err(e) => {
                warn!("storage: header unreadable ({})", err(&e));
                None
            }
        }
    }

    /// Replay the saved events, oldest first, into a bookmark just built with
    /// `Bookmark::after_reset`. Returns how many were read.
    pub async fn load_events<const N: usize>(&mut self, bookmark: &mut Bookmark<N>) -> usize {
        let mut stored = StoredLog::default();
        let result: Result<(), StorageError<F>> = async {
            let mut iter = self.queue.iter().await?;
            while let Some(entry) = iter.next(&mut self.buf).await? {
                if let Some(event) = persist::decode_event(&entry) {
                    bookmark.restore_event(event);
                    stored.record(&event);
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            warn!("storage: event queue unreadable ({}), starting it over", err(&e));
            self.rewrite(bookmark.pending()).await;
            return bookmark.pending().len();
        }
        self.stored = stored;
        stored.len()
    }

    /// Bring flash in line with `bookmark`: queue first, then the header.
    pub async fn save<const N: usize>(&mut self, bookmark: &Bookmark<N>) {
        let pending = bookmark.pending();
        let diff = self.stored.diff(pending);
        if !diff.is_empty(pending) {
            match self.apply(diff, pending).await {
                Ok(()) => self.stored.apply(diff, pending),
                Err(e) => {
                    warn!("storage: queue update failed ({}), rewriting it", err(&e));
                    self.rewrite(pending).await;
                }
            }
        }

        let header = persist::encode_header(&bookmark.saved());
        if self.header != Some(header) {
            match self.map.store_item(&mut self.buf, &HEADER_KEY, &&header[..]).await {
                Ok(()) => self.header = Some(header),
                Err(e) => warn!("storage: header write failed ({})", err(&e)),
            }
        }
    }

    async fn apply(&mut self, diff: LogDiff, pending: &[PageEvent]) -> Result<(), StorageError<F>> {
        if diff.pop > 0 && diff.pop >= self.stored.len() {
            // Everything acknowledged: erasing is far quicker than popping one by one.
            self.queue.erase_all().await?;
        } else {
            for _ in 0..diff.pop {
                self.queue.pop(&mut self.buf).await?;
            }
        }
        for event in &pending[diff.push_from..] {
            self.queue.push(&persist::encode_event(event), false).await?;
        }
        Ok(())
    }

    /// Last resort after an error: erase the queue and write the whole log again.
    async fn rewrite(&mut self, pending: &[PageEvent]) {
        self.stored = StoredLog::default();
        if let Err(e) = self.queue.erase_all().await {
            warn!("storage: erase failed ({})", err(&e));
            return;
        }
        for event in pending {
            if let Err(e) = self.queue.push(&persist::encode_event(event), false).await {
                warn!("storage: rewrite failed ({})", err(&e));
                return;
            }
        }
        self.stored = StoredLog::from_events(pending.iter().copied());
    }
}
