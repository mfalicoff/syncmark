//! A small C ABI for the native lock-screen code: the iOS Live Activity's App Intents (Swift)
//! and the Android notification's actions (Kotlin, through the JNI shim in [`crate::jni`]).
//!
//! Every call names the state file and goes through [`SyncMarkApp::open`], so it uses the same
//! in-process instance as Dart when Flutter is running, or loads and saves the file when it is
//! not. Presses carry the timestamp the native code took when the button was tapped.
//!
//! Every function returns a JSON string (free it with [`syncmark_live_free`]):
//! `{"live": LiveView | null, "error": string | null}`. Panics are caught here and returned as
//! errors; they never unwind into Swift, Kotlin or the JVM.

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use anyhow::{anyhow, Result};
use serde::Serialize;

use crate::api::syncmark::{BookmarkView, Button, EbookState, SyncMarkApp};

/// What the lock screen shows. Times are Unix seconds.
#[derive(Debug, Serialize, PartialEq)]
pub struct LiveView {
    /// A reading session is running: show (or keep showing) the controller. `false`: remove it.
    pub active: bool,
    pub title: Option<String>,
    pub page: u16,
    pub total_pages: Option<u16>,
    /// Share of the book read, 0-1.
    pub percentage: Option<f64>,
    pub session_started_at: Option<i64>,
    pub page_started_at: Option<i64>,
    /// When the session lapses unless a page is pressed.
    pub ends_at: Option<i64>,
    /// Page times and positions waiting to be sent to BookOrbit.
    pub pending: u32,
    pub hardware_source: bool,
    /// The book's cached BookOrbit cover (a file path), for the notification's large icon.
    pub cover_path: Option<String>,
    /// How the page stands against the ebook in BookOrbit, one short line (e.g. "In sync with the
    /// ebook", "Ebook ahead at p. 143"); `None` when unknown.
    pub sync_text: Option<String>,
    /// Where the ebook is, as a paper page, for a mark on the progress bar.
    pub ebook_page: Option<u16>,
}

impl LiveView {
    fn of(app: &SyncMarkApp, view: &BookmarkView) -> Self {
        let cover_path = view.book.as_ref().and_then(|b| b.book_id).and_then(|id| app.cover_path(id));
        LiveView { cover_path, ..LiveView::from(view) }
    }
}

/// The lock screen's one line about the ebook.
fn sync_text(v: &BookmarkView) -> Option<String> {
    let e = &v.ebook;
    match e.state {
        EbookState::InSync => Some("In sync with the ebook".into()),
        EbookState::EbookAhead => e.page.map(|p| format!("Ebook ahead at p. {p}")),
        EbookState::PaperAhead if e.queued => Some("Page not sent yet".into()),
        EbookState::PaperAhead => e.page.map(|p| format!("Ebook at p. {p}")),
        EbookState::NoBook | EbookState::NotChecked => None,
    }
}

impl From<&BookmarkView> for LiveView {
    fn from(v: &BookmarkView) -> Self {
        let session = v.session.as_ref();
        LiveView {
            active: session.is_some() && !v.hardware_source,
            title: v.book.as_ref().map(|b| b.title.clone()),
            page: v.page,
            total_pages: v.book.as_ref().map(|b| b.total_pages),
            percentage: v.percentage,
            session_started_at: session.map(|s| s.started_at),
            page_started_at: session.map(|s| s.page_started_at),
            ends_at: session.map(|s| s.ends_at),
            pending: v.pending_stats + v.pending_progress,
            hardware_source: v.hardware_source,
            cover_path: None,
            sync_text: sync_text(v),
            ebook_page: v.ebook.page,
        }
    }
}

#[derive(Serialize)]
struct Reply {
    live: Option<LiveView>,
    error: Option<String>,
}

/// What the lock screen can do.
#[derive(Clone, Copy, Debug)]
pub enum Action {
    View,
    /// `+` (`true`) or `−`.
    Turn {
        forward: bool,
    },
    SetPage(u16),
    Start,
    End,
}

/// Run `action` on the state file at `path` at `now` (Unix seconds) and describe the result as
/// the JSON reply. Never panics.
pub fn run(path: &str, action: Action, now: i64) -> String {
    let outcome = catch_unwind(AssertUnwindSafe(|| apply(path, action, now)))
        .unwrap_or_else(|panic| Err(anyhow!("panic in syncmark: {}", panic_message(&panic))));
    let reply = match outcome {
        Ok(live) => Reply { live: Some(live), error: None },
        Err(e) => {
            // Still describe the state when only the action failed (e.g. a press with the hardware
            // as page source), so the caller can refresh what it shows.
            let live =
                catch_unwind(AssertUnwindSafe(|| SyncMarkApp::open_at(path.to_owned(), now).map(|a| LiveView::of(&a, &a.view_at(now)))))
                    .ok()
                    .and_then(Result::ok);
            Reply { live, error: Some(format!("{e:#}")) }
        }
    };
    serde_json::to_string(&reply).unwrap_or_else(|e| format!(r#"{{"live":null,"error":"{e}"}}"#))
}

fn apply(path: &str, action: Action, now: i64) -> Result<LiveView> {
    let app = SyncMarkApp::open_at(path.to_owned(), now)?;
    let view = match action {
        Action::View => Ok(app.view_at(now)),
        Action::Turn { forward } => app.press_at(if forward { Button::Up } else { Button::Down }, now),
        Action::SetPage(page) => app.set_page_at(page, now),
        Action::Start => app.start_session_at(now),
        Action::End => app.end_session_at(now),
    }?;
    Ok(LiveView::of(&app, &view))
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown".into())
}

fn into_c(json: String) -> *mut c_char {
    // JSON from serde never contains a NUL byte.
    CString::new(json).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// `path` must be null or a valid NUL-terminated string.
unsafe fn call(path: *const c_char, action: Action, now_unix: i64) -> *mut c_char {
    if path.is_null() {
        return into_c(r#"{"live":null,"error":"no state path"}"#.into());
    }
    let path = CStr::from_ptr(path).to_string_lossy().into_owned();
    into_c(run(&path, action, now_unix))
}

/// The current state, for showing or refreshing the lock-screen controller.
///
/// # Safety
/// `path` must be a valid NUL-terminated UTF-8 path to the state file.
#[no_mangle]
pub unsafe extern "C" fn syncmark_live_view(path: *const c_char, now_unix: i64) -> *mut c_char {
    call(path, Action::View, now_unix)
}

/// Turn a page: `delta` > 0 is `+`, otherwise `−`. `now_unix` is when the button was tapped.
///
/// # Safety
/// As [`syncmark_live_view`].
#[no_mangle]
pub unsafe extern "C" fn syncmark_live_turn(path: *const c_char, delta: i32, now_unix: i64) -> *mut c_char {
    call(path, Action::Turn { forward: delta > 0 }, now_unix)
}

/// Go to `page` (typed on the lock screen).
///
/// # Safety
/// As [`syncmark_live_view`].
#[no_mangle]
pub unsafe extern "C" fn syncmark_live_set_page(path: *const c_char, page: i32, now_unix: i64) -> *mut c_char {
    call(path, Action::SetPage(page.clamp(1, i32::from(u16::MAX)) as u16), now_unix)
}

/// Start a reading session.
///
/// # Safety
/// As [`syncmark_live_view`].
#[no_mangle]
pub unsafe extern "C" fn syncmark_live_start(path: *const c_char, now_unix: i64) -> *mut c_char {
    call(path, Action::Start, now_unix)
}

/// End the reading session.
///
/// # Safety
/// As [`syncmark_live_view`].
#[no_mangle]
pub unsafe extern "C" fn syncmark_live_end(path: *const c_char, now_unix: i64) -> *mut c_char {
    call(path, Action::End, now_unix)
}

/// Free a string returned by the functions above.
///
/// # Safety
/// `s` must come from one of them (or be null), and be freed once.
#[no_mangle]
pub unsafe extern "C" fn syncmark_live_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const T0: i64 = 1_800_000_000;
    const DOC: &str = "0123456789abcdef0123456789abcdef";

    fn c_call(f: unsafe extern "C" fn(*const c_char, i64) -> *mut c_char, path: &CString, now: i64) -> Value {
        unsafe {
            let raw = f(path.as_ptr(), now);
            let json = CStr::from_ptr(raw).to_str().unwrap().to_owned();
            syncmark_live_free(raw);
            serde_json::from_str(&json).unwrap()
        }
    }

    fn c_turn(path: &CString, delta: i32, now: i64) -> Value {
        unsafe {
            let raw = syncmark_live_turn(path.as_ptr(), delta, now);
            let v = serde_json::from_str(CStr::from_ptr(raw).to_str().unwrap()).unwrap();
            syncmark_live_free(raw);
            v
        }
    }

    fn c_set_page(path: &CString, page: i32, now: i64) -> Value {
        unsafe {
            let raw = syncmark_live_set_page(path.as_ptr(), page, now);
            let v = serde_json::from_str(CStr::from_ptr(raw).to_str().unwrap()).unwrap();
            syncmark_live_free(raw);
            v
        }
    }

    #[test]
    fn c_abi_round_trip_shares_the_instance_dart_holds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("syncmark.json");
        // "Dart" holds the app open, as the running Flutter app does.
        let dart = SyncMarkApp::open_at(path.to_string_lossy().into_owned(), T0).unwrap();
        dart.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        // Native spells the path differently; it must still find the same instance.
        let native_path = CString::new(dir.path().join(".").join("syncmark.json").to_string_lossy().into_owned()).unwrap();

        let v = c_call(syncmark_live_view, &native_path, T0 + 1);
        assert_eq!(v["error"], Value::Null);
        assert_eq!(v["live"]["active"], false, "no session before the first press");
        assert_eq!(v["live"]["title"], "Dune");

        // Lock-screen +: recorded at the tap's timestamp, visible to Dart straight away.
        let v = c_turn(&native_path, 1, T0 + 90);
        assert_eq!((v["live"]["page"].as_u64(), v["live"]["active"].as_bool()), (Some(2), Some(true)));
        assert_eq!(v["live"]["session_started_at"], T0 + 90);
        assert_eq!(v["live"]["ends_at"], T0 + 90 + 600);
        let view = dart.view_at(T0 + 91);
        assert_eq!((view.page, view.pending_stats), (2, 1));

        // Dart presses next; native sees it.
        dart.press_at(Button::Up, T0 + 150).unwrap();
        let v = c_turn(&native_path, -1, T0 + 200);
        assert_eq!(v["live"]["page"], 2);
        assert_eq!(v["live"]["page_started_at"], T0 + 200);

        // Typed page: progress queued for BookOrbit, no reading time for the jump.
        let v = c_set_page(&native_path, 57, T0 + 260);
        assert_eq!(v["live"]["page"], 57);
        let view = dart.view_at(T0 + 261);
        assert_eq!((view.page, view.pending_progress), (57, 1));
        assert_eq!(v["live"]["sync_text"], "Page not sent yet");
        assert_eq!(v["live"]["ebook_page"], Value::Null);

        let v = c_call(syncmark_live_end, &native_path, T0 + 300);
        assert_eq!(v["live"]["active"], false);
        assert!(dart.view_at(T0 + 301).session.is_none());
        drop(dart);

        // Without Dart, native loads the file itself, and what it did was saved.
        let v = c_call(syncmark_live_view, &native_path, T0 + 400);
        assert_eq!(v["live"]["page"], 57);
    }

    #[test]
    fn press_timestamps_are_the_taps_not_the_upload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json").to_string_lossy().into_owned();
        let app = SyncMarkApp::open_at(path.clone(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        run(&path, Action::Start, T0 + 10);
        run(&path, Action::Turn { forward: true }, T0 + 70);
        run(&path, Action::Turn { forward: true }, T0 + 115);

        // What will be uploaded: page 1 read from T0+10 for 60 s, page 2 from T0+70 for 45 s.
        let mut backend = syncmark_companion::bookorbit::MemoryBackend::default();
        app.queued().flush(&mut backend);
        let events: Vec<(u16, i64, u32)> =
            backend.uploads.iter().flatten().flat_map(|b| b.events.iter().map(|e| (e.page, e.start_time, e.duration_seconds))).collect();
        assert_eq!(events, [(1, T0 + 10, 60), (2, T0 + 70, 45)]);
    }

    #[test]
    fn errors_are_reported_with_the_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json").to_string_lossy().into_owned();
        let app = SyncMarkApp::open_at(path.clone(), T0).unwrap();
        app.pair_device("AA".into(), "SyncMark".into()).unwrap();
        let v: Value = serde_json::from_str(&run(&path, Action::Turn { forward: true }, T0 + 5)).unwrap();
        assert!(v["error"].as_str().unwrap().contains("page source"));
        assert_eq!((v["live"]["active"].as_bool(), v["live"]["hardware_source"].as_bool()), (Some(false), Some(true)));

        let missing = CString::new(dir.path().join("no/such/dir/s.json").to_string_lossy().into_owned()).unwrap();
        let v = c_call(syncmark_live_view, &missing, T0);
        assert!(v["error"].is_string() && v["live"].is_null());
        let v: Value = serde_json::from_str(&unsafe {
            let raw = syncmark_live_view(std::ptr::null(), T0);
            let s = CStr::from_ptr(raw).to_str().unwrap().to_owned();
            syncmark_live_free(raw);
            s
        })
        .unwrap();
        assert_eq!(v["error"], "no state path");
    }

    #[test]
    fn panics_do_not_cross_the_boundary() {
        let msg = catch_unwind(|| panic!("boom")).map_err(|p| panic_message(&*p)).unwrap_err();
        assert_eq!(msg, "boom");
    }
}
