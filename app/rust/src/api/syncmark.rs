//! The API the Flutter app calls. Everything here is translated to Dart by
//! `flutter_rust_bridge_codegen generate`.
//!
//! Credentials stay in Dart (Keychain / Keystore) and are passed in per call as [`Connection`];
//! only reading data is saved in the state file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use flutter_rust_bridge::frb;
use serde::{Deserialize, Serialize};
use syncmark_companion::virtual_bookmark::VirtualBookmarkState;
use syncmark_companion::{
    Anchor, Book, BookOrbitClient, Companion, Credentials, DeviceInfo, Outbox, StoryMapping, SyncReceiver, VirtualBookmark,
};
use syncmark_core::protocol::{self, Control, Title};
use syncmark_core::{Input, SLOTS};

use crate::session::ReadingSession;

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
    /// Paper pages where the story starts and ends, when the book is lined up with the ebook.
    pub story_first_page: Option<u16>,
    pub story_last_page: Option<u16>,
    /// Checkpoints pinning paper pages to places in the ebook (see [`BookSettings`]).
    pub checkpoints: u32,
    /// BookOrbit's id for the book, for its cover; `None` for books added before it was kept.
    pub book_id: Option<i64>,
}

/// A checkpoint: the start of paper page `paper_page` is at `ebook` (0-1) in the ebook, e.g.
/// the start of a chapter from [`fetch_outline`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkpoint {
    pub paper_page: u16,
    pub ebook: f64,
}

/// How the current slot's book maps paper pages onto the ebook, for "Adjust sync".
pub struct BookSettings {
    pub document: String,
    pub title: String,
    pub total_pages: u16,
    pub page_offset: i16,
    pub story: Option<StorySetup>,
    /// By paper page.
    pub checkpoints: Vec<Checkpoint>,
    /// Where to download the ebook for [`fetch_outline`]; `None` for books added before it was
    /// kept (pick the book again, or adjust without chapter names).
    pub download_url: Option<String>,
    /// BookOrbit's id for the book (for its cover); `None` for books added before it was kept.
    pub book_id: Option<i64>,
}

/// One of the bookmark's slots, for the slot picker.
pub struct SlotSummary {
    /// The book in the slot, if any.
    pub title: Option<String>,
    pub document: Option<String>,
    /// BookOrbit's id for the slot's book, for its cover.
    pub book_id: Option<i64>,
    /// The slot's page, as [`BookmarkView::page`] would show it for this slot.
    pub page: u16,
    /// Share of the book read, 0-1, when a book is assigned.
    pub percentage: Option<f64>,
}

pub struct BookmarkView {
    pub slot: u8,
    /// Every slot, in order (the current one is `slots[slot]`).
    pub slots: Vec<SlotSummary>,
    /// The page to show: the hardware's from its last sync when [`Self::hardware_source`],
    /// otherwise the on-screen bookmark's.
    pub page: u16,
    pub book: Option<SlotBook>,
    /// Share of the book read, 0-1, when a book is assigned.
    pub percentage: Option<f64>,
    pub pending_stats: u32,
    pub pending_progress: u32,
    /// Reading time, in seconds, in the page stats waiting to go to BookOrbit.
    pub pending_reading_seconds: u32,
    pub sync_in_progress: bool,
    /// A SyncMark is paired and "use phone as bookmark" is off: pages come from the hardware,
    /// and the on-screen Up / Down buttons are disabled.
    pub hardware_source: bool,
    pub use_phone_as_bookmark: bool,
    pub device: Option<DeviceView>,
    /// The reading session shown on the lock screen, while one is running (see
    /// [`SyncMarkApp::start_session`]).
    pub session: Option<SessionView>,
}

/// A running reading session (on-screen bookmark only). Times are Unix seconds.
pub struct SessionView {
    pub started_at: i64,
    /// When the current page was turned to: the "time on this page" timer starts here.
    pub page_started_at: i64,
    /// The last page press.
    pub last_activity: i64,
    /// When the session ends by itself unless a page is pressed (the reading policy's max gap
    /// after the last press).
    pub ends_at: i64,
}

/// The paired SyncMark hardware.
pub struct DeviceView {
    /// What the BLE plugin identifies it by: a CoreBluetooth UUID on iOS, the MAC on Android.
    pub id: String,
    pub name: String,
    /// Unix seconds of the last completed sync.
    pub last_sync: Option<i64>,
    pub status: Option<HardwareStatus>,
}

/// What the bookmark reported in the Status frame of its last completed sync.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HardwareStatus {
    /// Unix seconds (the phone's clock) when the sync completed.
    pub synced_at: i64,
    /// The slot the bookmark was on.
    pub slot: u8,
    /// Page per slot.
    pub pages: Vec<u16>,
    pub battery_mv: Option<u16>,
    /// Page events in that sync.
    pub events: u32,
    /// Events the bookmark lost because its log was full.
    pub dropped_on_device: u16,
    /// Bookmark resets since the sync before; reading times before a reset are approximate.
    pub clock_resets: u8,
}

/// The result of one hardware sync.
pub struct HardwareSyncSummary {
    pub events: u32,
    pub stats_queued: u32,
    /// Events from slots without a book; queued once a book is assigned.
    pub held: u32,
    pub battery_mv: Option<u16>,
    pub clock_resets: u8,
    pub dropped_on_device: u16,
}

/// What to do after feeding one BLE notification to [`SyncMarkApp::receive_frame`].
pub struct FrameOutcome {
    /// Write these bytes to the bookmark's `control` characteristic (with response), then
    /// disconnect: an Ack once the sync is saved, or SyncFailed. `None`: wait for more frames.
    pub control: Option<Vec<u8>>,
    /// Write each of these to `control` first (with response), when the sync succeeded: the
    /// title of every slot's book, for the bookmark's screen. A bookmark too old to know them
    /// rejects the writes; carry on with `control` regardless.
    pub titles: Vec<Vec<u8>>,
    /// Set when the sync completed and was saved.
    pub summary: Option<HardwareSyncSummary>,
    /// Why the sync failed (`control` is then SyncFailed).
    pub error: Option<String>,
}

pub struct CatalogEntry {
    /// BookOrbit's book id (for its cover, see [`SyncMarkApp::refresh_cover`]).
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub formats: Vec<String>,
    /// The document id to sync against; `None` if BookOrbit has no hash for any file yet.
    pub document: Option<String>,
    /// Where to download that file (for [`fetch_outline`]).
    pub download_url: Option<String>,
}

/// A table-of-contents entry of the ebook, placed as a fraction of the book.
pub struct OutlineItem {
    pub title: String,
    pub depth: u8,
    pub start: f64,
    pub end: f64,
}

pub struct EbookOutline {
    pub entries: Vec<OutlineItem>,
    /// Best guesses at the first and last story chapters (indexes into `entries`).
    pub suggested_first: u32,
    pub suggested_last: u32,
}

/// Where the story is in the paper copy (pages) and in the ebook (from an [`EbookOutline`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StorySetup {
    pub paper_first: u16,
    pub paper_last: u16,
    pub ebook_start: f64,
    pub ebook_end: f64,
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
/// Download the ebook and read its chapters, to line a paper edition up with it.
pub fn fetch_outline(connection: Connection, device_id: String, download_url: String) -> Result<EbookOutline> {
    let epub = client(&connection, &device_id).download(&download_url).map_err(|e| anyhow!(e))?;
    let outline = syncmark_companion::epub::outline(&epub)?;
    Ok(EbookOutline {
        suggested_first: outline.suggested_first as u32,
        suggested_last: outline.suggested_last as u32,
        entries: outline.entries.into_iter().map(|e| OutlineItem { title: e.title, depth: e.depth, start: e.start, end: e.end }).collect(),
    })
}

pub fn fetch_catalog(connection: Connection, device_id: String, cursor: Option<String>) -> Result<CatalogResult> {
    let page = client(&connection, &device_id).catalog_page(cursor.as_deref()).map_err(|e| anyhow!(e))?;
    Ok(CatalogResult {
        items: page
            .items
            .into_iter()
            .map(|b| CatalogEntry {
                id: b.id,
                document: b.document().map(str::to_owned),
                download_url: b.document_file().and_then(|f| f.download_url.clone()),
                formats: b.files.iter().map(|f| f.format.clone()).collect(),
                title: b.title,
                authors: b.authors,
            })
            .collect(),
        next_cursor: page.next_cursor,
    })
}

/// A book with these mapping settings, validated.
fn book_with(
    document: &str,
    title: &str,
    total_pages: u16,
    page_offset: i16,
    story: Option<StorySetup>,
    checkpoints: &[Checkpoint],
) -> Result<Book> {
    let mut book = Book::new(document, title, total_pages)?;
    book.page_offset = page_offset;
    if let Some(s) = story {
        book = book.with_story(StoryMapping {
            paper_first: s.paper_first,
            paper_last: s.paper_last,
            ebook_start: s.ebook_start,
            ebook_end: s.ebook_end,
        })?;
    }
    Ok(book.with_anchors(checkpoints.iter().map(|c| Anchor { paper_page: c.paper_page, ebook: c.ebook }).collect())?)
}

/// Where `page` would land in the ebook (0-1) with these settings, without saving anything:
/// checks settings being edited (the error says what is wrong) and shows where a page goes.
#[frb(sync)]
pub fn preview_percentage(
    total_pages: u16,
    page_offset: i16,
    story: Option<StorySetup>,
    checkpoints: Vec<Checkpoint>,
    page: u16,
) -> Result<f64> {
    // Any valid id: only the mapping is used.
    let book = book_with(&"0".repeat(32), "", total_pages, page_offset, story, &checkpoints)?;
    Ok(book.percentage(page))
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
    /// The paired SyncMark hardware.
    #[serde(default)]
    device: Option<PairedDevice>,
    /// With a device paired: take pages from the on-screen bookmark instead.
    #[serde(default)]
    use_phone_as_bookmark: bool,
    /// The reading session shown on the lock screen; may have lapsed (see [`Saved::session_at`]).
    #[serde(default)]
    session: Option<ReadingSession>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PairedDevice {
    id: String,
    name: String,
    #[serde(default)]
    status: Option<HardwareStatus>,
}

impl Saved {
    /// Pages come from the hardware: one source at a time, since both write the same slots.
    fn hardware_source(&self) -> bool {
        self.device.is_some() && !self.use_phone_as_bookmark
    }

    /// Ends a session after this long without a page press: the reading policy's max gap.
    fn idle_limit(&self) -> u32 {
        self.companion.policy.max_seconds
    }

    /// The session running at `now`, if any.
    fn session_at(&self, now: i64) -> Option<ReadingSession> {
        self.session.filter(|s| !self.hardware_source() && s.is_active(now, self.idle_limit()))
    }

    /// A page press at `now`: keep the session going or start one.
    fn touch_session(&mut self, now: i64) {
        self.session = Some(ReadingSession::touch(self.session, now, self.idle_limit()));
    }
}

/// The app's state: the virtual bookmark, slot books and the outbox, saved to one JSON file.
///
/// A handle to one instance per state file per process: Dart (through flutter_rust_bridge),
/// a background Dart isolate and the native lock-screen code (through [`crate::native`]) all
/// open the same path and share it, so there is never a second, diverging copy of the state.
#[frb(opaque)]
pub struct SyncMarkApp {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    state: Mutex<Saved>,
    /// Frames of the hardware sync in progress (not saved: a cut-off sync is simply resent).
    receiver: Mutex<SyncReceiver>,
}

/// The open instances by state file. Weak, so once every handle is gone the next open reads
/// the file again (and recovers an interrupted sync).
fn instances() -> &'static Mutex<HashMap<PathBuf, Weak<Inner>>> {
    static INSTANCES: OnceLock<Mutex<HashMap<PathBuf, Weak<Inner>>>> = OnceLock::new();
    INSTANCES.get_or_init(Default::default)
}

/// One key per file however the path is spelled (Dart and native code build it separately).
fn instance_key(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => dir.canonicalize().map_or_else(|_| path.to_owned(), |dir| dir.join(name)),
        _ => path.to_owned(),
    }
}

fn control_bytes(control: Control) -> Vec<u8> {
    let mut buf = [0u8; protocol::MAX_CONTROL];
    control.encode(&mut buf).to_vec()
}

/// The SyncFailed control message, for when the app gives up on a sync itself (timeout).
#[frb(sync)]
pub fn sync_failed_control() -> Vec<u8> {
    control_bytes(Control::SyncFailed)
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

    pub(crate) fn open_at(path: String, now: i64) -> Result<SyncMarkApp> {
        let path = PathBuf::from(path);
        let key = instance_key(&path);
        let mut instances = instances().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(inner) = instances.get(&key).and_then(Weak::upgrade) {
            return Ok(SyncMarkApp { inner });
        }
        let mut saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Saved>(&bytes).with_context(|| format!("reading {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved {
                device_id: format!("syncmark-{:x}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())),
                companion: Companion::default(),
                bookmark: VirtualBookmark::new(now).state(),
                in_flight: None,
                device: None,
                use_phone_as_bookmark: false,
                session: None,
            },
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        if let Some(unsent) = saved.in_flight.take() {
            saved.companion.outbox.merge_unsent(unsent);
        }
        let app = SyncMarkApp { inner: Arc::new(Inner { path, state: Mutex::new(saved), receiver: Mutex::new(SyncReceiver::default()) }) };
        app.save(&app.lock())?;
        instances.retain(|_, inner| inner.strong_count() > 0);
        instances.insert(key, Arc::downgrade(&app.inner));
        Ok(app)
    }

    /// Stable id for this install; pass it with every [`Connection`] call.
    #[frb(sync)]
    pub fn device_id(&self) -> String {
        self.lock().device_id.clone()
    }

    #[frb(sync)]
    pub fn view(&self) -> BookmarkView {
        self.view_at(now_unix())
    }

    pub(crate) fn view_at(&self, now: i64) -> BookmarkView {
        view_of(&self.lock(), now)
    }

    /// Press an on-screen bookmark button. Reading time is recorded locally; nothing is sent.
    /// Up and Down also start or continue the reading session.
    #[frb(sync)]
    pub fn press(&self, button: Button) -> Result<BookmarkView> {
        self.press_at(button, now_unix())
    }

    pub(crate) fn press_at(&self, button: Button, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; turn on \"Use phone as bookmark\" to use these buttons");
        }
        let input = match button {
            Button::Up => Input::Up,
            Button::Down => Input::Down,
            Button::NextSlot => Input::NextSlot,
        };
        let mut bookmark = VirtualBookmark::restore(s.bookmark);
        bookmark.press(input, now, &mut s.companion)?;
        s.bookmark = bookmark.state();
        if !matches!(button, Button::NextSlot) {
            s.touch_session(now);
        }
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// Start a reading session ("Start reading"): the lock-screen controller appears, and the
    /// current page is timed from now (time since the last press is not reading).
    #[frb(sync)]
    pub fn start_session(&self) -> Result<BookmarkView> {
        self.start_session_at(now_unix())
    }

    pub(crate) fn start_session_at(&self, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; turn on \"Use phone as bookmark\" to read with the phone");
        }
        if s.session_at(now).is_none() {
            self.resume_virtual(&mut s, now);
            s.session = Some(ReadingSession::start(now));
        }
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// End the reading session (the lock-screen controller goes away). Nothing recorded is lost.
    #[frb(sync)]
    pub fn end_session(&self) -> Result<BookmarkView> {
        self.end_session_at(now_unix())
    }

    pub(crate) fn end_session_at(&self, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.session.take().is_some() {
            self.save(&s)?;
        }
        Ok(view_of(&s, now))
    }

    /// Show `slot` (0-3) on the bookmark.
    #[frb(sync)]
    pub fn select_slot(&self, slot: u8) -> Result<BookmarkView> {
        if usize::from(slot) >= SLOTS {
            bail!("slot {slot} does not exist");
        }
        {
            let mut s = self.lock();
            if s.hardware_source() {
                // Only choosing which slot to look at (and assign books to): no reading time.
                s.bookmark.slot = slot;
                s.bookmark.page_since_s = (now_unix() - s.bookmark.epoch_unix).max(0) as u32;
                self.save(&s)?;
                return Ok(view_of(&s, now_unix()));
            }
        }
        let mut view = self.view();
        while view.slot != slot {
            view = self.press(Button::NextSlot)?;
        }
        Ok(view)
    }

    /// Set the current page directly ("Go to page", typed in the app or on the lock screen).
    /// The jump is not counted as reading time, but the page is queued as progress for the
    /// slot's book, and it starts or continues the reading session.
    #[frb(sync)]
    pub fn set_page(&self, page: u16) -> Result<BookmarkView> {
        self.set_page_at(page, now_unix())
    }

    pub(crate) fn set_page_at(&self, page: u16, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; set the page on the bookmark");
        }
        let page = page.clamp(1, syncmark_core::MAX_PAGE);
        let mut state = s.bookmark;
        state.pages[usize::from(state.slot)] = page;
        state.page_since_s = (now - state.epoch_unix).max(0) as u32;
        s.bookmark = state;
        s.companion.page_entered(state.slot, page);
        s.touch_session(now);
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// Put a BookOrbit book in the current slot.
    /// `story` lines the paper edition up with the ebook (see [`fetch_outline`]); without it
    /// pages map proportionally, shifted by `page_offset`. The catalog's `download_url` and
    /// `book_id` are kept to read the ebook's chapters again ("Adjust sync") and fetch its cover.
    #[frb(sync)]
    #[allow(clippy::too_many_arguments, reason = "mirrors the setup screen's fields; flutter_rust_bridge makes them named in Dart")]
    pub fn assign_book(
        &self,
        document: String,
        title: String,
        total_pages: u16,
        page_offset: i16,
        story: Option<StorySetup>,
        download_url: Option<String>,
        book_id: Option<i64>,
    ) -> Result<BookmarkView> {
        let mut book = book_with(&document, &title, total_pages, page_offset, story, &[])?;
        book.download_url = download_url;
        book.book_id = book_id;
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        s.companion.assign(slot, Some(book));
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// The current slot's book and how its pages map onto the ebook, if it has a book.
    #[frb(sync)]
    pub fn book_settings(&self) -> Option<BookSettings> {
        let s = self.lock();
        let book = s.companion.book(s.bookmark.slot)?;
        Some(BookSettings {
            document: book.document.clone(),
            title: book.title.clone(),
            total_pages: book.total_pages,
            page_offset: book.page_offset,
            story: book.story().map(|m| StorySetup {
                paper_first: m.paper_first,
                paper_last: m.paper_last,
                ebook_start: m.ebook_start,
                ebook_end: m.ebook_end,
            }),
            checkpoints: book.anchors().iter().map(|a| Checkpoint { paper_page: a.paper_page, ebook: a.ebook }).collect(),
            download_url: book.download_url.clone(),
            book_id: book.book_id,
        })
    }

    /// "Adjust sync": replace how the current slot's book maps onto the ebook. Unlike
    /// [`Self::assign_book`] the page, reading history and anything queued are kept, and the
    /// current page is queued as progress under the new mapping, so the next sync corrects
    /// BookOrbit's position. `download_url` and `book_id`, when given, replace the ones kept for
    /// the book (e.g. found again in the library for a book added before they were kept).
    #[frb(sync)]
    pub fn update_book_settings(
        &self,
        total_pages: u16,
        page_offset: i16,
        story: Option<StorySetup>,
        checkpoints: Vec<Checkpoint>,
        download_url: Option<String>,
        book_id: Option<i64>,
    ) -> Result<BookmarkView> {
        self.change_book(|old| {
            let mut book = book_with(&old.document, &old.title, total_pages, page_offset, story, &checkpoints)?;
            book.download_url = download_url.or_else(|| old.download_url.clone());
            book.book_id = book_id.or(old.book_id);
            Ok(book)
        })
    }

    fn covers_dir(&self) -> PathBuf {
        self.inner.path.parent().unwrap_or(Path::new(".")).join("covers")
    }

    /// The cached cover of BookOrbit book `book_id`, as a file path, if one is cached. Does not
    /// touch the network; see [`Self::refresh_cover`].
    #[frb(sync)]
    pub fn cover_path(&self, book_id: i64) -> Option<String> {
        crate::covers::cached(&self.covers_dir(), book_id).map(|p| p.to_string_lossy().into_owned())
    }

    /// Bring the cached cover of `book_id` up to date with BookOrbit (revalidated with its ETag,
    /// at most once per `max_age_seconds`; `0` always asks) and return its path, `None` when the
    /// book has no cover. On a network error the cached cover stays.
    pub fn refresh_cover(&self, connection: Connection, book_id: i64, max_age_seconds: u32) -> Result<Option<String>> {
        let device_id = self.device_id();
        let path = crate::covers::refresh(&self.covers_dir(), book_id, now_unix(), i64::from(max_age_seconds), |etag| {
            client(&connection, &device_id).cover(book_id, etag)
        })?;
        Ok(path.map(|p| p.to_string_lossy().into_owned()))
    }

    /// Drop cached covers of books not in `library_ids` (BookOrbit book ids) nor in a slot.
    #[frb(sync)]
    pub fn prune_covers(&self, library_ids: Vec<i64>) -> Result<()> {
        let mut keep = library_ids;
        {
            let s = self.lock();
            keep.extend((0..SLOTS as u8).filter_map(|i| s.companion.book(i).and_then(|b| b.book_id)));
        }
        crate::covers::prune(&self.covers_dir(), &keep)
    }

    /// Add a checkpoint to the current slot's book: paper page `paper_page` starts at `ebook`
    /// (0-1), e.g. the `start` of a chapter from [`fetch_outline`]. Saved like
    /// [`Self::update_book_settings`].
    #[frb(sync)]
    pub fn add_checkpoint(&self, paper_page: u16, ebook: f64) -> Result<BookmarkView> {
        self.change_book(|old| Ok(old.clone().with_anchor(Anchor { paper_page, ebook })?))
    }

    /// Remove the checkpoint on `paper_page` from the current slot's book.
    #[frb(sync)]
    pub fn remove_checkpoint(&self, paper_page: u16) -> Result<BookmarkView> {
        self.change_book(|old| {
            if !old.anchors().iter().any(|a| a.paper_page == paper_page) {
                bail!("there is no checkpoint on page {paper_page}");
            }
            Ok(old.clone().without_anchor(paper_page))
        })
    }

    fn change_book(&self, change: impl FnOnce(&Book) -> Result<Book>) -> Result<BookmarkView> {
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        let old = s.companion.book(slot).context("there is no book in this slot")?;
        let book = change(old)?;
        // A paired bookmark that never synced: its page is unknown, so send nothing yet.
        let known = !s.hardware_source() || s.device.as_ref().is_some_and(|d| d.status.is_some());
        let page = known.then(|| page_of(&s, slot));
        let before = s.companion.clone();
        s.companion.update_book(slot, book, page)?;
        if let Err(e) = self.save(&s) {
            s.companion = before;
            return Err(e);
        }
        Ok(view_of(&s, now_unix()))
    }

    #[frb(sync)]
    pub fn clear_slot(&self) -> Result<BookmarkView> {
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        s.companion.assign(slot, None);
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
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

    // --- SyncMark hardware --------------------------------------------------------------------

    /// Remember the bonded bookmark. `id` is the BLE plugin's identifier (iOS: CoreBluetooth
    /// UUID, Android: MAC address). Pages then come from the hardware.
    #[frb(sync)]
    pub fn pair_device(&self, id: String, name: String) -> Result<BookmarkView> {
        let mut s = self.lock();
        let same = s.device.as_ref().is_some_and(|d| d.id == id);
        if !same {
            s.device = Some(PairedDevice { id, name, status: None });
        }
        s.use_phone_as_bookmark = false;
        // The hardware is the page source now: no lock-screen session.
        s.session = None;
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// Forget the paired bookmark (the OS bond is removed by the Dart side). The on-screen
    /// bookmark becomes the page source again.
    #[frb(sync)]
    pub fn unpair_device(&self) -> Result<BookmarkView> {
        let mut s = self.lock();
        s.device = None;
        s.use_phone_as_bookmark = false;
        self.resume_virtual(&mut s, now_unix());
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// Use the on-screen bookmark (`true`) or the paired hardware (`false`) as the page source.
    #[frb(sync)]
    pub fn set_use_phone_as_bookmark(&self, enabled: bool) -> Result<BookmarkView> {
        let mut s = self.lock();
        if enabled && !s.use_phone_as_bookmark {
            // Time spent with the hardware as source is not phone reading time.
            self.resume_virtual(&mut s, now_unix());
        }
        if !enabled && s.device.is_some() {
            s.session = None;
        }
        s.use_phone_as_bookmark = enabled;
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    fn resume_virtual(&self, s: &mut Saved, now: i64) {
        let mut bookmark = VirtualBookmark::restore(s.bookmark);
        bookmark.resume(now);
        s.bookmark = bookmark.state();
    }

    /// A new BLE connection to the bookmark: drop any half-received sync.
    #[frb(sync)]
    pub fn begin_hardware_sync(&self) {
        *self.receiver() = SyncReceiver::default();
    }

    /// Feed one `frames` notification. When the sync is complete it is accepted into the
    /// companion and the state file is saved *before* the Ack is returned, so acknowledged
    /// events are never lost.
    #[frb(sync)]
    pub fn receive_frame(&self, frame: Vec<u8>) -> FrameOutcome {
        self.receive_frame_at(&frame, now_unix())
    }

    fn receive_frame_at(&self, frame: &[u8], now: i64) -> FrameOutcome {
        let failed = |error: String| FrameOutcome {
            control: Some(control_bytes(Control::SyncFailed)),
            titles: Vec::new(),
            summary: None,
            error: Some(error),
        };
        // Bind first: a guard in the match scrutinee would live through the arms.
        let received = self.receiver().receive(frame);
        let completed = match received {
            Ok(None) => return FrameOutcome { control: None, titles: Vec::new(), summary: None, error: None },
            Ok(Some(completed)) => completed,
            Err(e) => {
                *self.receiver() = SyncReceiver::default();
                return failed(e.to_string());
            }
        };

        let mut s = self.lock();
        let before = (s.companion.clone(), s.device.clone());
        let accepted = s.companion.accept(&completed, now);
        let status = HardwareStatus {
            synced_at: now,
            slot: completed.status.slot,
            pages: completed.status.pages.to_vec(),
            battery_mv: accepted.battery_mv,
            events: completed.events.len() as u32,
            dropped_on_device: accepted.dropped_on_device,
            clock_resets: accepted.clock_resets,
        };
        if let Some(device) = s.device.as_mut() {
            device.status = Some(status);
        }
        if let Err(e) = self.save(&s) {
            // Not saved, so not acknowledged: the bookmark keeps the events and sends them again.
            (s.companion, s.device) = before;
            return failed(format!("{e:#}"));
        }
        let titles = (0..SLOTS as u8)
            .map(|slot| {
                let title = s.companion.book(slot).map_or(Title::empty(slot), |b| Title::new(slot, &b.title));
                let mut buf = [0u8; protocol::MAX_CONTROL];
                title.encode(&mut buf).to_vec()
            })
            .collect();
        FrameOutcome {
            control: Some(control_bytes(Control::Ack { count: accepted.ack })),
            titles,
            summary: Some(HardwareSyncSummary {
                events: completed.events.len() as u32,
                stats_queued: accepted.stats_queued as u32,
                held: accepted.held as u32,
                battery_mv: accepted.battery_mv,
                clock_resets: accepted.clock_resets,
                dropped_on_device: accepted.dropped_on_device,
            }),
            error: None,
        }
    }

    fn receiver(&self) -> std::sync::MutexGuard<'_, SyncReceiver> {
        self.inner.receiver.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> Outbox {
        self.lock().companion.outbox.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Saved> {
        // A panic while holding the lock leaves consistent-enough data; keep going.
        self.inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        let path = &self.inner.path;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(saved)?).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("saving {}", path.display()))?;
        Ok(())
    }
}

/// The page to show for `slot`: the hardware's from its last sync when it is the page source,
/// otherwise the on-screen bookmark's.
fn page_of(s: &Saved, slot: u8) -> u16 {
    let hardware_page = s.device.as_ref().and_then(|d| d.status.as_ref()).and_then(|st| st.pages.get(usize::from(slot)).copied());
    match (s.hardware_source(), hardware_page) {
        (true, Some(page)) => page,
        // Paired but never synced: the page is unknown until the first sync; show 1.
        (true, None) => 1,
        (false, _) => s.bookmark.pages[usize::from(slot)],
    }
}

fn view_of(s: &Saved, now: i64) -> BookmarkView {
    let slot = s.bookmark.slot;
    let page = page_of(s, slot);
    let book = s.companion.book(slot);
    let in_flight = s.in_flight.as_ref();
    let slots = (0..SLOTS as u8)
        .map(|i| {
            let page = page_of(s, i);
            let book = s.companion.book(i);
            SlotSummary {
                title: book.map(|b| b.title.clone()),
                document: book.map(|b| b.document.clone()),
                book_id: book.and_then(|b| b.book_id),
                page,
                percentage: book.map(|b| b.percentage(page)),
            }
        })
        .collect();
    BookmarkView {
        slot,
        slots,
        page,
        percentage: book.map(|b| b.percentage(page)),
        book: book.map(|b| SlotBook {
            title: b.title.clone(),
            document: b.document.clone(),
            total_pages: b.total_pages,
            page_offset: b.page_offset,
            story_first_page: b.story().map(|s| s.paper_first),
            story_last_page: b.story().map(|s| s.paper_last),
            checkpoints: b.anchors().len() as u32,
            book_id: b.book_id,
        }),
        pending_stats: (s.companion.outbox.pending_stats() + in_flight.map_or(0, Outbox::pending_stats)) as u32,
        pending_progress: (s.companion.outbox.pending_progress().len() + in_flight.map_or(0, |o| o.pending_progress().len())) as u32,
        pending_reading_seconds: u32::try_from(s.companion.outbox.pending_seconds() + in_flight.map_or(0, Outbox::pending_seconds))
            .unwrap_or(u32::MAX),
        sync_in_progress: in_flight.is_some(),
        hardware_source: s.hardware_source(),
        use_phone_as_bookmark: s.use_phone_as_bookmark,
        device: s.device.as_ref().map(|d| DeviceView {
            id: d.id.clone(),
            name: d.name.clone(),
            last_sync: d.status.as_ref().map(|st| st.synced_at),
            status: d.status.clone(),
        }),
        session: s.session_at(now).map(|session| SessionView {
            started_at: session.started_at,
            page_started_at: s.bookmark.epoch_unix + i64::from(s.bookmark.page_since_s),
            last_activity: session.last_activity,
            ends_at: session.ends_at(s.idle_limit()),
        }),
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
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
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
    fn view_summarises_every_slot_and_the_reading_time_to_send() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.press_at(Button::Up, T0 + 60).unwrap();
        let view = app.press_at(Button::Up, T0 + 150).unwrap();
        assert_eq!(view.pending_reading_seconds, 60 + 90, "the gaps between page turns");

        let view = app.select_slot(2).unwrap();
        assert_eq!(view.slots.len(), 4);
        let dune = &view.slots[0];
        assert_eq!((dune.title.as_deref(), dune.document.as_deref(), dune.page), (Some("Dune"), Some(DOC), 3));
        assert_eq!(dune.percentage, Some(3.0 / 400.0));
        assert!(view.slots[2].title.is_none() && view.slots[2].percentage.is_none());
        assert_eq!(view.slots[2].page, view.page, "the current slot's summary matches the view");
    }

    #[test]
    fn select_slot_and_reject_bad_document() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        assert_eq!(app.select_slot(2).unwrap().slot, 2);
        assert!(app.select_slot(9).is_err());
        assert!(app.assign_book("nope".into(), "x".into(), 10, 0, None, None, None).is_err());
    }

    #[test]
    fn story_mapping_is_applied_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        let story = |first, last| StorySetup { paper_first: first, paper_last: last, ebook_start: 0.125, ebook_end: 0.75 };
        let view = app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story(11, 250)), None, None).unwrap();
        let book = view.book.unwrap();
        assert_eq!((book.story_first_page, book.story_last_page), (Some(11), Some(250)));

        let view = app.set_page(251).unwrap();
        assert_eq!(view.percentage, Some(0.75), "first page after the story = end of the ebook's story");
        assert!(app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story(250, 11)), None, None).is_err());
        assert!(app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story(11, 400)), None, None).is_err());
    }

    fn err_text<T>(result: Result<T>) -> String {
        match result {
            Ok(_) => panic!("expected an error"),
            Err(e) => e.to_string(),
        }
    }

    fn story_11_250() -> StorySetup {
        StorySetup { paper_first: 11, paper_last: 250, ebook_start: 0.125, ebook_end: 0.75 }
    }

    #[test]
    fn book_settings_round_trip_with_the_download_url() {
        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        assert!(app.book_settings().is_none());
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story_11_250()), Some("/api/v1/books/7/download".into()), Some(7)).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.document.as_str(), settings.title.as_str(), settings.total_pages), (DOC, "Dune", 320));
        assert_eq!(settings.story, Some(story_11_250()));
        assert!(settings.checkpoints.is_empty());
        assert_eq!(settings.download_url.as_deref(), Some("/api/v1/books/7/download"));

        // Kept across a reopen.
        drop(app);
        let app = SyncMarkApp::open_at(path, T0).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.download_url.as_deref(), settings.book_id), (Some("/api/v1/books/7/download"), Some(7)));
        let view = app.view();
        assert_eq!((view.book.unwrap().book_id, view.slots[0].book_id, view.slots[1].book_id), (Some(7), Some(7), None));
        assert!(app.select_slot(1).unwrap().book.is_none());
        assert!(app.book_settings().is_none(), "the current slot's book only");
    }

    #[test]
    fn covers_are_cached_next_to_the_state_file_and_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        let covers = dir.path().join("covers");
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, None, None, Some(7)).unwrap();
        assert_eq!(app.cover_path(7), None);
        for id in [7, 8, 9] {
            crate::covers::refresh(&covers, id, T0, 86_400, |_| {
                Ok(syncmark_companion::Cover::Image { bytes: vec![1], content_type: "image/jpeg".into(), etag: Some("\"5\"".into()) })
            })
            .unwrap();
        }
        assert_eq!(app.cover_path(7), Some(covers.join("7-5.jpg").to_string_lossy().into_owned()));
        // 8 is still in the library, 7 is in a slot, 9 is gone.
        app.prune_covers(vec![8]).unwrap();
        assert!(app.cover_path(7).is_some() && app.cover_path(8).is_some() && app.cover_path(9).is_none());
        // Offline: the cached cover stays.
        let offline =
            Connection { server_url: "http://127.0.0.1:9".into(), username: "u".into(), key: "k".into(), device_model: "t".into() };
        assert!(app.refresh_cover(offline, 7, 0).is_err());
        assert!(app.cover_path(7).is_some());
    }

    #[test]
    fn books_saved_before_download_urls_load_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, None, Some("/d".into()), None).unwrap();
        drop(app);
        // Strip the new fields, as an older app version saved them.
        let json = std::fs::read_to_string(&path).unwrap().replace(r#","download_url":"/d""#, "");
        assert!(!json.contains("download_url") && !json.contains("anchors"));
        std::fs::write(&path, json).unwrap();
        let app = SyncMarkApp::open_at(path, T0).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.download_url, settings.checkpoints.len(), settings.total_pages), (None, 0, 320));
    }

    #[test]
    fn adjusting_sync_keeps_page_and_history_and_queues_the_corrected_position() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story_11_250()), Some("/d".into()), None).unwrap();
        app.set_page_at(130, T0 + 10).unwrap();
        app.press_at(Button::Up, T0 + 70).unwrap();
        let before = app.press_at(Button::Up, T0 + 130).unwrap();
        assert_eq!((before.page, before.pending_stats, before.pending_progress), (132, 2, 1));

        // Page 131 is where chapter 12 starts in the ebook (60 %), not 43.75 % as the story says.
        let view =
            app.update_book_settings(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 131, ebook: 0.6 }], None, None).unwrap();
        assert_eq!((view.page, view.pending_stats, view.pending_progress), (132, 2, 1), "page and reading time kept");
        assert_eq!(view.book.as_ref().unwrap().checkpoints, 1);
        let expected = 0.6 + (0.75 - 0.6) / (250.0 - 130.0);
        assert!((view.percentage.unwrap() - expected).abs() < 1e-12);
        let queued = app.queued();
        assert_eq!(queued.pending_progress()[0].page, 132);
        assert_eq!(queued.pending_progress()[0].percentage, view.percentage.unwrap(), "the corrected position is queued");
        assert_eq!(app.book_settings().unwrap().download_url.as_deref(), Some("/d"), "kept when not given");

        // Add and remove single checkpoints.
        let view = app.add_checkpoint(200, 0.7).unwrap();
        assert_eq!(view.book.unwrap().checkpoints, 2);
        let pages: Vec<u16> = app.book_settings().unwrap().checkpoints.iter().map(|c| c.paper_page).collect();
        assert_eq!(pages, [131, 200]);
        let err = err_text(app.add_checkpoint(150, 0.75));
        assert!(err.contains("inside the ebook's story"), "{err}");
        let err = err_text(app.add_checkpoint(150, 0.72));
        assert!(err.contains("same order"), "{err}");
        assert!(err_text(app.add_checkpoint(131, 0.61)).contains("already a checkpoint on page 131"));
        assert_eq!(app.remove_checkpoint(131).unwrap().book.unwrap().checkpoints, 1);
        assert!(app.remove_checkpoint(131).is_err());
        assert_eq!(app.view().pending_stats, 2);

        // Invalid settings change nothing.
        assert!(app
            .update_book_settings(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 5, ebook: 0.6 }], None, None)
            .is_err());
        assert_eq!(app.book_settings().unwrap().checkpoints, vec![Checkpoint { paper_page: 200, ebook: 0.7 }]);

        // Settings can drop the story and keep checkpoints, and set a download URL.
        app.update_book_settings(300, 0, None, vec![Checkpoint { paper_page: 151, ebook: 0.25 }], Some("/new".into()), None).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.total_pages, settings.story, settings.download_url.as_deref()), (300, None, Some("/new")));
        assert_eq!(app.view().percentage, Some(131.0 / 150.0 * 0.25), "page 132: 131 pages behind, before the checkpoint");
    }

    #[test]
    fn adjusting_sync_needs_a_book_and_a_known_page() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        assert!(app.update_book_settings(300, 0, None, vec![], None, None).is_err());
        assert!(app.add_checkpoint(10, 0.1).is_err());

        // A paired bookmark that never synced: the page is unknown, so nothing is queued.
        app.assign_book(DOC.into(), "Dune".into(), 300, 0, None, None, None).unwrap();
        app.pair_device("AA".into(), "SyncMark".into()).unwrap();
        let view = app.add_checkpoint(100, 0.5).unwrap();
        assert_eq!(view.pending_progress, 0);
    }

    #[test]
    fn preview_checks_settings_without_saving() {
        assert_eq!(preview_percentage(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 131, ebook: 0.6 }], 131).unwrap(), 0.6);
        assert_eq!(preview_percentage(400, 0, None, vec![], 100).unwrap(), 0.25);
        let err = preview_percentage(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 300, ebook: 0.6 }], 1).unwrap_err();
        assert!(err.to_string().contains("page from 12 to 250"), "{err}");
        assert!(preview_percentage(0, 0, None, vec![], 1).is_err());
    }

    struct NoDisplay;
    impl syncmark_core::Display for NoDisplay {
        fn show(&mut self, _: &syncmark_core::Screen) {}
    }

    /// The BLE notifications a real bookmark sends on a Sync press.
    #[derive(Default)]
    struct Notifications(Vec<Vec<u8>>);
    impl syncmark_core::Transmitter for Notifications {
        type Error = ();
        fn send(&mut self, frame: &[u8]) -> Result<(), ()> {
            self.0.push(frame.to_vec());
            Ok(())
        }
    }

    fn temp_app(dir: &tempfile::TempDir) -> (SyncMarkApp, String) {
        let path = dir.path().join("s.json").to_string_lossy().into_owned();
        (SyncMarkApp::open_at(path.clone(), T0).unwrap(), path)
    }

    #[test]
    fn hardware_sync_round_trip_clears_the_bookmark_and_queues_stats() {
        use syncmark_core::Bookmark;

        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.pair_device("AA:BB:CC:DD:EE:FF".into(), "SyncMark".into()).unwrap();

        // The hardware: 30 page turns a minute apart (more than one Events frame), then Sync.
        let mut bookmark = Bookmark::<64>::new(0);
        let mut link = Notifications::default();
        for n in 1..=30 {
            bookmark.handle(Input::Up, n * 60, &mut NoDisplay, &mut link);
        }
        bookmark.set_battery_mv(3900);
        bookmark.handle(Input::Sync, 30 * 60 + 5, &mut NoDisplay, &mut link);
        assert_eq!(link.0.len(), 3, "status + 2 events frames");
        assert_eq!(bookmark.pending().len(), 31);

        // The phone: every notification through the FFI; only the last one completes the sync.
        app.begin_hardware_sync();
        let mut outcomes: Vec<FrameOutcome> = link.0.iter().map(|f| app.receive_frame_at(f, T0 + 10_000)).collect();
        let last = outcomes.pop().unwrap();
        assert!(outcomes.iter().all(|o| o.control.is_none() && o.error.is_none()));
        assert!(last.error.is_none(), "{:?}", last.error);
        let summary = last.summary.unwrap();
        // 30 pages read; the 5 s between the last turn and the Sync ended in no page turn, so they
        // are not reading (see syncmark_companion::reading).
        assert_eq!((summary.events, summary.stats_queued, summary.battery_mv), (31, 30, Some(3900)));

        // Every slot's title goes along: the book in slot 1, empty for the others.
        let titles: Vec<Title> = last.titles.iter().map(|t| Title::decode(t).unwrap()).collect();
        assert_eq!(titles.iter().map(|t| (t.slot, t.as_str())).collect::<Vec<_>>(), [(0, "Dune"), (1, ""), (2, ""), (3, "")]);
        assert!(outcomes.iter().all(|o| o.titles.is_empty()), "only with the answer");

        // Back on the bookmark: the Ack clears what was synced.
        let control = Control::decode(&last.control.unwrap()).unwrap();
        assert_eq!(control, Control::Ack { count: 31 });
        bookmark.handle(control.input(), 30 * 60 + 6, &mut NoDisplay, &mut link);
        assert!(bookmark.pending().is_empty());

        // The phone saved before acking: a fresh open sees the stats and the hardware status.
        drop(app);
        let app = SyncMarkApp::open_at(path, T0 + 20_000).unwrap();
        let view = app.view();
        assert_eq!((view.pending_stats, view.pending_progress), (30, 1));
        assert!(view.hardware_source);
        assert_eq!(view.page, 31, "the hardware's page, not the on-screen bookmark's");
        let device = view.device.unwrap();
        assert_eq!(device.id, "AA:BB:CC:DD:EE:FF");
        assert_eq!(device.last_sync, Some(T0 + 10_000));
        let status = device.status.unwrap();
        assert_eq!((status.pages, status.battery_mv, status.events), (vec![31, 1, 1, 1], Some(3900), 31));
    }

    #[test]
    fn undecodable_frame_answers_sync_failed() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        let outcome = app.receive_frame_at(&[9, 9, 9], T0);
        assert_eq!(outcome.control.as_deref(), Some(&sync_failed_control()[..]));
        assert_eq!(Control::decode(&sync_failed_control()), Ok(Control::SyncFailed));
        assert!(outcome.error.is_some() && outcome.summary.is_none());
        assert_eq!(app.view().pending_stats, 0);
    }

    #[test]
    fn unsaved_sync_is_not_acked() {
        use syncmark_core::Bookmark;

        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut bookmark = Bookmark::<8>::new(0);
        let mut link = Notifications::default();
        bookmark.handle(Input::Up, 60, &mut NoDisplay, &mut link);
        bookmark.handle(Input::Sync, 120, &mut NoDisplay, &mut link);

        // The state file cannot be written: its directory is gone.
        drop(dir);
        let mut last = None;
        for frame in &link.0 {
            last = Some(app.receive_frame_at(frame, T0 + 500));
        }
        let last = last.unwrap();
        assert_eq!(Control::decode(&last.control.unwrap()), Ok(Control::SyncFailed));
        assert!(last.error.is_some());
        assert_eq!(app.view().pending_stats, 0, "the in-memory accept was rolled back");
    }

    #[test]
    fn page_source_follows_pairing_and_the_toggle() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.press_at(Button::Up, T0 + 60).unwrap();
        assert!(!app.view().hardware_source);

        let view = app.pair_device("ios-uuid".into(), "SyncMark".into()).unwrap();
        assert!(view.hardware_source && !view.use_phone_as_bookmark);
        assert!(app.press_at(Button::Up, T0 + 120).is_err(), "on-screen buttons are off");
        assert!(app.set_page(5).is_err());
        assert_eq!(app.select_slot(2).unwrap().slot, 2, "slots can still be chosen");
        assert_eq!(app.view().pending_stats, 0, "choosing a slot is not reading");

        let view = app.set_use_phone_as_bookmark(true).unwrap();
        assert!(!view.hardware_source && view.use_phone_as_bookmark);
        assert!(app.press_at(Button::Up, T0 + 180).is_ok());

        let view = app.unpair_device().unwrap();
        assert!(view.device.is_none() && !view.hardware_source && !view.use_phone_as_bookmark);
    }

    #[test]
    fn one_shared_instance_per_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, path) = temp_app(&dir);
        let b = SyncMarkApp::open_at(path.clone(), T0).unwrap();
        assert!(Arc::ptr_eq(&a.inner, &b.inner));
        a.press_at(Button::Up, T0 + 60).unwrap();
        assert_eq!(b.view_at(T0 + 61).page, 2, "a press through one handle is seen by the other");

        let other = SyncMarkApp::open_at(dir.path().join("other.json").to_string_lossy().into_owned(), T0).unwrap();
        assert!(!Arc::ptr_eq(&a.inner, &other.inner));

        // Once every handle is gone, the next open reads the file again.
        drop((a, b));
        let c = SyncMarkApp::open_at(path, T0 + 100).unwrap();
        assert_eq!(c.view_at(T0 + 100).page, 2);
    }

    #[test]
    fn session_starts_on_a_press_or_start_and_lapses_after_the_max_gap() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        assert!(app.view_at(T0).session.is_none());
        assert!(app.press_at(Button::NextSlot, T0 + 1).unwrap().session.is_none(), "changing slot is not reading");
        app.select_slot(0).unwrap();

        let view = app.press_at(Button::Up, T0 + 60).unwrap();
        let session = view.session.unwrap();
        assert_eq!((session.started_at, session.page_started_at, session.ends_at), (T0 + 60, T0 + 60, T0 + 660));

        let session = app.set_page_at(40, T0 + 300).unwrap().session.unwrap();
        assert_eq!((session.started_at, session.last_activity, session.page_started_at), (T0 + 60, T0 + 300, T0 + 300));
        assert!(app.view_at(T0 + 900).session.is_some());
        assert!(app.view_at(T0 + 901).session.is_none(), "idle longer than the reading policy's max gap");

        // "Start reading" begins a session and does not count the time away as reading.
        let session = app.start_session_at(T0 + 5000).unwrap().session.unwrap();
        assert_eq!((session.started_at, session.page_started_at), (T0 + 5000, T0 + 5000));
        app.press_at(Button::Up, T0 + 5030).unwrap();
        assert!(app.end_session_at(T0 + 5040).unwrap().session.is_none());

        // The hardware as page source ends the session and refuses to start one.
        app.press_at(Button::Up, T0 + 5100).unwrap();
        assert!(app.pair_device("AA".into(), "SyncMark".into()).unwrap().session.is_none());
        assert!(app.start_session_at(T0 + 5200).is_err());
    }

    #[test]
    fn failed_sync_keeps_everything_queued() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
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
