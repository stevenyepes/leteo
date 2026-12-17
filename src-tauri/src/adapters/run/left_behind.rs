//! What a Step that did not end done left of the trees it was removing.
//!
//! `rm -rf` goes on past an entry it cannot remove, so a Step that fails or
//! is stopped may have removed most of its trees. Measuring what is left
//! lets the Run count the rest as deleted (D307), instead of nothing.
//!
//! The walk is read-only and as the user: it `lstat`s each entry, never
//! follows a symlink, never leaves the device of the tree it starts from,
//! and counts each hard-linked file once. Any doubt gives no figure: an
//! entry that cannot be read, or a walk over its time or entry budget, is
//! `None`, so the Run never counts as deleted what it could not see go.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long one measurement may take before it gives up.
pub const TIME_BUDGET: Duration = Duration::from_secs(2);

/// How many entries one measurement reads before it gives up.
pub const ENTRY_BUDGET: u64 = 200_000;

/// The on-disk bytes, `st_blocks × 512`, still under `trees`: every entry
/// on each tree's own device, the trees themselves included. A tree that no
/// longer exists holds 0. `None` when an entry other than a vanished one
/// cannot be read, or the walk exceeds [`TIME_BUDGET`] or [`ENTRY_BUDGET`].
pub fn measure(trees: &[PathBuf]) -> Option<u64> {
    measure_within(trees, TIME_BUDGET, ENTRY_BUDGET)
}

/// [`measure`] with its budgets given.
pub fn measure_within(trees: &[PathBuf], time: Duration, entries: u64) -> Option<u64> {
    let started = Instant::now();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut read: u64 = 0;
    let mut bytes: u64 = 0;
    for tree in trees {
        let meta = match fs::symlink_metadata(tree) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        let dev = meta.dev();
        let mut stack: Vec<(PathBuf, fs::Metadata)> = vec![(tree.clone(), meta)];
        while let Some((path, meta)) = stack.pop() {
            read += 1;
            if read > entries || started.elapsed() > time {
                return None;
            }
            if meta.dev() != dev {
                continue;
            }
            if meta.nlink() < 2 || meta.is_dir() || seen.insert((meta.dev(), meta.ino())) {
                bytes = bytes.saturating_add(meta.blocks().saturating_mul(512));
            }
            if !meta.is_dir() {
                continue;
            }
            let listing = match fs::read_dir(&path) {
                Ok(listing) => listing,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            for entry in listing {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(_) => return None,
                };
                match entry.metadata() {
                    Ok(child) => stack.push((entry.path(), child)),
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::{AtomicU32, Ordering};

    use std::path::Path;

    use super::*;

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("leteo-left-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn disk(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().blocks() * 512
    }

    #[test]
    fn a_missing_tree_holds_nothing() {
        let scratch = Scratch::new();
        let gone = scratch.0.join("gone");
        assert_eq!(measure(&[gone]), Some(0));
        assert_eq!(measure(&[]), Some(0));
    }

    #[test]
    fn counts_every_entry_left_once_and_never_follows_a_symlink() {
        let scratch = Scratch::new();
        let tree = scratch.0.join("tree");
        let sub = tree.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a"), vec![7u8; 64 * 1024]).unwrap();
        fs::hard_link(sub.join("a"), tree.join("a-again")).unwrap();
        let outside = scratch.0.join("outside");
        fs::write(&outside, vec![1u8; 256 * 1024]).unwrap();
        symlink(&outside, tree.join("link")).unwrap();

        let expected = disk(&tree) + disk(&sub) + disk(&sub.join("a")) + disk(&tree.join("link"));
        assert_eq!(measure(std::slice::from_ref(&tree)), Some(expected));
        // A file given as its own tree is measured too.
        assert_eq!(
            measure(&[tree, outside.clone()]),
            Some(expected + disk(&outside))
        );
    }

    #[test]
    fn an_unreadable_directory_gives_no_figure() {
        let scratch = Scratch::new();
        let locked = scratch.0.join("locked");
        fs::create_dir_all(locked.join("inner")).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads any directory, so the check only holds as a user.
        let readable = fs::read_dir(&locked).is_ok();
        let measured = measure(std::slice::from_ref(&locked));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert_eq!(measured, None);
        }
    }

    #[test]
    fn a_read_only_directory_is_measured_like_any_other() {
        let scratch = Scratch::new();
        let src = scratch.0.join("wt/src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("main.rs"), b"fn main() {}\n").unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o555)).unwrap();
        let measured = measure(&[scratch.0.join("wt")]);
        fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(measured.is_some_and(|bytes| bytes > 0));
    }

    #[test]
    fn a_walk_past_its_budget_gives_no_figure() {
        let scratch = Scratch::new();
        for name in ["a", "b", "c"] {
            fs::write(scratch.0.join(name), b"x").unwrap();
        }
        let trees = [scratch.0.clone()];
        assert_eq!(measure_within(&trees, TIME_BUDGET, 2), None);
        assert!(measure_within(&trees, TIME_BUDGET, 4).is_some());
        assert_eq!(measure_within(&trees, Duration::ZERO, ENTRY_BUDGET), None);
    }
}
