//! The API the Flutter app calls. Everything here is translated to Dart by
//! `flutter_rust_bridge_codegen generate`.
//!
//! Credentials stay in Dart (Keychain / Keystore) and are passed in per call as [`Connection`];
//! only reading data is saved in the state file.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use flutter_rust_bridge::frb;
use serde::{Deserialize, Serialize};
use syncmark_companion::virtual_bookmark::VirtualBookmarkState;
use syncmark_companion::{Book, BookOrbitClient, Companion, Credentials, DeviceInfo, Outbox, VirtualBookmark};
use syncmark_core::{Input, SLOTS};

/// How to reach BookOrbit with the KOReader sync login.
pub struct Connection {
    /// BookOrbit base URL, e.g. `https://books.example.com`.
    pub server_url: String,
    pub username: String,
    /// MD5 of the password; see [`credential_key`].
    pub key: String,
    /// Shown in BookOrbit's device list, e.g. "iPhone".
    pub device_model: String,
}

pub enum Button {
    Up,
    Down,
    NextSlot,
}

pub struct SlotBook {
    pub title: String,
    pub document: String,
    pub total_pages: u16,
    pub page_offset: i16,
}

pub struct BookmarkView {
    pub slot: u8,
    pub page: u16,
    pub book: Option<SlotBook>,
    /// Share of the book read, 0-1, when a book is assigned.
    pub percentage: Option<f64>,
    pub pending_stats: u32,
    pub pending_progress: u32,
    pub sync_in_progress: bool,
}

pub struct CatalogEntry {
    pub title: String,
    pub authors: Vec<String>,
    pub formats: Vec<String>,
    /// The document id to sync against; `None` if BookOrbit has no hash for any file yet.
    pub document: Option<String>,
}

pub struct CatalogResult {
    pub items: Vec<CatalogEntry>,
    pub next_cursor: Option<String>,
}

pub struct SyncResult {
    pub stats_sent: u32,
    pub progress_sent: u32,
    /// Documents BookOrbit did not recognise; their reading time stays queued.
    pub unmatched: Vec<String>,
    pub error: Option<String>,
    /// Whether the error is likely to clear by itself (offline, server busy).
    pub retryable: bool,
}

/// Called once by the generated Dart `RustLib.init()`.
#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// The KOReader key for a password (its MD5). Store this, not the password.
#[frb(sync)]
pub fn credential_key(password: String) -> String {
    Credentials::from_password("", &password).key
}

/// Check the server URL and login.
pub fn check_connection(connection: Connection, device_id: String) -> Result<()> {
    client(&connection, &device_id).authorize().map_err(|e| anyhow!(e))
}

/// One page of the BookOrbit library, for the book picker.
pub fn fetch_catalog(connection: Connection, device_id: String, cursor: Option<String>) -> Result<CatalogResult> {
    let page = client(&connection, &device_id).catalog_page(cursor.as_deref()).map_err(|e| anyhow!(e))?;
    Ok(CatalogResult {
        items: page
            .items
            .into_iter()
            .map(|b| CatalogEntry {
                document: b.document().map(str::to_owned),
                formats: b.files.iter().map(|f| f.format.clone()).collect(),
                title: b.title,
                authors: b.authors,
            })
            .collect(),
        next_cursor: page.next_cursor,
    })
}

fn client(connection: &Connection, device_id: &str) -> BookOrbitClient {
    BookOrbitClient::new(
        &connection.server_url,
        Credentials { username: connection.username.clone(), key: connection.key.clone() },
        DeviceInfo { name: "SyncMark".into(), id: device_id.to_owned(), model: connection.device_model.clone() },
    )
}

#[derive(Serialize, Deserialize)]
struct Saved {
    device_id: String,
    companion: Companion,
    bookmark: VirtualBookmarkState,
    /// An outbox being uploaded. Still saved, so a crash mid-sync loses nothing; it is
    /// merged back on the next open (the server de-duplicates reading time).
    #[serde(default)]
    in_flight: Option<Outbox>,
}

/// The app's state: the virtual bookmark, slot books and the outbox, saved to one JSON file.
#[frb(opaque)]
pub struct SyncMarkApp {
    path: PathBuf,
    state: Mutex<Saved>,
}

fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl SyncMarkApp {
    /// Load the state file at `path`, or start fresh if it does not exist.
    #[frb(sync)]
    pub fn open(path: String) -> Result<SyncMarkApp> {
        Self::open_at(path, now_unix())
    }

    fn open_at(path: String, now: i64) -> Result<SyncMarkApp> {
        let path = PathBuf::from(path);
        let mut saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Saved>(&bytes).with_context(|| format!("reading {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved {
                device_id: format!("syncmark-{:x}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())),
                companion: Companion::default(),
                bookmark: VirtualBookmark::new(now).state(),
                in_flight: None,
            },
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        if let Some(unsent) = saved.in_flight.take() {
            saved.companion.outbox.merge_unsent(unsent);
        }
        let app = SyncMarkApp { path, state: Mutex::new(saved) };
        app.save(&app.lock())?;
        Ok(app)
    }

    /// Stable id for this install; pass it with every [`Connection`] call.
    #[frb(sync)]
    pub fn device_id(&self) -> String {
        self.lock().device_id.clone()
    }

    #[frb(sync)]
    pub fn view(&self) -> BookmarkView {
        view_of(&self.lock())
    }

    /// Press an on-screen bookmark button. Reading time is recorded locally; nothing is sent.
    #[frb(sync)]
    pub fn press(&self, button: Button) -> Result<BookmarkView> {
        self.press_at(button, now_unix())
    }

    fn press_at(&self, button: Button, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        let input = match button {
            Button::Up => Input::Up,
            Button::Down => Input::Down,
            Button::NextSlot => Input::NextSlot,
        };
        let mut bookmark = VirtualBookmark::restore(s.bookmark);
        bookmark.press(input, now, &mut s.companion)?;
        s.bookmark = bookmark.state();
        self.save(&s)?;
        Ok(view_of(&s))
    }

    /// Show `slot` (0-3) on the bookmark.
    #[frb(sync)]
    pub fn select_slot(&self, slot: u8) -> Result<BookmarkView> {
        if usize::from(slot) >= SLOTS {
            bail!("slot {slot} does not exist");
        }
        let mut view = self.view();
        while view.slot != slot {
            view = self.press(Button::NextSlot)?;
        }
        Ok(view)
    }

    /// Set the current page directly, e.g. when starting a book part-way through. The jump is
    /// not counted as reading.
    #[frb(sync)]
    pub fn set_page(&self, page: u16) -> Result<BookmarkView> {
        let mut s = self.lock();
        let mut state = s.bookmark;
        state.pages[usize::from(state.slot)] = page.clamp(1, syncmark_core::MAX_PAGE);
        state.page_since_s = (now_unix() - state.epoch_unix).max(0) as u32;
        s.bookmark = state;
        self.save(&s)?;
        Ok(view_of(&s))
    }

    /// Put a BookOrbit book in the current slot.
    #[frb(sync)]
    pub fn assign_book(&self, document: String, title: String, total_pages: u16, page_offset: i16) -> Result<BookmarkView> {
        let mut book = Book::new(&document, &title, total_pages)?;
        book.page_offset = page_offset;
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        s.companion.assign(slot, Some(book));
        self.save(&s)?;
        Ok(view_of(&s))
    }

    #[frb(sync)]
    pub fn clear_slot(&self) -> Result<BookmarkView> {
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        s.companion.assign(slot, None);
        self.save(&s)?;
        Ok(view_of(&s))
    }

    /// Send queued reading time and progress to BookOrbit. Button presses keep working while
    /// this runs; anything not sent stays queued.
    pub fn sync_now(&self, connection: Connection) -> Result<SyncResult> {
        let (mut outbox, device_id) = {
            let mut s = self.lock();
            if s.in_flight.is_some() {
                bail!("a sync is already running");
            }
            let outbox = std::mem::take(&mut s.companion.outbox);
            s.in_flight = Some(outbox.clone());
            self.save(&s)?;
            (outbox, s.device_id.clone())
        };

        let report = outbox.flush(&mut client(&connection, &device_id));

        let mut s = self.lock();
        s.in_flight = None;
        s.companion.outbox.merge_unsent(outbox);
        self.save(&s)?;
        Ok(SyncResult {
            stats_sent: report.stats_sent as u32,
            progress_sent: report.progress_sent as u32,
            unmatched: report.unmatched,
            retryable: report.error.as_ref().is_some_and(|e| e.is_retryable()),
            error: report.error.map(|e| e.to_string()),
        })
    }

    /// Where BookOrbit has the current slot's book (ebook/audiobook), as a print page.
    pub fn remote_page(&self, connection: Connection) -> Result<Option<u16>> {
        let (companion, slot, device_id) = {
            let s = self.lock();
            (s.companion.clone(), s.bookmark.slot, s.device_id.clone())
        };
        companion.remote_page(slot, &mut client(&connection, &device_id)).map_err(|e| anyhow!(e))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Saved> {
        // A panic while holding the lock leaves consistent-enough data; keep going.
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(saved)?).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path).with_context(|| format!("saving {}", self.path.display()))?;
        Ok(())
    }
}

fn view_of(s: &Saved) -> BookmarkView {
    let slot = s.bookmark.slot;
    let page = s.bookmark.pages[usize::from(slot)];
    let book = s.companion.book(slot);
    let in_flight = s.in_flight.as_ref();
    BookmarkView {
        slot,
        page,
        percentage: book.map(|b| b.percentage(page)),
        book: book.map(|b| SlotBook {
            title: b.title.clone(),
            document: b.document.clone(),
            total_pages: b.total_pages,
            page_offset: b.page_offset,
        }),
        pending_stats: (s.companion.outbox.pending_stats() + in_flight.map_or(0, Outbox::pending_stats)) as u32,
        pending_progress: (s.companion.outbox.pending_progress().len() + in_flight.map_or(0, |o| o.pending_progress().len())) as u32,
        sync_in_progress: in_flight.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000;
    const DOC: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn state_survives_reopen_and_unfinished_sync_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("syncmark.json").to_string_lossy().into_owned();

        let app = SyncMarkApp::open_at(path.clone(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0).unwrap();
        app.press_at(Button::Up, T0 + 60).unwrap();
        let view = app.press_at(Button::Up, T0 + 120).unwrap();
        assert_eq!((view.page, view.pending_stats, view.pending_progress), (3, 2, 1));
        let device_id = app.device_id();

        // Simulate a crash mid-sync: the outbox was moved to in_flight and saved.
        {
            let mut s = app.lock();
            let outbox = std::mem::take(&mut s.companion.outbox);
            s.in_flight = Some(outbox);
            app.save(&s).unwrap();
        }
        drop(app);

        let app = SyncMarkApp::open_at(path, T0 + 500).unwrap();
        let view = app.view();
        assert_eq!((view.page, view.pending_stats, view.pending_progress, view.sync_in_progress), (3, 2, 1, false));
        assert_eq!(view.book.unwrap().title, "Dune");
        assert_eq!(app.device_id(), device_id);
    }

    #[test]
    fn select_slot_and_reject_bad_document() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        assert_eq!(app.select_slot(2).unwrap().slot, 2);
        assert!(app.select_slot(9).is_err());
        assert!(app.assign_book("nope".into(), "x".into(), 10, 0).is_err());
    }

    #[test]
    fn failed_sync_keeps_everything_queued() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0).unwrap();
        app.press_at(Button::Up, T0 + 60).unwrap();
        let result = app
            .sync_now(Connection {
                server_url: "http://127.0.0.1:9".into(),
                username: "u".into(),
                key: credential_key("p".into()),
                device_model: "test".into(),
            })
            .unwrap();
        assert!(result.error.is_some() && result.retryable);
        let view = app.view();
        assert_eq!((view.pending_stats, view.pending_progress, view.sync_in_progress), (1, 1, false));
    }
}
