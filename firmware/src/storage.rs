//! The bookmark in flash, with wear levelling (`sequential-storage`). Shared with firmware-esp
//! (Xteink X4), which compiles this file with `#[path]`: no nRF types here.
//!
//! Layout and diffing live in `syncmark_core::persist` (tested on the host):
//!
//! - a [`QueueStorage`] of page events (11 bytes each): a page turn appends one, an Ack pops
//!   the acknowledged ones (or erases the queue when all were acknowledged);
//! - a [`MapStorage`] holding one header record (pages, slot, `page_since_s`, resets, dropped),
//!   rewritten when it changes, and at most one bond record (the paired phone's keys,
//!   `persist::encode_bond`) under a second key. The header layout is unchanged by pairing.
//!   Per slot, the book's title and where its ebook is (`protocol::Title` / `RemotePage`, as
//!   received) under their own keys.
//!
//! Both rotate through their pages, so every page is erased about equally often. On hardware the
//! flash goes through `nrf-mpsl`'s `Flash`, which schedules each write and erase between radio
//! events. Where the pages are depends on the board (`board::LAYOUT`): the top of flash on the
//! DK, below the UF2 bootloader on the EN04. Every access goes through a `Partition` of exactly
//! the queue or the map, so nothing outside them is ever written or erased.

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
use syncmark_core::persist::{self, BondRecord, HEADER_LEN, LogDiff, StoredLog};
use syncmark_core::protocol::{MAX_CONTROL, RemotePage, Title};
use syncmark_core::{Bookmark, PageEvent, SLOTS, Saved};

use crate::board;

/// The board's flash layout (`syncmark_core::layout`); `memory.x` is generated from the same
/// constants, so the image can never grow into these pages.
pub const QUEUE_START: u32 = board::LAYOUT.queue.start;
pub const QUEUE_SIZE: u32 = board::LAYOUT.queue.len();
pub const MAP_START: u32 = board::LAYOUT.map.start;
pub const MAP_SIZE: u32 = board::LAYOUT.map.len();
const PAGE_SIZE: u32 = syncmark_core::layout::PAGE;
const QUEUE_PAGES: usize = (QUEUE_SIZE / PAGE_SIZE) as usize;
const HEADER_KEY: u8 = 1;
const BOND_KEY: u8 = 2;
/// One map item per slot: the book's title (`TITLE_KEY + slot`).
const TITLE_KEY: u8 = 16;
/// One map item per slot: where its ebook is, as a paper page (`EBOOK_KEY + slot`).
const EBOOK_KEY: u8 = 24;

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
    /// Big enough for the largest map item (a title, `protocol::MAX_CONTROL`) plus
    /// sequential-storage's overhead.
    buf: [u8; 64],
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
            buf: [0; 64],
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

    /// The paired phone, if any.
    pub async fn load_bond(&mut self) -> Option<BondRecord> {
        match self.map.fetch_item::<&[u8]>(&mut self.buf, &BOND_KEY).await {
            Ok(Some(bytes)) => persist::decode_bond(bytes),
            Ok(None) => None,
            Err(e) => {
                warn!("storage: bond unreadable ({})", err(&e));
                None
            }
        }
    }

    /// Remember the paired phone (replacing any other).
    pub async fn save_bond(&mut self, bond: &BondRecord) {
        let bytes = persist::encode_bond(bond);
        if let Err(e) = self.map.store_item(&mut self.buf, &BOND_KEY, &&bytes[..]).await {
            warn!("storage: bond write failed ({})", err(&e));
        }
    }

    /// Forget the paired phone.
    pub async fn clear_bond(&mut self) {
        if let Err(e) = self.map.remove_item(&mut self.buf, &BOND_KEY).await {
            warn!("storage: bond erase failed ({})", err(&e));
        }
    }

    /// The book titles the companion sent, per slot (empty where none).
    pub async fn load_titles(&mut self) -> [Title; SLOTS] {
        let mut titles = core::array::from_fn(|slot| Title::empty(slot as u8));
        for (slot, title) in titles.iter_mut().enumerate() {
            match self.map.fetch_item::<&[u8]>(&mut self.buf, &(TITLE_KEY + slot as u8)).await {
                Ok(Some(bytes)) => {
                    if let Ok(saved) = Title::decode(bytes) {
                        *title = saved;
                    }
                }
                Ok(None) => {}
                Err(e) => warn!("storage: title unreadable ({})", err(&e)),
            }
        }
        titles
    }

    /// Remember a slot's title (stored as its protocol message; removed when empty).
    pub async fn save_title(&mut self, title: &Title) {
        let key = TITLE_KEY + title.slot;
        let result = if title.is_empty() {
            self.map.remove_item(&mut self.buf, &key).await
        } else {
            let mut msg = [0u8; MAX_CONTROL];
            let bytes = title.encode(&mut msg);
            self.map.store_item(&mut self.buf, &key, &bytes).await
        };
        if let Err(e) = result {
            warn!("storage: title write failed ({})", err(&e));
        }
    }

    /// Where each slot's ebook was at the last sync, as a paper page (0 where not known).
    pub async fn load_ebook_pages(&mut self) -> [u16; SLOTS] {
        let mut pages = [0; SLOTS];
        for (slot, page) in pages.iter_mut().enumerate() {
            match self.map.fetch_item::<&[u8]>(&mut self.buf, &(EBOOK_KEY + slot as u8)).await {
                Ok(Some(bytes)) => {
                    if let Ok(saved) = RemotePage::decode(bytes) {
                        *page = saved.page;
                    }
                }
                Ok(None) => {}
                Err(e) => warn!("storage: ebook page unreadable ({})", err(&e)),
            }
        }
        pages
    }

    /// Remember a slot's ebook page (stored as its protocol message; removed when 0).
    pub async fn save_ebook_page(&mut self, remote: &RemotePage) {
        let key = EBOOK_KEY + remote.slot;
        let result = if remote.page == 0 {
            self.map.remove_item(&mut self.buf, &key).await
        } else {
            let mut msg = [0u8; MAX_CONTROL];
            let bytes = remote.encode(&mut msg);
            self.map.store_item(&mut self.buf, &key, &bytes).await
        };
        if let Err(e) = result {
            warn!("storage: ebook page write failed ({})", err(&e));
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
