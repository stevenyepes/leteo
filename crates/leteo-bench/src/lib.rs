//! Scanner benchmark for OQ1: does an in-process walker match `du -sx`?
//!
//! [`walk`] is a parallel walker on `std::fs`, `std::thread` and
//! `std::sync::mpsc`. It reproduces GNU du's counting rules, so its totals can
//! be compared with `du -sxb` and `du -sxB1` byte for byte:
//!
//! - every entry is `lstat`ed once and never followed;
//! - an entry on another `st_dev` than the root is skipped entirely;
//! - apparent size counts `st_size` of regular files and symlinks only, as du's
//!   `usable_st_size` does, so directories and special files add 0;
//! - on-disk size counts `st_blocks * 512` of every entry, directories included;
//! - a non-directory with `st_nlink > 1` counts once per `(dev, ino)`.

use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

/// What one walk measured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    /// Bytes as `du -sxb` counts them.
    pub apparent: u64,
    /// Bytes as `du -sxB1` counts them: `st_blocks * 512`.
    pub disk: u64,
    /// Entries `lstat`ed on the root's device, the root included.
    pub entries: u64,
    /// Directories that could not be listed and entries that could not be stat'ed.
    pub errors: u64,
}

impl Totals {
    fn add(&mut self, other: &Totals) {
        self.apparent += other.apparent;
        self.disk += other.disk;
        self.entries += other.entries;
        self.errors += other.errors;
    }
}

/// A hard-linked non-directory: its inode key and its sizes, counted once.
type Linked = ((u64, u64), u64, u64);

/// What a worker sends the coordinator for one directory it listed.
struct DirReport {
    totals: Totals,
    linked: Vec<Linked>,
}

fn apparent_of(meta: &Metadata) -> u64 {
    let ft = meta.file_type();
    if ft.is_file() || ft.is_symlink() {
        meta.size()
    } else {
        0
    }
}

fn disk_of(meta: &Metadata) -> u64 {
    meta.blocks() * 512
}

/// Counts one entry into `totals`, or into `linked` when it must be deduplicated.
fn count(meta: &Metadata, totals: &mut Totals, linked: &mut Vec<Linked>) {
    totals.entries += 1;
    if !meta.is_dir() && meta.nlink() > 1 {
        linked.push(((meta.dev(), meta.ino()), apparent_of(meta), disk_of(meta)));
    } else {
        totals.apparent += apparent_of(meta);
        totals.disk += disk_of(meta);
    }
}

/// Lists one directory: counts its children and returns the subdirectories to descend.
fn scan_dir(dir: &Path, root_dev: u64) -> (DirReport, Vec<PathBuf>) {
    let mut report = DirReport {
        totals: Totals::default(),
        linked: Vec::new(),
    };
    let mut subdirs = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            // du still counts the directory's own inode (the parent did) and
            // reports the error; its contents are skipped.
            report.totals.errors += 1;
            return (report, subdirs);
        }
    };
    for entry in entries {
        // `DirEntry::metadata` is `fstatat(…, AT_SYMLINK_NOFOLLOW)`: one lstat, no follow.
        let (path, meta) = match entry.and_then(|e| e.metadata().map(|m| (e.path(), m))) {
            Ok(pair) => pair,
            Err(_) => {
                report.totals.errors += 1;
                continue;
            }
        };
        if meta.dev() != root_dev {
            continue;
        }
        count(&meta, &mut report.totals, &mut report.linked);
        if meta.is_dir() {
            subdirs.push(path);
        }
    }
    (report, subdirs)
}

/// What the workers share: directories waiting, how many are queued or in
/// progress, and whether the walk was told to stop early.
struct QueueState {
    dirs: Vec<PathBuf>,
    pending: usize,
    stop: bool,
}

/// The shared work queue: one mutex-guarded LIFO for every worker.
///
/// A single lock is enough here. On btrfs with 16 workers the walk spends its
/// time in the kernel's `getdents64` and `statx`, about 2.4 s of CPU (mostly
/// system time) for 0.6 s of wall, so per-worker deques with stealing would
/// buy nothing measurable. LIFO keeps the queue depth near the tree's depth
/// times its fan-out instead of its widest level.
struct Queue<'a> {
    state: Mutex<QueueState>,
    ready: Condvar,
    cancel: Option<&'a AtomicBool>,
}

impl<'a> Queue<'a> {
    fn new(root: PathBuf, cancel: Option<&'a AtomicBool>) -> Self {
        Queue {
            state: Mutex::new(QueueState {
                dirs: vec![root],
                pending: 1,
                stop: false,
            }),
            ready: Condvar::new(),
            cancel,
        }
    }

    fn lock(&self) -> MutexGuard<'_, QueueState> {
        // Every critical section leaves the state consistent, so a poisoned
        // lock is still safe to use.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Blocks until a directory is available, or returns `None` once the walk
    /// is done, cancelled or stopped.
    ///
    /// A waiting worker is woken by [`Queue::finish`] or [`Queue::stop`]. A
    /// worker only waits while another one holds a directory, so a cancel is
    /// seen within one directory listing even though setting the flag wakes
    /// no one.
    fn next(&self) -> Option<PathBuf> {
        let mut state = self.lock();
        loop {
            if state.stop || self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return None;
            }
            if let Some(dir) = state.dirs.pop() {
                return Some(dir);
            }
            if state.pending == 0 {
                return None;
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Marks one directory finished and queues its subdirectories.
    fn finish(&self, subdirs: Vec<PathBuf>) {
        let mut state = self.lock();
        state.pending += subdirs.len();
        state.pending -= 1;
        state.dirs.extend(subdirs);
        self.ready.notify_all();
    }

    /// Ends the walk for every worker, including those waiting in [`Queue::next`].
    fn stop(&self) {
        self.lock().stop = true;
        self.ready.notify_all();
    }
}

/// Stops the queue if its worker unwinds.
///
/// A worker that panics holding a directory never calls [`Queue::finish`],
/// so `pending` would never reach 0 and every other worker would wait
/// forever. The guard turns that hang into a stopped walk, which
/// [`walk`] then reports as an error.
struct StopOnPanic<'q, 'a>(&'q Queue<'a>);

impl Drop for StopOnPanic<'_, '_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.stop();
        }
    }
}

/// How a walk runs. The default is what the OQ1 bench measured.
#[derive(Debug, Clone, Copy, Default)]
pub struct WalkOptions<'a> {
    /// Worker threads. `None` uses `std::thread::available_parallelism()`. A
    /// background Scan should cap this: the walk is bound by kernel time, and
    /// all 16 workers used about 1.6× du's total CPU.
    pub threads: Option<NonZeroUsize>,
    /// Checked before each directory is taken. Once it is set, the walk stops
    /// and returns [`io::ErrorKind::Interrupted`].
    pub cancel: Option<&'a AtomicBool>,
}

/// Walks `root` with the default [`WalkOptions`] and no progress reporting.
pub fn walk_std(root: &Path) -> io::Result<Totals> {
    walk(root, WalkOptions::default(), |_| {})
}

/// Walks `root` and returns its totals, counted as GNU du counts them.
///
/// Workers pull directories from a shared queue and send one report per
/// directory over `mpsc`. The calling thread is the coordinator: it sums the
/// reports, owns the `(dev, ino)` set that deduplicates hard links, and calls
/// `progress` with the running totals after each directory. Only the
/// coordinator touches the totals, so they need no lock.
///
/// # Errors
///
/// - the root cannot be `lstat`ed;
/// - no worker thread could be spawned;
/// - `options.cancel` was set ([`io::ErrorKind::Interrupted`]);
/// - a worker panicked.
///
/// Unreadable entries below the root are not errors: they are counted in
/// [`Totals::errors`], as du reports them and carries on. Partial totals are
/// never returned as if the walk had finished.
pub fn walk(
    root: &Path,
    options: WalkOptions<'_>,
    mut progress: impl FnMut(&Totals),
) -> io::Result<Totals> {
    let root_meta = fs::symlink_metadata(root)?;
    let root_dev = root_meta.dev();
    let mut totals = Totals::default();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut linked = Vec::new();
    count(&root_meta, &mut totals, &mut linked);
    absorb(&mut totals, &mut seen, linked);
    if !root_meta.is_dir() {
        progress(&totals);
        return Ok(totals);
    }

    let workers = options
        .threads
        .or_else(|| thread::available_parallelism().ok())
        .map_or(1, NonZeroUsize::get);
    let queue = Queue::new(root.to_path_buf(), options.cancel);
    let (tx, rx) = mpsc::channel::<DirReport>();
    let (spawn_error, panicked) = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        let mut spawn_error = None;
        for i in 0..workers {
            let tx = tx.clone();
            let queue = &queue;
            let spawned = thread::Builder::new()
                .name(format!("leteo-walk-{i}"))
                .spawn_scoped(scope, move || {
                    let _guard = StopOnPanic(queue);
                    while let Some(dir) = queue.next() {
                        let (report, subdirs) = scan_dir(&dir, root_dev);
                        // A send fails only if the coordinator is gone, and the
                        // coordinator outlives every worker. The walk still ends.
                        let _ = tx.send(report);
                        queue.finish(subdirs);
                    }
                });
            match spawned {
                Ok(handle) => handles.push(handle),
                Err(e) => {
                    queue.stop();
                    spawn_error = Some(e);
                    break;
                }
            }
        }
        drop(tx);
        for report in rx {
            totals.add(&report.totals);
            absorb(&mut totals, &mut seen, report.linked);
            progress(&totals);
        }
        // Joining here, rather than letting the scope join, turns a worker
        // panic into an error instead of a panic in the caller.
        let panicked = handles.into_iter().any(|h| h.join().is_err());
        (spawn_error, panicked)
    });
    if let Some(e) = spawn_error {
        return Err(e);
    }
    if panicked {
        return Err(io::Error::other("a walker thread panicked"));
    }
    if options.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "walk cancelled"));
    }
    Ok(totals)
}

fn absorb(totals: &mut Totals, seen: &mut HashSet<(u64, u64)>, linked: Vec<Linked>) {
    for (key, apparent, disk) in linked {
        if seen.insert(key) {
            totals.apparent += apparent;
            totals.disk += disk;
        }
    }
}

/// This process's peak resident set size in kB: `VmHWM` from `/proc/self/status`.
pub fn peak_rss_kb() -> io::Result<u64> {
    let status = fs::read_to_string("/proc/self/status")?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no VmHWM line"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    /// A worker that panics holding a directory must not leave the others
    /// waiting forever.
    #[test]
    fn a_panicking_worker_releases_the_waiting_ones() {
        // Unscoped threads, so a regression fails on the timeout below instead
        // of hanging the test binary on a scope join.
        let queue = Arc::new(Queue::new(PathBuf::from("/root-dir"), None));
        let (taken_tx, taken_rx) = mpsc::channel();
        let crashing = thread::spawn({
            let queue = Arc::clone(&queue);
            move || {
                let _guard = StopOnPanic(&queue);
                taken_tx.send(queue.next()).unwrap();
                // Give the other worker time to start waiting.
                thread::sleep(Duration::from_millis(50));
                panic!("worker panics holding the only directory");
            }
        });
        // The crashing worker holds the root: the queue is empty, one directory pending.
        assert!(taken_rx.recv().unwrap().is_some());
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn({
            let queue = Arc::clone(&queue);
            move || done_tx.send(queue.next()).unwrap()
        });
        let next = done_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the waiting worker hung after the other one panicked");
        assert_eq!(next, None);
        assert!(crashing.join().is_err());
    }

    #[test]
    fn a_stopped_queue_hands_out_nothing() {
        let queue = Queue::new(PathBuf::from("/root-dir"), None);
        queue.stop();
        assert_eq!(queue.next(), None);
    }

    #[test]
    fn a_cancelled_queue_hands_out_nothing() {
        let cancel = AtomicBool::new(true);
        let queue = Queue::new(PathBuf::from("/root-dir"), Some(&cancel));
        assert_eq!(queue.next(), None);
    }
}
