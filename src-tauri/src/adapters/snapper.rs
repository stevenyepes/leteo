//! Tells whether snapper is configured on this machine, by listing its
//! configs directory.
//!
//! The probe is read-only: it lstat-s the directory and lists it, and never
//! follows a symlink, runs `snapper` or reads a config. The answer is global,
//! not per Volume — a Reconciliation uses it to say that snapshots can pin
//! deleted data.

use std::fs;
use std::path::Path;

/// Where snapper keeps one file per config.
pub const CONFIGS_DIR: &str = "/etc/snapper/configs";

/// Whether `dir` is a real directory, not a symlink, holding at least one
/// entry.
///
/// Any error — a missing path, a denied listing, an unreadable entry —
/// gives `false`.
pub fn configured(dir: &Path) -> bool {
    let is_dir = fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_dir());
    is_dir
        && fs::read_dir(dir)
            .ok()
            .and_then(|mut entries| entries.next())
            .is_some_and(|entry| entry.is_ok())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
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
            let dir = std::env::temp_dir()
                .join(format!("leteo-snapper-{}-{nanos}-{n}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_directory_with_one_entry_is_configured() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join("root"), b"SUBVOLUME=\"/\"\n").unwrap();
        assert!(configured(&scratch.0));
    }

    #[test]
    fn a_missing_path_is_not_configured() {
        let scratch = Scratch::new();
        assert!(!configured(&scratch.0.join("configs")));
    }

    #[test]
    fn an_empty_directory_is_not_configured() {
        let scratch = Scratch::new();
        assert!(!configured(&scratch.0));
    }

    #[test]
    fn a_regular_file_is_not_configured() {
        let scratch = Scratch::new();
        let file = scratch.0.join("configs");
        fs::write(&file, b"root\n").unwrap();
        assert!(!configured(&file));
    }

    #[test]
    fn a_symlink_to_a_non_empty_directory_is_not_configured() {
        let scratch = Scratch::new();
        let target = scratch.0.join("real");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("root"), b"SUBVOLUME=\"/\"\n").unwrap();
        let link = scratch.0.join("configs");
        symlink(&target, &link).unwrap();
        assert!(configured(&target));
        assert!(!configured(&link));
    }
}
