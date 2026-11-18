//! Fixture tests for the walker's counting rules and its run controls.
//!
//! Fixtures are left under `temp_dir()` with the `leteo-bench-` prefix: tests
//! never delete (AGENTS.md §6), and `/tmp` is a tmpfs cleared at boot on Arch.

use std::fs;
use std::io::ErrorKind;
use std::num::NonZeroUsize;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use leteo_bench::{walk, walk_std, Totals, WalkOptions};

static N: AtomicU32 = AtomicU32::new(0);

fn fixture() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("leteo-bench-{}-{nanos}-{n}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

fn link_len(path: &Path) -> u64 {
    fs::symlink_metadata(path).unwrap().len()
}

/// du's total for `flag` and the number of errors it reported.
///
/// For `-sxb` the total is normalised to the walker's rule that directories
/// add 0 apparent bytes: GNU du 9.x counts a directory's apparent size as 0,
/// but 8.x (Ubuntu 22.04, which CI runs) adds its `st_size`, 4096 on ext4.
/// When the installed du counts directories, their `st_size` is subtracted.
fn du_with_errors(flag: &str, root: &Path) -> (u64, u64) {
    let (total, errors) = du_raw(flag, root);
    if flag != "-sxb" || !du_counts_dir_sizes() {
        return (total, errors);
    }
    (total - dir_sizes(root), errors)
}

/// Whether the installed du adds a directory's `st_size` to `-sxb`, probed
/// on an empty directory of its own.
fn du_counts_dir_sizes() -> bool {
    let probe = fixture();
    let (total, _) = du_raw("-sxb", &probe);
    total != 0 && total == link_len(&probe)
}

/// The `st_size` of every directory at or under `root`, `root` included,
/// on its filesystem and never through a symlink, as `du -x` walks them. A
/// directory that cannot be listed still counts its own size, as in du.
fn dir_sizes(root: &Path) -> u64 {
    let meta = fs::symlink_metadata(root).unwrap();
    if !meta.is_dir() {
        return 0;
    }
    let below: u64 = match fs::read_dir(root) {
        Ok(entries) => entries.map(|entry| dir_sizes(&entry.unwrap().path())).sum(),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => 0,
        Err(e) => panic!("{root:?}: {e}"),
    };
    meta.len() + below
}

/// du's raw total for `flag` and the number of errors it reported.
fn du_raw(flag: &str, root: &Path) -> (u64, u64) {
    // `du` missing fails the test rather than skipping it (AGENTS.md §7).
    let out = Command::new("du").arg(flag).arg(root).output().unwrap();
    let total = String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let errors = String::from_utf8(out.stderr)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("du:"))
        .count() as u64;
    (total, errors)
}

fn du(flag: &str, root: &Path) -> u64 {
    let (total, errors) = du_with_errors(flag, root);
    assert_eq!(errors, 0, "du {flag} reported errors");
    total
}

/// Nested directories, an empty one, a dotfile, a hard link, a symlink to a
/// directory and 200 files of varied sizes.
fn mixed_tree() -> PathBuf {
    let root = fixture();
    fs::create_dir_all(root.join("a/b/c")).unwrap();
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join(".dotfile"), vec![1u8; 4_321]).unwrap();
    fs::write(root.join("a/b/c/deep"), vec![2u8; 70_000]).unwrap();
    fs::write(root.join("a/small"), b"x").unwrap();
    fs::hard_link(root.join("a/b/c/deep"), root.join("hard")).unwrap();
    symlink("a/b", root.join("sym")).unwrap();
    for i in 0..200 {
        fs::write(root.join(format!("a/b/f{i}")), vec![3u8; i * 37]).unwrap();
    }
    root
}

fn with_threads(n: usize) -> WalkOptions<'static> {
    WalkOptions {
        threads: NonZeroUsize::new(n),
        ..WalkOptions::default()
    }
}

#[test]
fn symlink_to_dir_is_not_followed() {
    let root = fixture();
    fs::create_dir(root.join("d")).unwrap();
    fs::write(root.join("d/f"), vec![0u8; 10_000]).unwrap();
    symlink("d", root.join("link")).unwrap();

    let t = walk_std(&root).unwrap();
    // Directories add 0 apparent bytes, as in du; the link adds its own lstat size.
    assert_eq!(t.apparent, 10_000 + link_len(&root.join("link")));
    assert_eq!(t.entries, 4);
}

#[test]
fn hard_linked_file_is_counted_once() {
    let root = fixture();
    fs::write(root.join("f"), vec![0u8; 10_000]).unwrap();
    fs::hard_link(root.join("f"), root.join("g")).unwrap();

    let t = walk_std(&root).unwrap();
    assert_eq!(t.apparent, 10_000);
    assert_eq!(t.disk, du("-sxB1", &root));
}

#[test]
fn std_walker_matches_du_on_a_mixed_tree() {
    let root = mixed_tree();

    let t = walk_std(&root).unwrap();
    assert_eq!(t.errors, 0);
    assert_eq!(t.apparent, du("-sxb", &root), "apparent vs du -sxb");
    assert_eq!(t.disk, du("-sxB1", &root), "on-disk vs du -sxB1");
}

#[test]
fn a_single_worker_counts_the_same_as_many() {
    let root = mixed_tree();

    let many = walk(&root, with_threads(8), |_| {}).unwrap();
    let one = walk(&root, with_threads(1), |_| {}).unwrap();
    assert_eq!(one, many);
    assert_eq!(one, walk_std(&root).unwrap());
}

#[test]
fn unreadable_directory_is_an_error_as_in_du() {
    let root = mixed_tree();
    let locked = root.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("hidden"), vec![4u8; 9_000]).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

    let t = walk_std(&root).unwrap();
    // Root bypasses the mode bits, so compare with du rather than expect 1.
    let (apparent, du_errors) = du_with_errors("-sxb", &root);
    let (disk, _) = du_with_errors("-sxB1", &root);
    assert_eq!(t.errors, du_errors, "error count vs du");
    assert_eq!(t.apparent, apparent, "apparent vs du -sxb");
    assert_eq!(t.disk, disk, "on-disk vs du -sxB1");
}

#[test]
fn a_cancelled_walk_returns_interrupted() {
    let root = mixed_tree();
    let cancel = AtomicBool::new(true);
    let options = WalkOptions {
        cancel: Some(&cancel),
        ..WalkOptions::default()
    };

    let err = walk(&root, options, |_| {}).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Interrupted);
}

#[test]
fn progress_ends_at_the_final_totals() {
    let root = mixed_tree();
    let mut seen: Vec<Totals> = Vec::new();

    let t = walk(&root, with_threads(4), |p| seen.push(*p)).unwrap();
    // One call per directory listed: the root, a, a/b, a/b/c and empty.
    assert_eq!(seen.len(), 5);
    assert!(seen.windows(2).all(|w| w[0].entries <= w[1].entries));
    assert_eq!(seen.last(), Some(&t));
}

#[test]
fn a_file_root_counts_only_itself() {
    let root = fixture();
    let file = root.join("f");
    fs::write(&file, vec![5u8; 12_345]).unwrap();

    let t = walk_std(&file).unwrap();
    assert_eq!(t.entries, 1);
    assert_eq!(t.apparent, du("-sxb", &file));
    assert_eq!(t.disk, du("-sxB1", &file));
}
