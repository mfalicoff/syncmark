//! Book covers from BookOrbit, cached next to the state file in `covers/`.
//!
//! Per BookOrbit book id: the image as `<id>-<etag>.<ext>` (a new name when the cover changes,
//! so image caches keyed by path never show a stale one) and `<id>.json` with its ETag and when
//! it was last checked. A cover is revalidated with `If-None-Match` at most once per `max_age`,
//! and "no cover" is remembered the same way. Covers of books no longer in the library or a
//! slot are pruned, and the cache never holds more than [`MAX_COVERS`].

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use syncmark_companion::{Cover, SyncError};

/// Covers kept at most; the least recently checked go first.
pub const MAX_COVERS: usize = 500;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Meta {
    /// The cached image's file name in the cache directory; `None`: the book has no cover.
    file: Option<String>,
    etag: Option<String>,
    /// Unix seconds of the last check with BookOrbit.
    checked_at: i64,
}

fn meta_path(dir: &Path, book_id: i64) -> PathBuf {
    dir.join(format!("{book_id}.json"))
}

fn read_meta(dir: &Path, book_id: i64) -> Option<Meta> {
    serde_json::from_slice(&std::fs::read(meta_path(dir, book_id)).ok()?).ok()
}

/// The cached cover of `book_id`, if there is one on disk.
pub fn cached(dir: &Path, book_id: i64) -> Option<PathBuf> {
    let path = dir.join(read_meta(dir, book_id)?.file?);
    path.is_file().then_some(path)
}

fn extension(content_type: &str) -> &'static str {
    match content_type.split(';').next().unwrap_or("").trim() {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    }
}

/// Bring the cover of `book_id` up to date, fetching with `fetch(etag)` unless it was checked
/// less than `max_age_s` ago (`0` always checks). Returns the cached file, if any. A failed
/// fetch keeps whatever is cached.
pub fn refresh(
    dir: &Path,
    book_id: i64,
    now: i64,
    max_age_s: i64,
    fetch: impl FnOnce(Option<&str>) -> Result<Cover, SyncError>,
) -> Result<Option<PathBuf>> {
    let old = read_meta(dir, book_id).unwrap_or_default();
    let have_file = old.file.as_ref().is_some_and(|f| dir.join(f).is_file());
    if max_age_s > 0 && old.checked_at > 0 && now - old.checked_at < max_age_s && (have_file || old.file.is_none()) {
        return Ok(cached(dir, book_id));
    }
    // Only revalidate a cover that is still on disk.
    let etag = if have_file { old.etag.as_deref() } else { None };
    let meta = match fetch(etag)? {
        Cover::NotModified if have_file => Meta { checked_at: now, ..old },
        Cover::NotModified | Cover::NoCover => {
            remove_files(dir, book_id, None);
            Meta { file: None, etag: None, checked_at: now }
        }
        Cover::Image { bytes, content_type, etag } => {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            let version: String = etag.as_deref().unwrap_or("0").chars().filter(char::is_ascii_alphanumeric).take(32).collect();
            let file = format!("{book_id}-{version}.{}", extension(&content_type));
            let tmp = dir.join(format!("{file}.tmp"));
            std::fs::write(&tmp, &bytes).with_context(|| format!("writing {}", tmp.display()))?;
            std::fs::rename(&tmp, dir.join(&file))?;
            remove_files(dir, book_id, Some(&file));
            Meta { file: Some(file), etag, checked_at: now }
        }
    };
    std::fs::create_dir_all(dir)?;
    std::fs::write(meta_path(dir, book_id), serde_json::to_vec(&meta)?)?;
    Ok(meta.file.map(|f| dir.join(f)).filter(|p| p.is_file()))
}

/// Remove `book_id`'s images except `keep`.
fn remove_files(dir: &Path, book_id: i64, keep: Option<&str>) {
    let prefix = format!("{book_id}-");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && Some(name.as_str()) != keep {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Delete covers of books not in `keep`, then the least recently checked beyond [`MAX_COVERS`].
pub fn prune(dir: &Path, keep: &[i64]) -> Result<()> {
    let mut known: Vec<(i64, i64)> = Vec::new(); // (checked_at, book id)
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let id = name.split(['-', '.']).next().and_then(|id| id.parse::<i64>().ok());
        match id {
            Some(id) if keep.contains(&id) => {
                if name.ends_with(".json") {
                    known.push((read_meta(dir, id).map_or(0, |m| m.checked_at), id));
                }
            }
            _ => {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    known.sort_unstable_by(|a, b| b.cmp(a));
    for (_, id) in known.into_iter().skip(MAX_COVERS) {
        remove_files(dir, id, None);
        let _ = std::fs::remove_file(meta_path(dir, id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const DAY: i64 = 86_400;

    fn image(etag: &str) -> Cover {
        Cover::Image { bytes: vec![1, 2, 3], content_type: "image/png".into(), etag: Some(format!("\"{etag}\"")) }
    }

    #[test]
    fn caches_revalidates_at_most_once_per_max_age_and_forgets_removed_covers() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("covers");
        assert_eq!(cached(&dir, 7), None);

        let path = refresh(&dir, 7, 1000, DAY, |etag| {
            assert_eq!(etag, None);
            Ok(image("111"))
        })
        .unwrap()
        .unwrap();
        assert_eq!(path, dir.join("7-111.png"));
        assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3]);
        assert_eq!(cached(&dir, 7), Some(path.clone()));

        // Within a day: not asked at all.
        let asked = Cell::new(false);
        let again = refresh(&dir, 7, 1000 + DAY - 1, DAY, |_| {
            asked.set(true);
            Ok(Cover::NoCover)
        });
        assert_eq!((again.unwrap(), asked.get()), (Some(path.clone()), false));

        // After a day: revalidated with the ETag; unchanged.
        let same = refresh(&dir, 7, 1000 + DAY, DAY, |etag| {
            assert_eq!(etag, Some("\"111\""));
            Ok(Cover::NotModified)
        });
        assert_eq!(same.unwrap(), Some(path.clone()));

        // Forced (max age 0): a new cover replaces the old file under a new name.
        let new = refresh(&dir, 7, 1000 + DAY + 1, 0, |_| Ok(image("222"))).unwrap().unwrap();
        assert_eq!(new, dir.join("7-222.png"));
        assert!(!path.exists());

        // An error keeps the cached cover.
        assert!(refresh(&dir, 7, 1000 + 3 * DAY, DAY, |_| Err(SyncError::Transport("offline".into()))).is_err());
        assert_eq!(cached(&dir, 7), Some(new.clone()));

        // Cover removed in BookOrbit: forgotten, and "no cover" is remembered for a day.
        assert_eq!(refresh(&dir, 7, 1000 + 4 * DAY, DAY, |_| Ok(Cover::NoCover)).unwrap(), None);
        assert!(!new.exists() && cached(&dir, 7).is_none());
        let asked = Cell::new(false);
        refresh(&dir, 7, 1000 + 4 * DAY + 5, DAY, |_| {
            asked.set(true);
            Ok(Cover::NoCover)
        })
        .unwrap();
        assert!(!asked.get());
    }

    #[test]
    fn a_deleted_file_is_fetched_again_without_the_etag() {
        let dir = tempfile::tempdir().unwrap();
        let path = refresh(dir.path(), 3, 10, DAY, |_| Ok(image("1"))).unwrap().unwrap();
        std::fs::remove_file(&path).unwrap();
        let path = refresh(dir.path(), 3, 20, DAY, |etag| {
            assert_eq!(etag, None, "nothing to revalidate");
            Ok(image("1"))
        })
        .unwrap();
        assert!(path.unwrap().is_file());
    }

    #[test]
    fn prunes_books_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        for id in [1, 2, 3] {
            refresh(dir.path(), id, 10, DAY, |_| Ok(image("9"))).unwrap();
        }
        std::fs::write(dir.path().join("stray.tmp"), b"x").unwrap();
        prune(dir.path(), &[1, 3]).unwrap();
        assert!(cached(dir.path(), 1).is_some() && cached(dir.path(), 3).is_some());
        assert!(cached(dir.path(), 2).is_none());
        let mut names: Vec<String> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["1-9.png", "1.json", "3-9.png", "3.json"]);
        prune(&dir.path().join("missing"), &[]).unwrap();
    }
}
