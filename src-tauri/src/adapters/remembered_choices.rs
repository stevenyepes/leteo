//! Keeps the user's remembered choices about emerald Items on disk, in
//! `<dir>/remembered-choices.json`, so they outlast a restart.
//!
//! The file is a versioned [`RememberedChoices`] envelope. A file that is
//! missing, unreadable, not valid JSON or of another version is no choices,
//! never an error: the selection then seeds from the pre-selection, as on a
//! first run. Every reason other than a missing file is logged as one line
//! naming the file and the reason, never its content. Both reading and
//! writing bound the list with [`RememberedChoices::new`].
//!
//! A write replaces the file through [`atomic_file::replace`], so a crash
//! leaves either the old choices or the new ones. The directory is created
//! with mode 0700 and the file with 0600. Forgetting writes an empty list: no
//! file is ever deleted.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use leteo_core::domain::{RememberedChoice, RememberedChoices, REMEMBERED_CHOICES_SCHEMA_VERSION};

use super::atomic_file;

/// The remembered-choices file under the data dir.
const FILE_NAME: &str = "remembered-choices.json";

/// The remembered-choices file under `dir`.
pub fn file_path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// The current time in Unix seconds; 0 if the clock is before the epoch.
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// Reads the remembered choices under `dir`, bounded as of `now`. A file
/// that cannot be used is an empty list; see the module docs.
pub fn load(dir: &Path, now: i64) -> Vec<RememberedChoice> {
    let path = file_path(dir);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            eprintln!("[leteo] remembered choices {} ignored: {e}", path.display());
            return Vec::new();
        }
    };
    match choices_of(&bytes) {
        Ok(choices) => RememberedChoices::new(choices, now).choices,
        Err(reason) => {
            eprintln!(
                "[leteo] remembered choices {} ignored: {reason}",
                path.display()
            );
            Vec::new()
        }
    }
}

/// The choices in a file's bytes, or why there are none to use.
fn choices_of(bytes: &[u8]) -> Result<Vec<RememberedChoice>, String> {
    let file: RememberedChoices = serde_json::from_slice(bytes)
        .map_err(|e| format!("not a remembered-choices file ({e})"))?;
    if file.schema_version != REMEMBERED_CHOICES_SCHEMA_VERSION {
        return Err(format!(
            "schema version {}, expected {REMEMBERED_CHOICES_SCHEMA_VERSION}",
            file.schema_version
        ));
    }
    Ok(file.choices)
}

/// Writes `choices`, bounded as of `now`, as the remembered choices under
/// `dir`, replacing the file atomically. An empty list forgets them all.
///
/// # Errors
///
/// Any error creating `dir`, writing or syncing the temp file, or renaming
/// it. The temp file is removed after a failure and the old file is left as
/// it was.
pub fn store(dir: &Path, choices: Vec<RememberedChoice>, now: i64) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let file = RememberedChoices::new(choices, now);
    atomic_file::replace(&file_path(dir), |out| {
        serde_json::to_writer(&mut *out, &file).map_err(io::Error::from)
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU32, Ordering};

    use leteo_core::domain::REMEMBERED_CHOICE_MAX_AGE_SECS;
    use serde_json::json;

    use super::*;

    const NOW: i64 = 1_800_000_000;
    const KEY: &str = "/home/u/.npm/_cacache\0npm-cache\0npm cache";

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "leteo-remembered-{}-{nanos}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn choice(key: &str, chosen: bool, seen_at: i64) -> RememberedChoice {
        RememberedChoice {
            key: key.into(),
            chosen,
            seen_at,
        }
    }

    #[test]
    fn a_missing_file_is_no_choices() {
        let dir = Scratch::new();
        assert!(load(&dir.0, NOW).is_empty());
    }

    #[test]
    fn a_stored_list_reads_back() {
        let dir = Scratch::new();
        store(&dir.0, vec![choice(KEY, false, NOW - 5)], NOW).unwrap();
        assert_eq!(load(&dir.0, NOW), vec![choice(KEY, false, NOW - 5)]);
    }

    #[test]
    fn store_creates_the_dir_and_a_private_file() {
        let dir = Scratch::new();
        let nested = dir.0.join("data");
        store(&nested, vec![choice(KEY, true, NOW)], NOW).unwrap();
        let dir_mode = fs::metadata(&nested).unwrap().permissions().mode() & 0o777;
        let file_mode = fs::metadata(file_path(&nested))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
    }

    #[test]
    fn store_writes_the_versioned_envelope() {
        let dir = Scratch::new();
        store(&dir.0, vec![choice(KEY, true, NOW)], NOW).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(file_path(&dir.0)).unwrap()).unwrap();
        assert_eq!(
            json,
            json!({
                "schemaVersion": REMEMBERED_CHOICES_SCHEMA_VERSION,
                "choices": [{ "key": KEY, "chosen": true, "seenAt": NOW }],
            })
        );
    }

    #[test]
    fn store_and_load_drop_choices_past_the_age() {
        let dir = Scratch::new();
        let old = NOW - REMEMBERED_CHOICE_MAX_AGE_SECS - 1;
        store(&dir.0, vec![choice(KEY, true, old)], NOW).unwrap();
        assert!(load(&dir.0, NOW).is_empty());

        // A file written long ago holds a choice that has aged out since.
        store(&dir.0, vec![choice(KEY, true, NOW)], NOW).unwrap();
        assert!(load(&dir.0, NOW + REMEMBERED_CHOICE_MAX_AGE_SECS + 1).is_empty());
    }

    #[test]
    fn an_empty_list_forgets_every_choice_and_keeps_the_file() {
        let dir = Scratch::new();
        store(&dir.0, vec![choice(KEY, true, NOW)], NOW).unwrap();
        store(&dir.0, Vec::new(), NOW).unwrap();
        assert!(file_path(&dir.0).exists());
        assert!(load(&dir.0, NOW).is_empty());
    }

    #[test]
    fn a_corrupt_file_is_no_choices_and_is_left_as_it_was() {
        let dir = Scratch::new();
        fs::write(file_path(&dir.0), b"{\"schemaVersion\":1,\"choi").unwrap();
        assert!(load(&dir.0, NOW).is_empty());
        assert_eq!(
            fs::read(file_path(&dir.0)).unwrap(),
            b"{\"schemaVersion\":1,\"choi"
        );
    }

    #[test]
    fn another_version_is_no_choices() {
        let dir = Scratch::new();
        let file = json!({
            "schemaVersion": REMEMBERED_CHOICES_SCHEMA_VERSION + 1,
            "choices": [{ "key": KEY, "chosen": true, "seenAt": NOW }],
        });
        fs::write(file_path(&dir.0), file.to_string()).unwrap();
        assert!(load(&dir.0, NOW).is_empty());
    }

    #[test]
    fn an_unreadable_path_is_no_choices() {
        let dir = Scratch::new();
        fs::create_dir(file_path(&dir.0)).unwrap();
        assert!(load(&dir.0, NOW).is_empty());
    }

    #[test]
    fn now_is_after_the_epoch() {
        assert!(now_secs() > 0);
    }
}
