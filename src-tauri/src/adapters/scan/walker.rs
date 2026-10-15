//! The Scan's walker: a parallel walk on `std::fs`, `std::thread` and
//! `std::sync::mpsc`, ported from the OQ1 bench walker (D25, D26) rather
//! than imported, since `src-tauri` never depends on `leteo-bench`.
//!
//! It only walks. Which directories a detector claims is decided by the
//! visitor the engine passes to [`walk`]; the walker counts bytes for
//! whichever [`Owner`] the visitor names. It counts as GNU du counts on disk:
//!
//! - every entry is `lstat`ed once and never followed;
//! - an entry on another `st_dev` than the root is dropped before it is
//!   counted, queued or listed;
//! - on-disk size is `st_blocks * 512` of every entry, directories included;
//!   a directory's own bytes go to the owner of that directory, not its
//!   parent;
//! - a non-directory with `st_nlink > 1` counts once per `(dev, ino)` in the
//!   whole walk, for the owner it is first seen under (S6).
//!
//! Descent goes only through [`may_enter`]; a directory whose path is in
//! [`WalkOptions::skip`] (another mount's target, S7) is not entered. An
//! entry whose path is in [`WalkOptions::exclude`] (the user's excluded
//! paths) is listed in its parent's evidence, so excluding it never changes
//! how the parent is classified, but it is neither counted nor queued.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use leteo_core::detectors::walk::may_enter;
use leteo_core::domain::{DirEvidence, Entry, EntryKind, ProjectContext};

use super::evidence::{entry_kind, note_file, Wanted};

/// Whose size a directory's bytes count towards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// No detector claimed it and it is not a `~/.cache` entry.
    Unclaimed,
    /// Inside the `n`th claimed Item. Nothing in it is classified.
    Item(usize),
    /// Inside the `m`th unclaimed directory directly in `~/.cache`.
    CacheEntry(usize),
}

/// One directory waiting to be listed.
#[derive(Debug)]
pub struct Unit {
    /// The directory's path.
    pub path: PathBuf,
    /// The device of the root it was reached from. Nothing on another device
    /// is counted or entered.
    pub scan_dev: u64,
    /// Who its bytes count towards until the visitor says otherwise.
    /// [`Owner::Item`] means it is only sized, never offered to the visitor.
    pub owner: Owner,
    /// Its parent's evidence, unless it is a root or inside a claimed Item.
    pub parent: Option<Arc<DirEvidence>>,
    /// The repository context it was reached in: its parent's.
    pub project: Arc<ProjectContext>,
    /// Its own on-disk bytes, from the lstat that found it.
    own_bytes: u64,
}

impl Unit {
    /// A root to walk from, owned by [`Owner::Unclaimed`]. Its `lstat`
    /// device becomes the [`Unit::scan_dev`] of everything below it.
    ///
    /// # Errors
    ///
    /// The root cannot be `lstat`ed.
    pub fn root(
        path: PathBuf,
        parent: Option<Arc<DirEvidence>>,
        project: Arc<ProjectContext>,
    ) -> io::Result<Self> {
        let meta = fs::symlink_metadata(&path)?;
        Ok(Self {
            path,
            scan_dev: meta.dev(),
            owner: Owner::Unclaimed,
            parent,
            project,
            own_bytes: disk_bytes(meta.blocks()),
        })
    }
}

/// One child entry as an `lstat` reported it: everything [`list`] needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    /// The file name, as the filesystem has it.
    pub name: OsString,
    /// What it is, without following a symlink.
    pub kind: EntryKind,
    /// The device it lives on.
    pub dev: u64,
    /// Its inode number.
    pub ino: u64,
    /// How many hard links it has.
    pub nlink: u64,
    /// Its `st_blocks`, in 512-byte units.
    pub blocks: u64,
}

impl RawEntry {
    fn from_meta(name: OsString, meta: &Metadata) -> Self {
        Self {
            name,
            kind: entry_kind(meta),
            dev: meta.dev(),
            ino: meta.ino(),
            nlink: meta.nlink(),
            blocks: meta.blocks(),
        }
    }
}

/// A hard-linked non-directory: its `(dev, ino)` and on-disk bytes, counted
/// once per walk by the coordinator.
type Linked = ((u64, u64), u64);

/// A child directory to queue, with its own on-disk bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subdir {
    /// Its path.
    pub path: PathBuf,
    /// Its own on-disk bytes, counted when it is listed.
    pub bytes: u64,
}

/// What [`list`] made of one directory's raw entries.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// Non-directory entries counted here, hard-linked ones excepted.
    pub files: u64,
    /// Their on-disk bytes, hard-linked ones excepted.
    pub bytes: u64,
    /// The hard-linked ones, for the coordinator to count once.
    pub linked: Vec<Linked>,
    /// The child directories to queue.
    pub subdirs: Vec<Subdir>,
    /// The children for [`DirEvidence::entries`].
    pub entries: Vec<Entry>,
}

/// Sorts the raw entries of the directory `dir`, on `scan_dev`, into what to
/// count, what to queue and what to list. Pure: no I/O.
///
/// An entry whose `dev` is not `scan_dev` is dropped first: it is not
/// counted, not queued and not listed. One whose path is in `exclude` is
/// listed, so the directory's evidence and classification do not change, but
/// neither counted nor queued. A child [`may_enter`] allows is queued,
/// unless its path is in `skip`; either way its bytes are not counted here,
/// since a queued directory counts its own and a skipped one is another
/// mount's to count. Every other entry is counted, by
/// `blocks * 512`; one with more than one link goes to
/// [`Listing::linked`].
pub fn list<'e>(
    dir: &Path,
    raw: impl IntoIterator<Item = &'e RawEntry>,
    scan_dev: u64,
    skip: &BTreeSet<PathBuf>,
    exclude: &BTreeSet<PathBuf>,
) -> Listing {
    let mut listing = Listing::default();
    for entry in raw {
        if entry.dev != scan_dev {
            continue;
        }
        listing.entries.push(Entry {
            name: entry.name.to_string_lossy().into_owned(),
            kind: entry.kind,
        });
        if !exclude.is_empty() && exclude.contains(&dir.join(&entry.name)) {
            continue;
        }
        let bytes = disk_bytes(entry.blocks);
        if may_enter(entry.kind, entry.dev, scan_dev) {
            let path = dir.join(&entry.name);
            if !skip.contains(&path) {
                listing.subdirs.push(Subdir { path, bytes });
            }
        } else if entry.nlink > 1 {
            listing.linked.push(((entry.dev, entry.ino), bytes));
        } else {
            listing.files += 1;
            listing.bytes += bytes;
        }
    }
    listing
}

fn disk_bytes(blocks: u64) -> u64 {
    blocks.saturating_mul(512)
}

/// One directory as the visitor sees it, on a worker thread.
#[derive(Debug)]
pub struct Dir<'a> {
    /// The queued directory: its path, owner, parent and context.
    pub unit: &'a Unit,
    /// What it holds. Its entries are empty when it could not be listed.
    pub evidence: &'a DirEvidence,
    /// Why it could not be listed, if it could not.
    pub error: Option<&'a io::Error>,
}

/// What the walk does with a directory the visitor saw.
#[derive(Debug)]
pub enum Decision {
    /// Count the directory under `owner` and offer each child it may enter
    /// to the visitor, with `project` as the context they are reached in.
    Descend {
        /// Who the directory's bytes count towards. Its children start with
        /// the same owner.
        owner: Owner,
        /// The context its children are reached in.
        project: Arc<ProjectContext>,
    },
    /// Size the directory and its whole subtree as Item `n`, offering
    /// nothing inside it to the visitor.
    Size(usize),
}

/// The visitor's answer for one directory.
#[derive(Debug)]
pub struct Visit<R> {
    /// What the walk does next.
    pub decision: Decision,
    /// Anything the engine wants the coordinator to receive with this
    /// directory, such as a new Item or a denied path.
    pub report: Option<R>,
}

/// Running totals for the whole walk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    /// Entries counted so far: files, directories, symlinks and others.
    pub files: u64,
    /// On-disk bytes counted so far.
    pub bytes: u64,
}

/// What the coordinator hands the caller after each directory.
#[derive(Debug)]
pub struct Listed<'a, R> {
    /// The directory just listed.
    pub path: &'a Path,
    /// The walk's totals so far, this directory included.
    pub totals: &'a Totals,
    /// The visitor's report for it, if any.
    pub report: Option<R>,
}

/// What a finished walk measured.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Walked {
    /// Everything counted.
    pub totals: Totals,
    /// On-disk bytes per owner.
    pub sizes: BTreeMap<Owner, u64>,
    /// Owners with a directory or entry that could not be read, so their
    /// size is a lower bound. A path that vanished mid-walk does not count.
    pub incomplete: BTreeSet<Owner>,
}

/// How a walk runs.
#[derive(Debug, Clone, Copy)]
pub struct WalkOptions<'a> {
    /// Worker threads. The walk is bound by kernel time and all 16 workers
    /// used about 1.6× du's total CPU, so the app caps this.
    pub threads: NonZeroUsize,
    /// Checked before each directory is taken. Once it is set, the walk
    /// stops and returns [`io::ErrorKind::Interrupted`].
    pub cancel: Option<&'a AtomicBool>,
    /// Paths never entered: the other mount targets of the machine.
    pub skip: &'a BTreeSet<PathBuf>,
    /// Paths never counted or entered wherever they appear, files or
    /// directories: the user's excluded paths. Still listed in their parent's
    /// evidence. Kept apart from `skip`, which holds only mounts.
    pub exclude: &'a BTreeSet<PathBuf>,
    /// The file names whose mtime or contents a directory's evidence holds.
    pub wanted: &'a Wanted,
}

/// What a worker sends the coordinator for one directory it listed.
struct DirReport<R> {
    path: PathBuf,
    owner: Owner,
    files: u64,
    bytes: u64,
    linked: Vec<Linked>,
    incomplete: bool,
    report: Option<R>,
}

/// One directory's children as `lstat` reported them, with the metadata
/// the evidence needs, or why the directory could not be listed.
struct Read {
    entries: Vec<(RawEntry, Metadata)>,
    error: Option<io::Error>,
    /// Some entry could not be `lstat`ed.
    incomplete: bool,
}

/// Lists `dir`, one `DirEntry::metadata` (an lstat, no follow) per child.
/// `None` when the directory vanished, which is not an error.
fn read(dir: &Path) -> Option<Read> {
    let mut read = Read {
        entries: Vec::new(),
        error: None,
        incomplete: false,
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            read.error = Some(e);
            return Some(read);
        }
    };
    for entry in entries {
        match entry.and_then(|e| e.metadata().map(|m| (e.file_name(), m))) {
            Ok((name, meta)) => read.entries.push((RawEntry::from_meta(name, &meta), meta)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => read.incomplete = true,
        }
    }
    Some(read)
}

/// Lists one queued directory, asks the visitor about it unless it is inside
/// a claimed Item, and returns its report and the children to queue.
fn process<R>(
    unit: &Unit,
    options: &WalkOptions<'_>,
    visit: &(impl Fn(&Dir<'_>) -> Visit<R> + Sync),
) -> Option<(DirReport<R>, Vec<Unit>)> {
    let read = read(&unit.path)?;
    let listing = list(
        &unit.path,
        read.entries.iter().map(|(raw, _)| raw),
        unit.scan_dev,
        options.skip,
        options.exclude,
    );
    let (owner, project, parent, report) = if let Owner::Item(_) = unit.owner {
        (unit.owner, Arc::clone(&unit.project), None, None)
    } else {
        let evidence = dir_evidence(
            &unit.path,
            unit.scan_dev,
            listing.entries,
            &read.entries,
            options.wanted,
        );
        let answer = visit(&Dir {
            unit,
            evidence: &evidence,
            error: read.error.as_ref(),
        });
        match answer.decision {
            Decision::Descend { owner, project } => {
                (owner, project, Some(Arc::new(evidence)), answer.report)
            }
            Decision::Size(n) => (
                Owner::Item(n),
                Arc::clone(&unit.project),
                None,
                answer.report,
            ),
        }
    };
    let children = listing
        .subdirs
        .into_iter()
        .map(|sub| Unit {
            path: sub.path,
            scan_dev: unit.scan_dev,
            owner,
            parent: parent.clone(),
            project: Arc::clone(&project),
            own_bytes: sub.bytes,
        })
        .collect();
    let dir_report = DirReport {
        path: unit.path.clone(),
        owner,
        files: listing.files + 1,
        bytes: listing.bytes + unit.own_bytes,
        linked: listing.linked,
        incomplete: read.incomplete || read.error.is_some(),
        report,
    };
    Some((dir_report, children))
}

/// What `dir`, on `scan_dev`, holds, as the walk hands it to the visitor:
/// its children on `scan_dev`, with the files `wanted` names noted. Its
/// entries are empty when it cannot be listed, and the error says why;
/// `None` when it does not exist.
pub fn evidence(
    dir: &Path,
    scan_dev: u64,
    wanted: &Wanted,
) -> Option<(DirEvidence, Option<io::Error>)> {
    let read = read(dir)?;
    let listing = list(
        dir,
        read.entries.iter().map(|(raw, _)| raw),
        scan_dev,
        &BTreeSet::new(),
        &BTreeSet::new(),
    );
    let evidence = dir_evidence(dir, scan_dev, listing.entries, &read.entries, wanted);
    Some((evidence, read.error))
}

/// The evidence of `dir` from the `entries` [`list`] kept and the metadata
/// [`read`] gave every child.
fn dir_evidence(
    dir: &Path,
    scan_dev: u64,
    entries: Vec<Entry>,
    read: &[(RawEntry, Metadata)],
    wanted: &Wanted,
) -> DirEvidence {
    let mut evidence = DirEvidence {
        path: dir.to_path_buf(),
        dev: scan_dev,
        entries,
        ..DirEvidence::default()
    };
    for (raw, meta) in read {
        if let Some(name) = raw.name.to_str() {
            // `has_file` keeps out a file on another device; asked only
            // for the few wanted names.
            if wanted.wants(name) && evidence.has_file(name) {
                note_file(&mut evidence, name, meta, wanted);
            }
        }
    }
    evidence
}

/// What the workers share: directories waiting, how many are queued or in
/// progress, and whether the walk was told to stop early.
struct QueueState {
    dirs: Vec<Unit>,
    pending: usize,
    stop: bool,
}

/// The shared work queue: one mutex-guarded LIFO for every worker.
///
/// A single lock is enough here. On btrfs with 16 workers the walk spends its
/// time in the kernel's `getdents64` and `statx`, so per-worker deques with
/// stealing would buy nothing measurable (D26). LIFO keeps the queue depth
/// near the tree's depth times its fan-out instead of its widest level.
struct Queue<'a> {
    state: Mutex<QueueState>,
    ready: Condvar,
    cancel: Option<&'a AtomicBool>,
}

impl<'a> Queue<'a> {
    fn new(roots: Vec<Unit>, cancel: Option<&'a AtomicBool>) -> Self {
        Queue {
            state: Mutex::new(QueueState {
                pending: roots.len(),
                dirs: roots,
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
    fn next(&self) -> Option<Unit> {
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
    fn finish(&self, subdirs: Vec<Unit>) {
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
/// forever. The guard turns that hang into a stopped walk, which [`walk`]
/// then reports as an error.
struct StopOnPanic<'q, 'a>(&'q Queue<'a>);

impl Drop for StopOnPanic<'_, '_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.stop();
        }
    }
}

/// Walks every root and returns what it counted, per owner.
///
/// Workers pull directories from a shared queue, list them, ask `visit`
/// about each one not inside a claimed Item, and send one report per
/// directory over `mpsc`. The calling thread is the coordinator: it sums the
/// reports, owns the `(dev, ino)` set that counts a hard link once across
/// every root, and calls `on_dir` after each directory, which is where the
/// engine reports progress. Only the coordinator touches the totals, so they
/// need no lock.
///
/// A directory that vanished mid-walk is skipped. One that cannot be listed
/// is still offered to `visit`, with empty entries and its error, and marks
/// its owner [incomplete](Walked::incomplete).
///
/// # Errors
///
/// - no worker thread could be spawned;
/// - `options.cancel` was set ([`io::ErrorKind::Interrupted`]);
/// - a worker panicked, `visit` included.
///
/// Partial totals are never returned as if the walk had finished.
pub fn walk<R, V>(
    roots: Vec<Unit>,
    options: &WalkOptions<'_>,
    visit: V,
    mut on_dir: impl FnMut(Listed<'_, R>),
) -> io::Result<Walked>
where
    R: Send,
    V: Fn(&Dir<'_>) -> Visit<R> + Sync,
{
    let mut walked = Walked::default();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let queue = Queue::new(roots, options.cancel);
    let (tx, rx) = mpsc::channel::<DirReport<R>>();
    let (spawn_error, panicked) = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(options.threads.get());
        let mut spawn_error = None;
        for i in 0..options.threads.get() {
            let tx = tx.clone();
            let queue = &queue;
            let visit = &visit;
            let spawned = thread::Builder::new()
                .name(format!("leteo-scan-{i}"))
                .spawn_scoped(scope, move || {
                    let _guard = StopOnPanic(queue);
                    while let Some(unit) = queue.next() {
                        match process(&unit, options, visit) {
                            Some((report, children)) => {
                                // A send fails only if the coordinator is
                                // gone, and it outlives every worker. The
                                // walk still ends.
                                let _ = tx.send(report);
                                queue.finish(children);
                            }
                            None => queue.finish(Vec::new()),
                        }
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
            absorb(&mut walked, &mut seen, &report);
            on_dir(Listed {
                path: &report.path,
                totals: &walked.totals,
                report: report.report,
            });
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
        return Err(io::Error::other("a Scan walker thread panicked"));
    }
    if options.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Scan cancelled"));
    }
    Ok(walked)
}

/// Adds one directory's report to the walk, counting each hard link the
/// first time its `(dev, ino)` is seen.
fn absorb<R>(walked: &mut Walked, seen: &mut HashSet<(u64, u64)>, report: &DirReport<R>) {
    let linked: u64 = report
        .linked
        .iter()
        .filter(|(key, _)| seen.insert(*key))
        .map(|(_, bytes)| bytes)
        .sum();
    let bytes = report.bytes + linked;
    walked.totals.files += report.files + report.linked.len() as u64;
    walked.totals.bytes += bytes;
    *walked.sizes.entry(report.owner).or_default() += bytes;
    if report.incomplete {
        walked.incomplete.insert(report.owner);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicU32;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::*;

    const SCAN_DEV: u64 = 7;
    const OTHER_DEV: u64 = 9;

    fn unit(path: &str) -> Unit {
        Unit {
            path: PathBuf::from(path),
            scan_dev: SCAN_DEV,
            owner: Owner::Unclaimed,
            parent: None,
            project: Arc::default(),
            own_bytes: 0,
        }
    }

    fn raw(name: &str, kind: EntryKind, dev: u64, ino: u64, nlink: u64, blocks: u64) -> RawEntry {
        RawEntry {
            name: name.into(),
            kind,
            dev,
            ino,
            nlink,
            blocks,
        }
    }

    fn names(listing: &Listing) -> Vec<&str> {
        listing.entries.iter().map(|e| e.name.as_str()).collect()
    }

    /// A new, empty directory under the temp dir. Fixtures are never deleted.
    fn fixture() -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("leteo-walk-{}-{nanos}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn disk(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().blocks() * 512
    }

    static EMPTY: BTreeSet<PathBuf> = BTreeSet::new();

    fn options<'a>(skip: &'a BTreeSet<PathBuf>, wanted: &'a Wanted) -> WalkOptions<'a> {
        WalkOptions {
            threads: NonZeroUsize::new(4).unwrap(),
            cancel: None,
            skip,
            exclude: &EMPTY,
            wanted,
        }
    }

    fn descend<R>(dir: &Dir<'_>) -> Visit<R> {
        Visit {
            decision: Decision::Descend {
                owner: dir.unit.owner,
                project: Arc::clone(&dir.unit.project),
            },
            report: None,
        }
    }

    fn root(path: &Path) -> Unit {
        Unit::root(path.to_path_buf(), None, Arc::default()).unwrap()
    }

    #[test]
    fn entries_on_another_device_are_skipped() {
        let dir = Path::new("/scan/dir");
        let raws = [
            raw("here-dir", EntryKind::Dir, SCAN_DEV, 1, 2, 8),
            raw("here.txt", EntryKind::File, SCAN_DEV, 2, 1, 16),
            raw("mnt", EntryKind::Dir, OTHER_DEV, 3, 2, 32),
            raw("bound.txt", EntryKind::File, OTHER_DEV, 4, 1, 64),
        ];

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &EMPTY);

        assert_eq!(names(&listing), ["here-dir", "here.txt"]);
        assert_eq!(listing.files, 1);
        assert_eq!(listing.bytes, 16 * 512);
        assert!(listing.linked.is_empty());
        assert_eq!(
            listing.subdirs,
            [Subdir {
                path: dir.join("here-dir"),
                bytes: 8 * 512,
            }]
        );
    }

    #[test]
    fn a_child_in_the_skip_set_is_not_queued() {
        let dir = Path::new("/scan");
        let raws = [
            raw("boot", EntryKind::Dir, SCAN_DEV, 1, 2, 8),
            raw("etc", EntryKind::Dir, SCAN_DEV, 2, 2, 8),
        ];
        let skip = BTreeSet::from([dir.join("boot")]);

        let listing = list(dir, &raws, SCAN_DEV, &skip, &EMPTY);

        let queued: Vec<&Path> = listing.subdirs.iter().map(|s| s.path.as_path()).collect();
        assert_eq!(queued, [dir.join("etc")]);
        assert_eq!(listing.bytes, 0);
        assert_eq!(listing.files, 0);
    }

    #[test]
    fn an_excluded_child_is_not_queued_nor_counted() {
        let dir = Path::new("/scan");
        let raws = [
            raw("work", EntryKind::Dir, SCAN_DEV, 1, 2, 8),
            raw("etc", EntryKind::Dir, SCAN_DEV, 2, 2, 8),
            raw("big.iso", EntryKind::File, SCAN_DEV, 3, 1, 64),
            raw("note.txt", EntryKind::File, SCAN_DEV, 4, 1, 16),
            raw("shared.bin", EntryKind::File, SCAN_DEV, 5, 2, 32),
        ];
        let exclude = BTreeSet::from([
            dir.join("work"),
            dir.join("big.iso"),
            dir.join("shared.bin"),
        ]);

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &exclude);

        let queued: Vec<&Path> = listing.subdirs.iter().map(|s| s.path.as_path()).collect();
        assert_eq!(queued, [dir.join("etc")]);
        // Still listed, so the directory's evidence is the same as without
        // the exclusion.
        assert_eq!(
            names(&listing),
            ["work", "etc", "big.iso", "note.txt", "shared.bin"]
        );
        assert_eq!(listing.files, 1);
        assert_eq!(listing.bytes, 16 * 512);
        assert!(listing.linked.is_empty());

        // On a real tree: nothing under the excluded directory is counted.
        let root_dir = fixture();
        let excluded = root_dir.join("excluded");
        fs::create_dir_all(excluded.join("inner")).unwrap();
        fs::write(excluded.join("inner/x"), vec![b'x'; 64 * 1024]).unwrap();
        fs::write(root_dir.join("kept"), vec![b'k'; 8192]).unwrap();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let exclude = BTreeSet::from([excluded]);

        let walked = walk(
            vec![root(&root_dir)],
            &WalkOptions {
                exclude: &exclude,
                ..options(&skip, &wanted)
            },
            descend::<()>,
            |_| {},
        )
        .unwrap();

        let expected = disk(&root_dir) + disk(&root_dir.join("kept"));
        assert_eq!(walked.totals.bytes, expected);
        assert_eq!(walked.totals.files, 2);
        assert_eq!(walked.sizes.get(&Owner::Unclaimed), Some(&expected));
    }

    #[test]
    fn symlinks_are_counted_but_never_queued() {
        let raws = [raw("link", EntryKind::Symlink, SCAN_DEV, 1, 1, 0)];
        let listing = list(Path::new("/scan"), &raws, SCAN_DEV, &EMPTY, &EMPTY);
        assert!(listing.subdirs.is_empty());
        assert_eq!(listing.files, 1);
        assert_eq!(names(&listing), ["link"]);
    }

    #[test]
    fn a_hard_linked_pair_is_counted_once() {
        let raws = [
            raw("a", EntryKind::File, SCAN_DEV, 42, 2, 8),
            raw("b", EntryKind::File, SCAN_DEV, 42, 2, 8),
        ];
        let listing = list(Path::new("/scan"), &raws, SCAN_DEV, &EMPTY, &EMPTY);
        assert_eq!(listing.bytes, 0);
        assert_eq!(listing.linked.len(), 2);

        // On a real tree, across two directories: the walk counts it once.
        let root_dir = fixture();
        let sub = root_dir.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(root_dir.join("a"), vec![b'x'; 64 * 1024]).unwrap();
        fs::hard_link(root_dir.join("a"), sub.join("b")).unwrap();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());

        let walked = walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            descend::<()>,
            |_| {},
        )
        .unwrap();

        let expected = disk(&root_dir) + disk(&sub) + disk(&root_dir.join("a"));
        assert!(disk(&root_dir.join("a")) > 0);
        assert_eq!(walked.totals.bytes, expected);
        assert_eq!(walked.totals.files, 4);
        assert_eq!(walked.sizes.get(&Owner::Unclaimed), Some(&expected));
    }

    #[test]
    fn a_sized_directory_owns_its_own_bytes_and_is_not_visited_inside() {
        let root_dir = fixture();
        let claimed = root_dir.join("claimed");
        fs::create_dir_all(claimed.join("inner")).unwrap();
        fs::write(claimed.join("x"), vec![b'x'; 8192]).unwrap();
        fs::write(claimed.join("inner/y"), vec![b'y'; 8192]).unwrap();
        fs::write(root_dir.join("loose"), vec![b'z'; 8192]).unwrap();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let visited = Mutex::new(Vec::new());

        let walked = walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            |dir: &Dir<'_>| {
                visited.lock().unwrap().push(dir.unit.path.clone());
                if dir.unit.path == claimed {
                    Visit {
                        decision: Decision::Size(0),
                        report: Some(dir.unit.path.clone()),
                    }
                } else {
                    descend(dir)
                }
            },
            |_| {},
        )
        .unwrap();

        let item = disk(&claimed)
            + disk(&claimed.join("x"))
            + disk(&claimed.join("inner"))
            + disk(&claimed.join("inner/y"));
        assert_eq!(walked.sizes.get(&Owner::Item(0)), Some(&item));
        assert_eq!(
            walked.sizes.get(&Owner::Unclaimed),
            Some(&(disk(&root_dir) + disk(&root_dir.join("loose"))))
        );
        let mut visited = visited.into_inner().unwrap();
        visited.sort();
        assert_eq!(visited, [root_dir, claimed]);
    }

    #[test]
    fn the_coordinator_receives_each_report_with_running_totals() {
        let root_dir = fixture();
        fs::create_dir(root_dir.join("sub")).unwrap();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let mut seen = Vec::new();

        let walked = walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            |dir: &Dir<'_>| Visit {
                report: Some(dir.unit.path.clone()),
                ..descend(dir)
            },
            |listed| seen.push((listed.report, listed.totals.files)),
        )
        .unwrap();

        let files: Vec<u64> = seen.iter().map(|(_, files)| *files).collect();
        assert_eq!(files, [1, 2]);
        assert_eq!(walked.totals.files, 2);
        let mut reports: Vec<_> = seen.into_iter().filter_map(|(r, _)| r).collect();
        reports.sort();
        assert_eq!(reports, [root_dir.clone(), root_dir.join("sub")]);
    }

    #[test]
    fn wanted_files_land_in_the_evidence() {
        let root_dir = fixture();
        fs::write(root_dir.join("CACHEDIR.TAG"), b"Signature: x\n").unwrap();
        let skip = BTreeSet::new();
        let wanted = Wanted {
            files_to_read: BTreeSet::from(["CACHEDIR.TAG"]),
            ..Wanted::default()
        };
        let contents = Mutex::new(None);

        walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            |dir: &Dir<'_>| {
                *contents.lock().unwrap() = dir.evidence.content("CACHEDIR.TAG").map(String::from);
                descend::<()>(dir)
            },
            |_| {},
        )
        .unwrap();

        assert_eq!(
            contents.into_inner().unwrap().as_deref(),
            Some("Signature: x\n")
        );
    }

    #[test]
    fn an_unreadable_directory_is_offered_with_its_error() {
        let root_dir = fixture();
        let locked = root_dir.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Root bypasses mode bits; then there is nothing to assert.
        if fs::read_dir(&locked).is_ok() {
            return;
        }
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let errored = Mutex::new(Vec::new());

        let walked = walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            |dir: &Dir<'_>| {
                if dir.error.is_some() {
                    errored.lock().unwrap().push(dir.unit.path.clone());
                    assert!(dir.evidence.entries.is_empty());
                    return Visit {
                        decision: Decision::Size(3),
                        report: None,
                    };
                }
                descend::<()>(dir)
            },
            |_| {},
        )
        .unwrap();

        assert_eq!(errored.into_inner().unwrap(), std::slice::from_ref(&locked));
        assert_eq!(walked.sizes.get(&Owner::Item(3)), Some(&disk(&locked)));
        assert_eq!(walked.incomplete, BTreeSet::from([Owner::Item(3)]));
    }

    #[test]
    fn a_panicking_visitor_is_an_error_not_a_panic() {
        let root_dir = fixture();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let result = walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            |_: &Dir<'_>| -> Visit<()> { panic!("the visitor panics") },
            |_| {},
        );
        assert!(result.is_err());
    }

    #[test]
    fn a_cancelled_walk_is_interrupted() {
        let root_dir = fixture();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let cancel = AtomicBool::new(true);
        let result = walk(
            vec![root(&root_dir)],
            &WalkOptions {
                cancel: Some(&cancel),
                ..options(&skip, &wanted)
            },
            descend::<()>,
            |_| {},
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    /// A worker that panics holding a directory must not leave the others
    /// waiting forever.
    #[test]
    fn a_panicking_worker_releases_the_waiting_ones() {
        // Unscoped threads, so a regression fails on the timeout below instead
        // of hanging the test binary on a scope join.
        let queue = Arc::new(Queue::new(vec![unit("/root-dir")], None));
        let (taken_tx, taken_rx) = mpsc::channel();
        let crashing = thread::spawn({
            let queue = Arc::clone(&queue);
            move || {
                let _guard = StopOnPanic(&queue);
                taken_tx.send(queue.next().is_some()).unwrap();
                // Give the other worker time to start waiting.
                thread::sleep(Duration::from_millis(50));
                panic!("worker panics holding the only directory");
            }
        });
        // The crashing worker holds the root: the queue is empty, one directory pending.
        assert!(taken_rx.recv().unwrap());
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn({
            let queue = Arc::clone(&queue);
            move || done_tx.send(queue.next().is_none()).unwrap()
        });
        let ended = done_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the waiting worker hung after the other one panicked");
        assert!(ended);
        assert!(crashing.join().is_err());
    }

    #[test]
    fn a_stopped_queue_hands_out_nothing() {
        let queue = Queue::new(vec![unit("/root-dir")], None);
        queue.stop();
        assert!(queue.next().is_none());
    }

    #[test]
    fn a_cancelled_queue_hands_out_nothing() {
        let cancel = AtomicBool::new(true);
        let queue = Queue::new(vec![unit("/root-dir")], Some(&cancel));
        assert!(queue.next().is_none());
    }
}
