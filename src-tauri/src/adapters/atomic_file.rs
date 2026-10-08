//! Replaces a file atomically, for the stores that keep JSON on disk.
//!
//! A write goes to a temp file in the same directory, is synced, then renamed
//! over the old file, so a crash leaves either the old content or the new.
//! The temp file, `.<stem>.<pid>.<n>.json.tmp`, is new for every write and
//! created exclusively with mode 0600, so two app processes never write
//! through one inode and a path already there — a symlink included — is
//! never followed.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Numbers the temp files of this process, so each write gets its own.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Replaces `path` with what `fill` writes, through a synced temp file in
/// the same directory and a rename. The parent directory must exist.
///
/// # Errors
///
/// `InvalidInput` when `path` has no parent or file name; otherwise any
/// error creating, filling or syncing the temp file, or renaming it. The
/// temp file is removed after a failure and the old `path` is left as it was.
pub fn replace(
    path: &Path,
    fill: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path cannot name a file to replace",
        ));
    };
    replace_at(&temp_path(dir, stem), path, fill)
}

/// A temp path in `dir` for replacing the file named `stem`, new for every
/// call. Same directory as the final file, so the rename stays on one
/// filesystem and is atomic.
fn temp_path(dir: &Path, stem: &OsStr) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        ".{}.{}.{n}.json.tmp",
        stem.to_string_lossy(),
        std::process::id()
    ))
}

/// Replaces `path` with what `fill` writes, through `temp`. Fails with
/// `AlreadyExists`, touching nothing, when anything is already at `temp`.
fn replace_at(
    temp: &Path,
    path: &Path,
    fill: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp)?;
    let written = write_synced(file, fill).and_then(|()| fs::rename(temp, path));
    if written.is_err() {
        let _ = fs::remove_file(temp);
    }
    written
}

/// Lets `fill` write to `file`, then syncs it to disk.
fn write_synced(
    file: File,
    fill: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let mut out = BufWriter::new(file);
    fill(&mut out)?;
    out.flush()?;
    out.get_ref().sync_all()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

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
                "leteo-atomic-file-{}-{nanos}-{n}",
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

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn write_new(out: &mut BufWriter<File>) -> io::Result<()> {
        out.write_all(b"new")
    }

    #[test]
    fn replace_writes_the_file_and_leaves_no_temp_file() {
        let scratch = Scratch::new();
        let path = scratch.0.join("settings.json");
        fs::write(&path, b"old").unwrap();

        replace(&path, write_new).unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(listing(&scratch.0), ["settings.json"]);
    }

    #[test]
    fn replace_at_refuses_a_symlink_at_the_temp_path() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        let target = scratch.0.join("target");
        fs::write(&target, b"not the settings").unwrap();
        let path = scratch.0.join("settings.json");
        let temp = temp_path(&scratch.0, OsStr::new("settings"));
        symlink(&target, &temp).unwrap();

        let err = replace_at(&temp, &path, write_new).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&target).unwrap(), b"not the settings");
        assert!(fs::symlink_metadata(&temp)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(fs::symlink_metadata(&path).is_err());
    }

    #[test]
    fn replace_at_refuses_a_regular_file_at_the_temp_path() {
        let scratch = Scratch::new();
        let path = scratch.0.join("settings.json");
        let temp = temp_path(&scratch.0, OsStr::new("settings"));
        fs::write(&temp, b"planted").unwrap();

        let err = replace_at(&temp, &path, write_new).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&temp).unwrap(), b"planted");
        assert!(fs::symlink_metadata(&path).is_err());
    }
}
