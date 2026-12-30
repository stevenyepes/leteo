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
//! A single-link regular file above a [`FileFloors`] floor, in a directory
//! no detector claimed and that still [offers files](Unit::offers_files), is
//! also kept as a candidate for the file passes after the walk, [`vm_image`]
//! and [`large_file`]. Once the visitor turns a directory's offer off, as
//! the engine does for a directory a disabled detector would claim, nothing
//! in its subtree is offered, though its bytes still count. The large-file
//! candidates are a top-N capped per directory and on the coordinator, so
//! their number never grows with the Volume.
//!
//! A directory in [`WalkOptions::file_dirs`] keeps every file directly inside
//! it instead, whatever its size or owner, in [`Walked::dir_files`], and gives
//! neither of those passes any: its files belong to the pass that named it.
//!
//! Descent goes only through [`may_enter`]; a directory whose path is in
//! [`WalkOptions::skip`] (another mount's target, S7) is not entered. An
//! entry whose path is in [`WalkOptions::exclude`] (the user's excluded
//! paths) is listed in its parent's evidence, so excluding it never changes
//! how the parent is classified, but it is neither counted nor queued.

use std::cmp;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashSet};
use std::ffi::{OsStr, OsString};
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
use leteo_core::detectors::{large_file, vm_image, FileEntry};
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
    /// Its parent's parent's evidence, unless its parent is a root or it is
    /// inside a claimed Item.
    pub grandparent: Option<Arc<DirEvidence>>,
    /// The project context it was reached in: its parent's.
    pub project: Arc<ProjectContext>,
    /// Whether its files may be candidates for the file passes: true for a
    /// root, its parent's for a child, and off below any directory the
    /// visitor turned it off for.
    pub offers_files: bool,
    /// Its own on-disk bytes, from the lstat that found it.
    own_bytes: u64,
    /// Whether its owner-write bit was off when that lstat found it.
    write_locked: bool,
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
            grandparent: None,
            project,
            offers_files: true,
            own_bytes: disk_bytes(meta.blocks()),
            write_locked: write_locked(meta.mode()),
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
    /// Its `st_mtime`, in Unix seconds.
    pub mtime: i64,
    /// Its owner's `st_uid`.
    pub uid: u32,
    /// Whether its owner-write bit (`st_mode & 0o200`) is off. For a
    /// directory, its owner cannot remove what it holds without a `chmod`.
    pub write_locked: bool,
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
            mtime: meta.mtime(),
            uid: meta.uid(),
            write_locked: write_locked(meta.mode()),
        }
    }
}

/// Whether `mode` has its owner-write bit off.
fn write_locked(mode: u32) -> bool {
    mode & 0o200 == 0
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
    /// Whether its owner-write bit is off.
    pub write_locked: bool,
}

/// Which files the walk keeps for the file passes after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFloors {
    /// A file larger than this on disk is a large-file candidate.
    pub large: u64,
    /// A file with a [`vm_image::EXTENSIONS`] extension larger than this on
    /// disk is an image candidate instead.
    pub image: u64,
    /// The most large-file candidates kept, per directory and per walk.
    pub cap: usize,
    /// When set, only a file this uid owns is a large-file candidate, so a
    /// whole root Volume does not offer system and package files the user
    /// cannot remove. The engine sets the owner of home: `std` has no
    /// `getuid`, and home's owner stands in for the user. Image candidates
    /// and every byte count ignore it.
    pub uid: Option<u32>,
}

impl FileFloors {
    /// What a Scan keeps: the passes' own thresholds and
    /// [`large_file::LIMIT`].
    pub const SCAN: Self = Self {
        large: large_file::THRESHOLD_BYTES,
        image: vm_image::THRESHOLD_BYTES,
        cap: large_file::LIMIT,
        uid: None,
    };

    /// Keeps nothing: a rescan, and any directory a detector claimed.
    pub const NONE: Self = Self {
        large: u64::MAX,
        image: u64::MAX,
        cap: 0,
        uid: None,
    };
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
    /// The largest large-file candidates, at most [`FileFloors::cap`],
    /// largest first.
    pub large: Vec<FileEntry>,
    /// The image candidates.
    pub images: Vec<FileEntry>,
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
///
/// A counted regular file, so one on `scan_dev`, not excluded and with a
/// single link, is a candidate when its bytes are above a floor of `floors`:
/// an image candidate when its extension is an image's and it is above
/// [`FileFloors::image`], a large-file one otherwise when it is above
/// [`FileFloors::large`] and, if [`FileFloors::uid`] is set, owned by that
/// uid. Only a candidate's path is allocated.
pub fn list<'e>(
    dir: &Path,
    raw: impl IntoIterator<Item = &'e RawEntry>,
    scan_dev: u64,
    skip: &BTreeSet<PathBuf>,
    exclude: &BTreeSet<PathBuf>,
    floors: &FileFloors,
) -> Listing {
    let mut listing = Listing::default();
    let mut large = Top::new(floors.cap);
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
                listing.subdirs.push(Subdir {
                    path,
                    bytes,
                    write_locked: entry.write_locked,
                });
            }
        } else if entry.nlink > 1 {
            listing.linked.push(((entry.dev, entry.ino), bytes));
        } else {
            listing.files += 1;
            listing.bytes += bytes;
            if entry.kind != EntryKind::File || (bytes <= floors.large && bytes <= floors.image) {
                continue;
            }
            let file = FileEntry {
                path: dir.join(&entry.name),
                size_bytes: bytes,
                modified: Some(entry.mtime),
            };
            if is_image(&entry.name) && bytes > floors.image {
                listing.images.push(file);
            } else if bytes > floors.large && floors.uid.is_none_or(|uid| uid == entry.uid) {
                large.push(file);
            }
        }
    }
    listing.large = large.into_vec();
    listing
}

/// Whether `name` ends in one of [`vm_image::EXTENSIONS`], ignoring ASCII
/// case.
fn is_image(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| {
            vm_image::EXTENSIONS
                .iter()
                .any(|x| x.eq_ignore_ascii_case(e))
        })
}

/// A large-file candidate ranked best first: larger, then by path.
#[derive(Debug)]
struct Ranked(FileEntry);

impl Ord for Ranked {
    /// The greater is the one dropped first: smaller, or as large with a
    /// later path.
    fn cmp(&self, other: &Self) -> cmp::Ordering {
        other
            .0
            .size_bytes
            .cmp(&self.0.size_bytes)
            .then_with(|| self.0.path.cmp(&other.0.path))
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == cmp::Ordering::Equal
    }
}

impl Eq for Ranked {}

/// The best `cap` candidates offered: a heap whose top is the one to drop.
#[derive(Debug)]
struct Top {
    cap: usize,
    heap: BinaryHeap<Ranked>,
}

impl Top {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            heap: BinaryHeap::new(),
        }
    }

    /// Keeps `file` if it is among the best `cap` offered so far.
    fn push(&mut self, file: FileEntry) {
        if self.cap == 0 {
            return;
        }
        self.heap.push(Ranked(file));
        if self.heap.len() > self.cap {
            self.heap.pop();
        }
    }

    /// The kept candidates, largest first, ties by path.
    fn into_vec(self) -> Vec<FileEntry> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|r| r.0)
            .collect()
    }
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
        /// Whether the directory and its subtree may offer file candidates.
        /// It only turns the offer off: it is ANDed with the directory's
        /// [`Unit::offers_files`].
        offers_files: bool,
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
    /// Owners with a non-empty directory whose owner-write bit is off, so
    /// `rm -rf` cannot unlink what it holds and removing the owner may fail
    /// partway. A directory counts for the owner it was finally given, so a
    /// claimed Item's own root counts towards that Item.
    pub read_only: BTreeSet<Owner>,
    /// The largest large-file candidates in unclaimed directories, at most
    /// [`FileFloors::cap`], largest first, ties by path.
    pub large_files: Vec<FileEntry>,
    /// Every image candidate in unclaimed directories, by path.
    pub images: Vec<FileEntry>,
    /// Every file kept for being directly inside one of the
    /// [`WalkOptions::file_dirs`], by path.
    pub dir_files: Vec<FileEntry>,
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
    /// Which files in unclaimed directories are kept for the file passes.
    pub files: FileFloors,
    /// The directories whose own files are all kept, in
    /// [`Walked::dir_files`], while no detector claims them and they still
    /// offer files. What is deeper is walked as anywhere else.
    pub file_dirs: &'a [PathBuf],
}

/// What a worker sends the coordinator for one directory it listed.
struct DirReport<R> {
    path: PathBuf,
    owner: Owner,
    files: u64,
    bytes: u64,
    linked: Vec<Linked>,
    /// Its large-file candidates, at most [`FileFloors::cap`].
    large: Vec<FileEntry>,
    images: Vec<FileEntry>,
    dir_files: Vec<FileEntry>,
    incomplete: bool,
    /// It is write-locked and lists at least one entry.
    read_only: bool,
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
    // Only a directory the visitor may leave unclaimed offers candidates.
    let floors = if unit.owner == Owner::Unclaimed && unit.offers_files {
        options.files
    } else {
        FileFloors::NONE
    };
    // An entry on another device or excluded is still inside the directory,
    // so any entry at all is something `rm` would have to unlink here.
    let read_only = unit.write_locked && !read.entries.is_empty();
    let mut listing = list(
        &unit.path,
        read.entries.iter().map(|(raw, _)| raw),
        unit.scan_dev,
        options.skip,
        options.exclude,
        &floors,
    );
    let (owner, project, parent, offers_files, report) = if let Owner::Item(_) = unit.owner {
        (
            unit.owner,
            Arc::clone(&unit.project),
            None,
            unit.offers_files,
            None,
        )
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
            Decision::Descend {
                owner,
                project,
                offers_files,
            } => (
                owner,
                project,
                Some(Arc::new(evidence)),
                unit.offers_files && offers_files,
                answer.report,
            ),
            Decision::Size(n) => (
                Owner::Item(n),
                Arc::clone(&unit.project),
                None,
                unit.offers_files,
                answer.report,
            ),
        }
    };
    // A child's grandparent is this unit's parent, while the child has a
    // parent at all: never inside a claimed Item.
    let grandparent = parent.as_ref().and(unit.parent.as_ref()).map(Arc::clone);
    if owner != Owner::Unclaimed || !offers_files {
        listing.large.clear();
        listing.images.clear();
    }
    let mut dir_files = Vec::new();
    if owner == Owner::Unclaimed && offers_files && options.file_dirs.contains(&unit.path) {
        listing.large.clear();
        listing.images.clear();
        dir_files = files_in(&unit.path, &read.entries, unit.scan_dev, options.exclude);
    }
    let children = listing
        .subdirs
        .into_iter()
        .map(|sub| Unit {
            path: sub.path,
            scan_dev: unit.scan_dev,
            owner,
            parent: parent.clone(),
            grandparent: grandparent.clone(),
            project: Arc::clone(&project),
            offers_files,
            own_bytes: sub.bytes,
            write_locked: sub.write_locked,
        })
        .collect();
    let dir_report = DirReport {
        path: unit.path.clone(),
        owner,
        files: listing.files + 1,
        bytes: listing.bytes + unit.own_bytes,
        linked: listing.linked,
        large: listing.large,
        images: listing.images,
        dir_files,
        incomplete: read.incomplete || read.error.is_some(),
        read_only,
        report,
    };
    Some((dir_report, children))
}

/// Every regular file of the directory `dir`, on `scan_dev`, that a file pass
/// may list whatever its size or owner: a single-link one outside `exclude`,
/// as [`list`] asks of a candidate, since removing one name of a hard-linked
/// file frees nothing.
fn files_in(
    dir: &Path,
    read: &[(RawEntry, Metadata)],
    scan_dev: u64,
    exclude: &BTreeSet<PathBuf>,
) -> Vec<FileEntry> {
    read.iter()
        .map(|(raw, _)| raw)
        .filter(|raw| raw.kind == EntryKind::File && raw.dev == scan_dev && raw.nlink == 1)
        .map(|raw| FileEntry {
            path: dir.join(&raw.name),
            size_bytes: disk_bytes(raw.blocks),
            modified: Some(raw.mtime),
        })
        .filter(|file| !exclude.contains(&file.path))
        .collect()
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
        &FileFloors::NONE,
    );
    let evidence = dir_evidence(dir, scan_dev, listing.entries, &read.entries, wanted);
    Some((evidence, read.error))
}

/// The evidence of `dir` from the `entries` [`list`] kept and the metadata
/// [`read`] gave every child: the files `wanted` names, and each child
/// directory's mtime where [`Wanted::wants_dirs_of`] asks for it.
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
    let wants_dirs = wanted.wants_dirs_of(dir);
    for (raw, meta) in read {
        if let Some(name) = raw.name.to_str() {
            if wants_dirs && raw.kind == EntryKind::Dir && raw.dev == scan_dev {
                evidence.dir_mtimes.insert(name.to_owned(), raw.mtime);
            }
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
    let mut large = Top::new(options.files.cap);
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
        for mut report in rx {
            absorb(&mut walked, &mut seen, &mut large, &mut report);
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
    walked.large_files = large.into_vec();
    walked.images.sort_by(|a, b| a.path.cmp(&b.path));
    walked.dir_files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(walked)
}

/// Adds one directory's report to the walk, counting each hard link the
/// first time its `(dev, ino)` is seen, and takes its candidates: the
/// large-file ones into the walk's `large`, the images into `walked`.
fn absorb<R>(
    walked: &mut Walked,
    seen: &mut HashSet<(u64, u64)>,
    large: &mut Top,
    report: &mut DirReport<R>,
) {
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
    if report.read_only {
        walked.read_only.insert(report.owner);
    }
    for file in report.large.drain(..) {
        large.push(file);
    }
    walked.images.append(&mut report.images);
    walked.dir_files.append(&mut report.dir_files);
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
            grandparent: None,
            project: Arc::default(),
            offers_files: true,
            own_bytes: 0,
            write_locked: false,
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
            mtime: 0,
            uid: 1000,
            write_locked: false,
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
            files: FileFloors::NONE,
            file_dirs: &[],
        }
    }

    fn descend<R>(dir: &Dir<'_>) -> Visit<R> {
        Visit {
            decision: Decision::Descend {
                owner: dir.unit.owner,
                project: Arc::clone(&dir.unit.project),
                offers_files: true,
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

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &EMPTY, &FileFloors::NONE);

        assert_eq!(names(&listing), ["here-dir", "here.txt"]);
        assert_eq!(listing.files, 1);
        assert_eq!(listing.bytes, 16 * 512);
        assert!(listing.linked.is_empty());
        assert_eq!(
            listing.subdirs,
            [Subdir {
                path: dir.join("here-dir"),
                bytes: 8 * 512,
                write_locked: false,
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

        let listing = list(dir, &raws, SCAN_DEV, &skip, &EMPTY, &FileFloors::NONE);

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

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &exclude, &FileFloors::NONE);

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
        let listing = list(
            Path::new("/scan"),
            &raws,
            SCAN_DEV,
            &EMPTY,
            &EMPTY,
            &FileFloors::NONE,
        );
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
        let listing = list(
            Path::new("/scan"),
            &raws,
            SCAN_DEV,
            &EMPTY,
            &EMPTY,
            &FileFloors::NONE,
        );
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

    const FLOORS: FileFloors = FileFloors {
        large: 100 * 512,
        image: 200 * 512,
        cap: 10,
        uid: None,
    };

    fn candidate(dir: &Path, name: &str, blocks: u64, mtime: i64) -> FileEntry {
        FileEntry {
            path: dir.join(name),
            size_bytes: blocks * 512,
            modified: Some(mtime),
        }
    }

    #[test]
    fn only_a_single_link_regular_file_above_the_floor_is_a_candidate() {
        let dir = Path::new("/scan");
        let at = |entry: RawEntry, mtime: i64| RawEntry { mtime, ..entry };
        let raws = [
            at(
                raw("big.bin", EntryKind::File, SCAN_DEV, 1, 1, 101),
                1_700_000_000,
            ),
            raw("floor.bin", EntryKind::File, SCAN_DEV, 2, 1, 100),
            raw("linked.bin", EntryKind::File, SCAN_DEV, 3, 2, 500),
            raw("link", EntryKind::Symlink, SCAN_DEV, 4, 1, 500),
            raw("dir", EntryKind::Dir, SCAN_DEV, 5, 2, 500),
            raw("fifo", EntryKind::Other, SCAN_DEV, 6, 1, 500),
            raw("excluded.bin", EntryKind::File, SCAN_DEV, 7, 1, 500),
            raw("mounted.bin", EntryKind::File, OTHER_DEV, 8, 1, 500),
            at(raw("disk.QCOW2", EntryKind::File, SCAN_DEV, 9, 1, 300), 5),
            at(raw("small.qcow2", EntryKind::File, SCAN_DEV, 10, 1, 150), 6),
        ];
        let exclude = BTreeSet::from([dir.join("excluded.bin")]);

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &exclude, &FLOORS);

        // An image under the image floor still competes as a large file.
        assert_eq!(
            listing.large,
            [
                candidate(dir, "small.qcow2", 150, 6),
                candidate(dir, "big.bin", 101, 1_700_000_000),
            ]
        );
        assert_eq!(listing.images, [candidate(dir, "disk.QCOW2", 300, 5)]);
    }

    #[test]
    fn nothing_is_a_candidate_without_floors() {
        let raws = [raw(
            "big.bin",
            EntryKind::File,
            SCAN_DEV,
            1,
            1,
            u64::MAX / 512,
        )];
        let listing = list(
            Path::new("/scan"),
            &raws,
            SCAN_DEV,
            &EMPTY,
            &EMPTY,
            &FileFloors::NONE,
        );
        assert!(listing.large.is_empty());
        assert!(listing.images.is_empty());
    }

    /// A large file and an image, each above its floor, owned by `uid`.
    fn owned_by(uid: u32, ino: u64) -> [RawEntry; 2] {
        let owned = |entry: RawEntry| RawEntry { uid, ..entry };
        [
            owned(raw(
                &format!("{uid}.bin"),
                EntryKind::File,
                SCAN_DEV,
                ino,
                1,
                101,
            )),
            owned(raw(
                &format!("{uid}.qcow2"),
                EntryKind::File,
                SCAN_DEV,
                ino + 1,
                1,
                201,
            )),
        ]
    }

    #[test]
    fn only_a_file_the_floors_uid_owns_is_a_large_file_candidate() {
        let dir = Path::new("/scan");
        let raws = [owned_by(0, 1), owned_by(1000, 3)].concat();
        let floors = FileFloors {
            uid: Some(1000),
            ..FLOORS
        };

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &EMPTY, &floors);

        assert_eq!(listing.large, [candidate(dir, "1000.bin", 101, 0)]);
        // Images ignore the owner, and every file's bytes still count.
        assert_eq!(
            listing.images,
            [
                candidate(dir, "0.qcow2", 201, 0),
                candidate(dir, "1000.qcow2", 201, 0),
            ]
        );
        assert_eq!(listing.files, 4);
        assert_eq!(listing.bytes, (101 + 201) * 2 * 512);
    }

    #[test]
    fn without_a_uid_every_owner_offers_large_files() {
        let dir = Path::new("/scan");
        let raws = [owned_by(0, 1), owned_by(1000, 3)].concat();

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &EMPTY, &FLOORS);

        assert_eq!(FileFloors::SCAN.uid, None);
        assert_eq!(FileFloors::NONE.uid, None);
        assert_eq!(
            listing.large,
            [
                candidate(dir, "0.bin", 101, 0),
                candidate(dir, "1000.bin", 101, 0),
            ]
        );
        assert_eq!(listing.images.len(), 2);
    }

    #[test]
    fn a_directory_keeps_at_most_cap_candidates_largest_first() {
        let dir = Path::new("/scan");
        let raws = [
            raw("c", EntryKind::File, SCAN_DEV, 1, 1, 101),
            raw("b", EntryKind::File, SCAN_DEV, 2, 1, 200),
            raw("d", EntryKind::File, SCAN_DEV, 3, 1, 300),
            raw("a", EntryKind::File, SCAN_DEV, 4, 1, 200),
        ];
        let floors = FileFloors { cap: 2, ..FLOORS };

        let listing = list(dir, &raws, SCAN_DEV, &EMPTY, &EMPTY, &floors);

        assert_eq!(
            listing.large,
            [candidate(dir, "d", 300, 0), candidate(dir, "a", 200, 0)]
        );
    }

    #[test]
    fn the_coordinator_keeps_at_most_cap_candidates_largest_first() {
        let dir = Path::new("/scan");
        let report = |large: Vec<FileEntry>, images: Vec<FileEntry>| DirReport::<()> {
            path: dir.to_path_buf(),
            owner: Owner::Unclaimed,
            files: 0,
            bytes: 0,
            linked: Vec::new(),
            large,
            images,
            dir_files: Vec::new(),
            incomplete: false,
            read_only: false,
            report: None,
        };
        let mut walked = Walked::default();
        let mut seen = HashSet::new();
        let mut large = Top::new(3);

        for mut r in [
            report(
                vec![candidate(dir, "e", 500, 0), candidate(dir, "b", 200, 0)],
                vec![candidate(dir, "x.vdi", 900, 0)],
            ),
            report(
                vec![
                    candidate(dir, "d", 400, 0),
                    candidate(dir, "c", 200, 0),
                    candidate(dir, "a", 100, 0),
                ],
                vec![candidate(dir, "y.vdi", 900, 0)],
            ),
        ] {
            absorb(&mut walked, &mut seen, &mut large, &mut r);
        }

        assert_eq!(
            large.into_vec(),
            [
                candidate(dir, "e", 500, 0),
                candidate(dir, "d", 400, 0),
                candidate(dir, "b", 200, 0),
            ]
        );
        assert_eq!(walked.images.len(), 2);
    }

    /// On a real tree: only unclaimed files, at most `cap`, largest first.
    /// Exact sizes are the pure tests' to check, since a compressing
    /// filesystem (ZFS) reports `st_blocks` late.
    #[test]
    fn a_walk_keeps_the_largest_unclaimed_files() {
        let root_dir = fixture();
        let claimed = root_dir.join("claimed");
        let sub = root_dir.join("sub");
        fs::create_dir(&claimed).unwrap();
        fs::create_dir(&sub).unwrap();
        fs::write(claimed.join("huge"), vec![b'h'; 256 * 1024]).unwrap();
        let loose = [root_dir.join("a"), root_dir.join("b"), sub.join("c")];
        for path in &loose {
            fs::write(path, vec![b'x'; 64 * 1024]).unwrap();
        }
        let image = sub.join("disk.vmdk");
        fs::write(&image, vec![b'v'; 64 * 1024]).unwrap();
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let floors = FileFloors {
            large: 0,
            image: 0,
            cap: 2,
            uid: None,
        };

        let walked = walk(
            vec![root(&root_dir)],
            &WalkOptions {
                files: floors,
                file_dirs: &[],
                ..options(&skip, &wanted)
            },
            |dir: &Dir<'_>| {
                if dir.unit.path == claimed {
                    Visit {
                        decision: Decision::Size(0),
                        report: None,
                    }
                } else {
                    descend::<()>(dir)
                }
            },
            |_| {},
        )
        .unwrap();

        let mtime = |path: &Path| Some(fs::symlink_metadata(path).unwrap().mtime());
        assert_eq!(walked.large_files.len(), 2);
        for file in &walked.large_files {
            assert!(loose.contains(&file.path), "{file:?}");
            assert_eq!(file.modified, mtime(&file.path));
        }
        assert!(walked
            .large_files
            .windows(2)
            .all(|w| w[0].size_bytes >= w[1].size_bytes));
        let images: Vec<&Path> = walked.images.iter().map(|f| f.path.as_path()).collect();
        assert_eq!(images, [image.as_path()]);
        assert_eq!(walked.images[0].modified, mtime(&image));
    }

    #[test]
    fn a_directory_that_stops_offering_files_offers_none_below_it() {
        let root_dir = fixture();
        let off = root_dir.join("off");
        let below = off.join("below");
        fs::create_dir_all(&below).unwrap();
        let kept = root_dir.join("kept.bin");
        let hidden = [off.join("own.bin"), below.join("deep.bin")];
        let image = below.join("disk.qcow2");
        for path in hidden.iter().chain([&kept, &image]) {
            fs::write(path, vec![b'x'; 64 * 1024]).unwrap();
        }
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let floors = FileFloors {
            large: 0,
            image: 0,
            cap: 8,
            uid: None,
        };

        let walked = walk(
            vec![root(&root_dir)],
            &WalkOptions {
                files: floors,
                file_dirs: &[],
                ..options(&skip, &wanted)
            },
            |dir: &Dir<'_>| Visit::<()> {
                decision: Decision::Descend {
                    owner: dir.unit.owner,
                    project: Arc::clone(&dir.unit.project),
                    // Asked to offer again below, which it cannot.
                    offers_files: dir.unit.path != off,
                },
                report: None,
            },
            |_| {},
        )
        .unwrap();

        let large: Vec<&Path> = walked
            .large_files
            .iter()
            .map(|f| f.path.as_path())
            .collect();
        assert_eq!(large, [kept.as_path()]);
        assert_eq!(walked.images, []);
        // Its bytes still count, for the same owner.
        let all = [&kept, &image].into_iter().chain(&hidden);
        let files: u64 = all.map(|p| disk(p)).sum();
        let dirs = [&root_dir, &off, &below]
            .map(|p| disk(p))
            .iter()
            .sum::<u64>();
        assert_eq!(walked.sizes.get(&Owner::Unclaimed), Some(&(files + dirs)));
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

    /// Sets `dir`'s mode, and restores `0o755` when dropped so the fixture
    /// stays removable.
    struct Mode(PathBuf);

    impl Mode {
        fn set(dir: &Path, mode: u32) -> Self {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
            Self(dir.to_path_buf())
        }
    }

    impl Drop for Mode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn a_non_empty_write_locked_directory_marks_its_owner_read_only() {
        let root_dir = fixture();
        // Item 0 holds a locked folder deep inside; Item 1's own root is
        // locked; Item 2's locked folder is empty, which `rm` can remove.
        let deep = root_dir.join("deep");
        let locked = deep.join("src");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("main.rs"), b"fn main() {}").unwrap();
        let top = root_dir.join("top");
        fs::create_dir(&top).unwrap();
        fs::write(top.join("x"), b"x").unwrap();
        let empty = root_dir.join("empty");
        fs::create_dir_all(empty.join("hollow")).unwrap();
        // An unclaimed locked folder marks no Item.
        let loose = root_dir.join("loose");
        fs::create_dir(&loose).unwrap();
        fs::write(loose.join("y"), b"y").unwrap();
        let _modes = [
            Mode::set(&locked, 0o555),
            Mode::set(&top, 0o555),
            Mode::set(&empty.join("hollow"), 0o555),
            Mode::set(&loose, 0o555),
        ];
        let (skip, wanted) = (BTreeSet::new(), Wanted::default());
        let items = [deep, top, empty];

        let walked = walk(
            vec![root(&root_dir)],
            &options(&skip, &wanted),
            |dir: &Dir<'_>| match items.iter().position(|p| *p == dir.unit.path) {
                Some(n) => Visit {
                    decision: Decision::Size(n),
                    report: None,
                },
                None => descend::<()>(dir),
            },
            |_| {},
        )
        .unwrap();

        assert_eq!(
            walked.read_only,
            BTreeSet::from([Owner::Unclaimed, Owner::Item(0), Owner::Item(1)])
        );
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
