//! The Scan engine's I/O: it walks a Volume without crossing filesystems or
//! following symlinks, and hands what it saw to `leteo_core` to classify.
//!
//! - `evidence`: what one directory holds — each child's kind, the mtimes
//!   and bounded contents the registry asks for — and its project context.
//! - `walker`: the parallel walk that lists each directory once, counts its
//!   bytes for the owner a visitor names, and never leaves the root's device.
//! - `host`: what is known about the machine before the walk: the commands a
//!   Step can start, and where each tool keeps its cache.
//! - `probe`: runs a `Signature::Probe` detector's command for its stdout.
//! - `toolchain_defaults`: each version manager's global default, read from
//!   its own files, which keeps that version from being flagged unpinned.
//! - [`scan`]: the pipeline over all three: walk and classify, index the
//!   pins, size what was claimed, the `~/.cache` remainder, the probes, the
//!   file passes, then the report `leteo_core` assembles.
//! - [`rescan`]: one Category again, from the paths it can claim rather than
//!   a full walk.
//! - [`ScanSession`]: one Scan at a time, its cancel flag, and the last
//!   Scan a rescan builds on.
//! - [`run_scan`] and [`run_rescan`]: a Scan and a rescan as the app runs
//!   them, from the machine's Volumes, `$HOME` and tools.

mod evidence;
mod host;
mod probe;
mod toolchain_defaults;
mod walker;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::io;
use std::mem;
use std::num::NonZeroUsize;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use leteo_core::adapters::pins::{indexes_pins_at, pins_of};
use leteo_core::detectors::cache_remainder::{self, CacheEntry};
use leteo_core::detectors::scan::{self as core_scan, report, Findings, ReportInput};
use leteo_core::detectors::walk::{visit_enabled, Visit as CoreVisit};
use leteo_core::detectors::{
    agent_worktree, claimed_by_disabled, detector_in, large_file, libvirt, vm_image, Candidate,
    Detector, FileEntry, ProbeRun, Signature, REGISTRY,
};
use leteo_core::domain::{
    is_excluded, is_snapshot_identifier, remove_category, upsert_category, walk_mounts,
    CategoryResult, DeniedPath, DeniedReason, DirEvidence, Entry, FoundSoFar, HostContext, Item,
    Pin, PinIndex, ProgressThrottle, ProjectContext, RescanOutcome, ScanItem, ScanOutcome,
    ScanProgress, ScanReport, ScanResult, SelectionError, Settings, Volume,
};

use self::evidence::{child_context, entry_kind, Wanted, CONTEXT_MARKERS};
use self::host::host_context;
pub(crate) use self::host::{cleaned_dir, Machine};
use self::probe::ProbeError;
use self::walker::{walk, Decision, Dir, FileFloors, Listed, Owner, Unit, Visit, WalkOptions};
use super::process::ToolError;
use super::snapper;
use super::volumes::{self, VolumeDetectError};
use super::worktrees;

/// How long each probe may run in production.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// The most worker threads a Scan walks with in production.
const MAX_THREADS: usize = 8;

/// Everything one Scan runs on.
#[derive(Debug)]
pub struct ScanInput<'a> {
    /// The Volume being scanned, echoed in the report.
    pub volume: Volume,
    /// The directories to walk, one per mount kept by `walk_mounts`.
    pub roots: Vec<PathBuf>,
    /// Paths never entered: the machine's other mount targets (S7).
    pub skip: BTreeSet<PathBuf>,
    /// The user's home directory, which a leading `~` expands to.
    pub home: &'a Path,
    /// What is known about the machine, such as which commands it has.
    pub host: &'a HostContext,
    /// The settings pre-selection and agent checkouts follow.
    pub settings: &'a Settings,
    /// The time pre-selection is judged at, in Unix seconds.
    pub now: i64,
    /// The detectors to run, in tie-break order.
    pub registry: &'static [Detector],
    /// Worker threads for the walk.
    pub threads: NonZeroUsize,
    /// How long each probe may run.
    pub probe_timeout: Duration,
    /// Whether a Scan also sizes the detectors' known locations alongside
    /// the walk and sends them as early findings ([`early_findings`]). A
    /// rescan ignores it.
    pub early_findings: bool,
}

/// Why a Scan or a rescan could not run or finish.
#[derive(Debug)]
pub enum ScanError {
    /// Another Scan or rescan, or a Run, holds the busy slot.
    Busy,
    /// A snapshot listing holds the busy slot until its polkit dialog is
    /// answered or dismissed.
    Listing,
    /// A rescan was asked for before any Scan completed in this session.
    NoPreviousScan,
    /// A rescan named a Category no detector has.
    UnknownCategory(String),
    /// A rescan named a Category whose detector the settings turn off.
    CategoryDisabled(String),
    /// A rescan named a Category the held Scan has no row for, because its
    /// detector was off when that Scan ran.
    CategoryNotInScan(String),
    /// No detected Volume has this id.
    VolumeNotFound(String),
    /// The settings ignore the Volume with this id.
    VolumeIgnored(String),
    /// The machine's Volumes could not be detected.
    Volumes(VolumeDetectError),
    /// A root to walk could not be `lstat`ed, or is not a directory.
    RootUnreadable {
        /// The root.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// The walk itself failed: no worker could start, or one panicked.
    Walk(io::Error),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("a Scan is already running"),
            Self::Listing => f.write_str(LISTING_HOLDS_SLOTS),
            Self::NoPreviousScan => f.write_str("no Scan has run yet"),
            Self::UnknownCategory(id) => write!(f, "unknown Category: {id}"),
            Self::CategoryDisabled(id) => write!(f, "{id} is turned off in Settings"),
            Self::CategoryNotInScan(id) => write!(
                f,
                "{id} was off when this Scan ran; run a new Scan to include it"
            ),
            Self::VolumeNotFound(id) => write!(f, "no Volume with id {id}"),
            Self::VolumeIgnored(id) => write!(f, "the Volume {id} is ignored in Settings"),
            Self::Volumes(e) => e.fmt(f),
            Self::RootUnreadable { path, source } => {
                write!(f, "could not read {}: {source}", path.display())
            }
            Self::Walk(e) => write!(f, "the Scan failed: {e}"),
        }
    }
}

impl std::error::Error for ScanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // Shown as this error, so its source is this error's source.
            Self::Volumes(e) => e.source(),
            Self::RootUnreadable { source, .. } => Some(source),
            Self::Walk(e) => Some(e),
            Self::Busy
            | Self::Listing
            | Self::NoPreviousScan
            | Self::UnknownCategory(_)
            | Self::CategoryDisabled(_)
            | Self::CategoryNotInScan(_)
            | Self::VolumeNotFound(_)
            | Self::VolumeIgnored(_) => None,
        }
    }
}

impl From<VolumeDetectError> for ScanError {
    fn from(e: VolumeDetectError) -> Self {
        Self::Volumes(e)
    }
}

/// Why a Scan, a rescan or a Run is refused while a snapshot listing holds
/// the busy slots: its launch is never signalled (D174), so only the user
/// ends it.
pub const LISTING_HOLDS_SLOTS: &str =
    "Snapshots are being listed; answer or dismiss the polkit dialog first.";

/// What holds the [`ScanSession`]'s busy slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// A Scan or a rescan, which [`ScanSession::cancel`] cancels.
    Scan,
    /// A Run, which only its own Stop ends.
    Run,
    /// A snapshot listing, which ends only when its launch exits.
    Listing,
}

/// The busy slot: what holds it and its cancel flag, or `None` when nothing
/// runs.
type Slot = Arc<Mutex<Option<(Holder, Arc<AtomicBool>)>>>;

/// The app's Scan state: which run, if any, holds the busy slot, and the
/// last completed Scan.
///
/// A Scan, a rescan, a Run and a snapshot listing share the one slot, so
/// only one runs at a time. A clone shares the slot and the last Scan, so a
/// run can own one on another thread.
#[derive(Debug, Default, Clone)]
pub struct ScanSession {
    /// What holds the slot and its cancel flag, or `None` when nothing runs.
    running: Slot,
    /// The last completed Scan, with each rescan's result swapped in.
    last: Arc<Mutex<Option<LastScan>>>,
}

impl ScanSession {
    /// Takes the busy slot for a new Scan or rescan, with a fresh cancel
    /// flag.
    ///
    /// # Errors
    ///
    /// Those of [`begin_held`](Self::begin_held).
    pub fn begin(&self) -> Result<RunGuard, ScanError> {
        self.begin_held(Holder::Scan)
    }

    /// Takes the busy slot for `holder`, with a fresh cancel flag that only
    /// a [`Holder::Scan`]'s [`cancel`](Self::cancel) sets.
    ///
    /// # Errors
    ///
    /// - [`ScanError::Listing`] while a snapshot listing holds the slot;
    /// - [`ScanError::Busy`] while a Scan, rescan or Run holds it.
    pub fn begin_held(&self, holder: Holder) -> Result<RunGuard, ScanError> {
        let mut running = lock(&self.running);
        match running.as_ref() {
            Some((Holder::Listing, _)) => return Err(ScanError::Listing),
            Some(_) => return Err(ScanError::Busy),
            None => {}
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *running = Some((holder, Arc::clone(&cancel)));
        Ok(RunGuard {
            slot: Arc::clone(&self.running),
            cancel,
        })
    }

    /// Sets the running Scan's or rescan's cancel flag and returns `true`,
    /// or returns `false` when none runs: when nothing holds the slot, or a
    /// Run or a snapshot listing does, which a cancel never ends. A later
    /// run is never affected: it gets a fresh flag.
    pub fn cancel(&self) -> bool {
        match lock(&self.running).as_ref() {
            Some((Holder::Scan, cancel)) => {
                cancel.store(true, Ordering::Relaxed);
                true
            }
            Some((Holder::Run | Holder::Listing, _)) | None => false,
        }
    }

    /// Keeps `last` as the Scan a rescan builds on, replacing any earlier one.
    pub fn store(&self, last: LastScan) {
        *lock(&self.last) = Some(last);
    }

    /// A copy of the last completed Scan, or `None` before the first.
    pub fn last_scan(&self) -> Option<LastScan> {
        lock(&self.last).clone()
    }

    /// What `read` takes from the last completed Scan, read in place under
    /// the lock so nothing it leaves is copied, or `None` before the first.
    pub fn read_last<T>(&self, read: impl FnOnce(&LastScan) -> T) -> Option<T> {
        lock(&self.last).as_ref().map(read)
    }

    /// Swaps a rescanned Category's `result` into the stored report, leaving
    /// its `unclaimedBytes` as the Scan's walk measured it. The devices of
    /// its Items are read again; those of Items no longer in the report are
    /// dropped.
    ///
    /// # Errors
    ///
    /// - [`ScanError::NoPreviousScan`]: no Scan has been stored;
    /// - [`ScanError::UnknownCategory`]: the report has no Category with
    ///   `result.id`; the report is unchanged.
    pub fn replace_category(&self, result: CategoryResult) -> Result<(), ScanError> {
        let devs = item_devs(&result.items);
        let mut last = lock(&self.last);
        let last = last.as_mut().ok_or(ScanError::NoPreviousScan)?;
        let id = result.id;
        if core_scan::replace_category(&mut last.report, result) {
            last.refresh_devs(devs);
            Ok(())
        } else {
            Err(ScanError::UnknownCategory(id.to_owned()))
        }
    }

    /// Puts a Category's `result` into the stored report: in place of the
    /// one with the same id, as [`replace_category`](Self::replace_category)
    /// does, or else after the last one, such as the Snapshots Category a
    /// listing adds. Its Items' devices are read as there; a path lstat cannot
    /// read, or a snapshot's `snapper:` identifier, has none.
    ///
    /// # Errors
    ///
    /// [`ScanError::NoPreviousScan`]: no Scan has been stored.
    pub fn upsert_category(&self, result: CategoryResult) -> Result<(), ScanError> {
        let devs = item_devs(&result.items);
        let mut last = lock(&self.last);
        let last = last.as_mut().ok_or(ScanError::NoPreviousScan)?;
        upsert_category(&mut last.report, result);
        last.refresh_devs(devs);
        Ok(())
    }

    /// Takes the Category whose id is `id` out of the stored Scan, with the
    /// devices of its Items; a Scan without it is left as it is.
    ///
    /// # Errors
    ///
    /// [`ScanError::NoPreviousScan`]: no Scan has been stored.
    pub fn remove_category(&self, id: &str) -> Result<(), ScanError> {
        let mut last = lock(&self.last);
        let last = last.as_mut().ok_or(ScanError::NoPreviousScan)?;
        remove_category(&mut last.report, id);
        last.refresh_devs(BTreeMap::new());
        Ok(())
    }
}

/// One run's hold on the [`ScanSession`]'s busy slot. Dropping it frees the
/// slot, so a run that errors or panics releases it too.
#[derive(Debug)]
pub struct RunGuard {
    slot: Slot,
    cancel: Arc<AtomicBool>,
}

impl RunGuard {
    /// The flag [`ScanSession::cancel`] sets for this run.
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut running = lock(&self.slot);
        if running
            .as_ref()
            .is_some_and(|(_, c)| Arc::ptr_eq(c, &self.cancel))
        {
            *running = None;
        }
    }
}

/// A completed Scan and the inputs a rescan of it needs.
#[derive(Debug, Clone)]
pub struct LastScan {
    /// The report, with each rescan's result swapped in.
    pub report: ScanReport,
    /// The Volume that was scanned.
    pub volume: Volume,
    /// The roots that were walked.
    pub roots: Vec<PathBuf>,
    /// The paths the walk never entered.
    pub skip: BTreeSet<PathBuf>,
    /// The home directory a leading `~` expanded to.
    pub home: PathBuf,
    /// Each Item path's device as lstat read it when the Scan was stored or
    /// its Category was swapped in; a path lstat could not read has none.
    /// It is read after the walk, not during it, so a mount made over an
    /// Item path during the Scan is recorded as the new device; the
    /// preflight's live mount check (`MountRoot` / `HoldsMountPoint`)
    /// refuses that path instead.
    pub item_devs: BTreeMap<PathBuf, u64>,
    /// `false` for the stand-in a snapshot listing stores when no Scan of
    /// its Volume ran this session ([`for_listing`](Self::for_listing)): it
    /// walked nothing, so no rescan builds on it.
    pub walked: bool,
}

impl LastScan {
    /// The Scan of `input` that produced `report`.
    pub fn new(input: &ScanInput<'_>, report: ScanReport) -> Self {
        Self {
            volume: input.volume.clone(),
            roots: input.roots.clone(),
            skip: input.skip.clone(),
            home: input.home.to_path_buf(),
            item_devs: item_devs(report.categories.iter().flat_map(|c| &c.items)),
            report,
            walked: true,
        }
    }

    /// The stand-in a snapshot listing stores for `volume` when no Scan of
    /// it ran this session: a report holding the listed `snapshots`
    /// Category alone, freshly read, so a cached report's Items never become
    /// Plan input (D128). It walked no root and skipped nothing; its Plan
    /// takes the Volume's mounts as mount points and `home` for `~`.
    /// `snapper_configured` is set, since snapper listed.
    pub fn for_listing(volume: Volume, home: PathBuf, snapshots: CategoryResult, now: i64) -> Self {
        let report = ScanReport {
            volume: volume.clone(),
            categories: vec![snapshots],
            denied: Vec::new(),
            unclaimed_bytes: 0,
            duration_ms: 0,
            scanned_at: now,
            snapper_configured: true,
            pins: PinIndex::default(),
        };
        Self {
            item_devs: item_devs(report.categories.iter().flat_map(|c| &c.items)),
            report,
            volume,
            roots: Vec::new(),
            skip: BTreeSet::new(),
            home,
            walked: false,
        }
    }

    /// Drops the devices of paths no longer in the report, then records
    /// `devs`, freshly read for a Category just swapped in.
    fn refresh_devs(&mut self, devs: BTreeMap<PathBuf, u64>) {
        let kept: BTreeSet<&Path> = self
            .report
            .categories
            .iter()
            .flat_map(|c| &c.items)
            .map(|i| i.item.path.as_path())
            .collect();
        self.item_devs
            .retain(|path, _| kept.contains(path.as_path()));
        self.item_devs.extend(devs);
    }

    /// The size, as the Scan measured it, of the one Item at `path`: the
    /// `needed` a move of it is fitted against (D266).
    ///
    /// # Errors
    ///
    /// [`SelectionError::UnknownPath`] if no Item is at `path`, and
    /// [`SelectionError::AmbiguousPath`] if more than one is.
    pub fn item_size(&self, path: &Path) -> Result<u64, SelectionError> {
        let mut at_path = self
            .report
            .categories
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.item.path == path);
        match (at_path.next(), at_path.next()) {
            (Some(found), None) => Ok(found.item.size_bytes),
            (Some(_), Some(_)) => Err(SelectionError::AmbiguousPath(path.to_path_buf())),
            (None, _) => Err(SelectionError::UnknownPath(path.to_path_buf())),
        }
    }

    /// The Scan as a Plan reads it: `home`, every Item of the report in
    /// report order, and as mount points the walked roots, the skipped paths
    /// and every mount of the scanned Volume, sorted, each once. Listing a
    /// path that is not a mount point only makes the Plan refuse more.
    pub fn scan_result(&self) -> ScanResult {
        let mount_points: BTreeSet<PathBuf> = self
            .roots
            .iter()
            .chain(&self.skip)
            .cloned()
            .chain(self.volume.mounts.iter().map(|m| PathBuf::from(&m.target)))
            .collect();
        let items = self
            .report
            .categories
            .iter()
            .flat_map(|c| &c.items)
            .map(|i| i.item.clone())
            .collect();
        ScanResult::new(self.home.clone(), mount_points.into_iter().collect(), items)
    }
}

/// The device of each of `items`' paths, read by lstat now. A path lstat
/// cannot read has no entry, so a preflight cannot take it as unchanged;
/// nor has a snapshot's identifier, which is never lstat'd.
pub fn item_devs<'a>(items: impl IntoIterator<Item = &'a ScanItem>) -> BTreeMap<PathBuf, u64> {
    items
        .into_iter()
        .filter(|i| !is_snapshot_identifier(&i.item.path))
        .filter_map(|i| {
            let meta = fs::symlink_metadata(&i.item.path).ok()?;
            Some((i.item.path.clone(), meta.dev()))
        })
        .collect()
}

/// Locks `mutex`, recovering the data if a holder panicked: every value it
/// guards is whole after each write.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Scans the Volume whose UUID is `volume_id`, as the app runs it, and keeps
/// a completed report in `session` for rescans.
///
/// `run` is `session`'s busy slot, taken by the caller before the run is
/// handed to another thread, so a cancel sent in between is not lost; it is
/// freed when the Scan returns. A run cancelled before it starts gives
/// [`ScanOutcome::Cancelled`] without detecting the Volumes. The Volume and the
/// machine's other mount targets come from [`volumes::detect`]; the roots
/// are its mounts kept by [`walk_mounts`]; `home` is `$HOME` resolved by
/// [`volumes::home_path`]; the host is what [`host_context`] finds. The
/// whole [`REGISTRY`] runs with the caller's `settings`, on at most
/// [`MAX_THREADS`] workers. A completed report's `snapper_configured` is
/// [`snapper::configured`] on [`snapper::CONFIGS_DIR`], set before it is
/// stored, so a rescan keeps it.
///
/// # Errors
///
/// - [`ScanError::VolumeIgnored`]: `settings` ignore `volume_id`;
/// - [`ScanError::Volumes`]: the machine's Volumes could not be detected;
/// - [`ScanError::VolumeNotFound`]: no detected Volume has `volume_id`;
/// - and those of [`scan`].
pub fn run_scan(
    session: &ScanSession,
    run: RunGuard,
    volume_id: &str,
    settings: &Settings,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanOutcome, ScanError> {
    if run.cancel_flag().load(Ordering::Relaxed) {
        return Ok(ScanOutcome::Cancelled);
    }
    refuse_ignored(volume_id, settings)?;
    let (volume, roots, skip) = scan_target(volumes::detect()?, volume_id)?;
    let home = home();
    let host = host_context(&Machine::here(&home), settings, run.cancel_flag());
    let input = ScanInput {
        volume,
        roots,
        skip,
        home: &home,
        host: &host,
        settings,
        now: unix_now(),
        registry: REGISTRY,
        threads: threads(),
        probe_timeout: PROBE_TIMEOUT,
        early_findings: true,
    };
    let mut outcome = scan(&input, run.cancel_flag(), progress)?;
    if let ScanOutcome::Completed { report } = &mut outcome {
        report.snapper_configured = snapper::configured(Path::new(snapper::CONFIGS_DIR));
        session.store(LastScan::new(&input, ScanReport::clone(report)));
    }
    Ok(outcome)
}

/// Rescans the Category `id` over the last Scan in `session`, as the app
/// runs it, and swaps a completed result into the stored report.
///
/// `run` is `session`'s busy slot, taken by the caller as [`run_scan`]'s
/// is, and freed when the rescan returns. The Volume, roots, skip
/// set and `home` are the last Scan's; the host is built as [`run_scan`]
/// builds it, and `settings` are the caller's, read fresh for this rescan:
/// its excluded paths and disabled detectors are never those the Scan ran
/// with.
///
/// # Errors
///
/// - [`ScanError::NoPreviousScan`]: no Scan has completed in this session;
/// - and those of [`rescan`].
pub fn run_rescan(
    session: &ScanSession,
    run: RunGuard,
    id: &str,
    settings: &Settings,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<RescanOutcome, ScanError> {
    // A listing's stand-in walked nothing, so there is no Scan to build on.
    let LastScan {
        report,
        volume,
        roots,
        skip,
        home,
        ..
    } = session
        .last_scan()
        .filter(|last| last.walked)
        .ok_or(ScanError::NoPreviousScan)?;
    let host = host_context(&Machine::here(&home), settings, run.cancel_flag());
    let input = ScanInput {
        volume,
        roots,
        skip,
        home: &home,
        host: &host,
        settings,
        now: unix_now(),
        registry: REGISTRY,
        threads: threads(),
        probe_timeout: PROBE_TIMEOUT,
        early_findings: false,
    };
    let outcome = rescan(&input, &report, id, run.cancel_flag(), progress)?;
    if let RescanOutcome::Completed { category } = &outcome {
        session.replace_category(category.clone())?;
    }
    Ok(outcome)
}

/// Refuses a Scan of the Volume `volume_id` when `settings` ignore it.
/// Only the Scan is refused: [`scan_target`] still skips an ignored
/// Volume's mount targets, so a Scan of another Volume never enters it.
///
/// # Errors
///
/// [`ScanError::VolumeIgnored`] when `volume_id` is in
/// [`Settings::ignored_volumes`].
fn refuse_ignored(volume_id: &str, settings: &Settings) -> Result<(), ScanError> {
    if settings
        .ignored_volumes
        .iter()
        .any(|uuid| uuid == volume_id)
    {
        return Err(ScanError::VolumeIgnored(volume_id.to_owned()));
    }
    Ok(())
}

/// The Volume among `volumes` whose UUID is `volume_id`, the roots to walk
/// on it and the paths the walk must not enter: every mount target on the
/// machine (S7), the walk roots and `/` included. The walk tests the set
/// only against the children it lists, so a root is never skipped itself,
/// only reached from another; a rescan root is rejected only by a skipped
/// path strictly inside its walk root.
///
/// # Errors
///
/// [`ScanError::VolumeNotFound`] when no Volume has `volume_id`.
fn scan_target(
    volumes: Vec<Volume>,
    volume_id: &str,
) -> Result<(Volume, Vec<PathBuf>, BTreeSet<PathBuf>), ScanError> {
    let skip = volumes
        .iter()
        .flat_map(|v| &v.mounts)
        .map(|m| PathBuf::from(&m.target))
        .collect();
    let volume = volumes
        .into_iter()
        .find(|v| v.uuid == volume_id)
        .ok_or_else(|| ScanError::VolumeNotFound(volume_id.to_owned()))?;
    let roots = walk_mounts(&volume)
        .into_iter()
        .map(|m| PathBuf::from(&m.target))
        .collect();
    Ok((volume, roots, skip))
}

/// `$HOME`, resolved as Volume detection resolves it. With `$HOME` unset
/// it is empty, so no `~` path matches anything under an absolute root.
pub(crate) fn home() -> PathBuf {
    volumes::home_path(env::var_os("HOME")).unwrap_or_default()
}

/// Whether `path` is, or links to, a regular file someone may execute.
pub(crate) fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The current time in Unix seconds; 0 if the clock is before 1970.
pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Worker threads for a Scan: one per available core, at most
/// [`MAX_THREADS`], and one when the core count is unknown.
fn threads() -> NonZeroUsize {
    let cores = std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
    NonZeroUsize::new(MAX_THREADS).map_or(cores, |max| cores.min(max))
}

/// What the visitor hands the coordinator about one directory: what it was
/// found to be, and the pins its pin files hold.
#[derive(Debug)]
struct Reported {
    /// What the directory was found to be, if anything worth recording.
    found: Option<Found>,
    /// The pins of its pin files, from [`pins_of`].
    pins: Vec<Pin>,
    /// The project it is the root of, when it is an agent worktree.
    worktree: Option<Arc<ProjectContext>>,
}

impl Reported {
    /// The three as one report, or `None` when all are empty.
    fn of(
        found: Option<Found>,
        pins: Vec<Pin>,
        worktree: Option<Arc<ProjectContext>>,
    ) -> Option<Self> {
        (found.is_some() || !pins.is_empty() || worktree.is_some()).then_some(Self {
            found,
            pins,
            worktree,
        })
    }
}

/// What one directory was found to be.
#[derive(Debug)]
enum Found {
    /// A detector claimed it: the `n`th Item, sized once the walk is done.
    Item(usize, Box<Item>),
    /// An unclaimed directory directly inside `~/.cache`: the `m`th entry.
    CacheEntry(usize, PathBuf),
    /// It could not be listed and no detector claimed it.
    Denied(DeniedPath),
}

/// Runs one Scan of `input.roots` and assembles its report.
///
/// In order:
///
/// 1. every root at or under one of `input.settings.excluded_paths` is
///    dropped, and every other is `lstat`ed; its device bounds the walk below
///    it. An excluded path inside a root is never entered: nothing under it is
///    classified or counted;
/// 2. the walk offers each directory to the registry, less the detectors
///    `input.settings` disables, through [`visit_enabled`]. A claimed
///    directory is sized whole as one Item and nothing inside it is
///    classified; an unclaimed one is descended into. An unclaimed directory
///    directly inside `home/.cache` sizes as a cache entry, unless
///    `cache-remainder` is disabled or the whole registry would give it to a
///    disabled detector ([`claimed_by_disabled`]): its bytes stay unclaimed.
///    A directory that cannot be listed is still offered, with no
///    entries: claimed, it is an Item whose size is incomplete (S4);
///    unclaimed, it is a [`DeniedPath`];
/// 3. every unclaimed directory the walk offers whose pins
///    [`indexes_pins_at`] keeps gives the pins its pin files hold
///    ([`pins_of`]), read on the worker that listed it. They are folded into
///    the Scan's [`PinIndex`] under the directory's path. A claimed Item's
///    own pin files are not indexed, nor are those inside it, which is never
///    offered; nor are those in third-party trees or toolchain install
///    roots, which the walk still descends into (D123);
/// 4. the walk's counted bytes are totalled;
/// 5. the `~/.cache` entries no detector claimed become the remainder;
///    then the file passes run on the walk's file candidates, never inside a
///    claimed Item: [`vm_image::images`], then [`large_file::largest`] with
///    every image Item claimed too, so no file is two Items. A large-file
///    candidate is only a file the owner of `input.home` owns, so a root
///    Volume offers no system or package file the user's `rm` could not
///    remove; `std` has no `getuid`, so home's owner stands in for the user,
///    and a home that cannot be `lstat`ed filters nothing. A pass that
///    `input.settings` disables has no result; a disabled `vm-image`'s
///    images still stay out of `large-file`. A directory a disabled detector
///    would claim, and a `~/.cache` entry that is not sized as one, offer
///    no file in their subtree to either pass, so a disabled detector's
///    directory stays out of every other Category while its bytes stay
///    unclaimed. The files directly inside a libvirt images directory go to
///    [`libvirt::session`] or [`libvirt::system_in`] alone, whatever their
///    size or owner ([`libvirt_passes`]); with that pass disabled, the
///    directory's whole subtree offers no file either. Last, each linked
///    worktree an agent made is one Item beside those inside it
///    ([`agent_worktree_items`]);
/// 6. each enabled `Signature::Probe` detector runs its command, with no
///    shell and for at most `input.probe_timeout`. What happened — its
///    stdout, its stderr on a non-zero exit, or that it is not installed —
///    goes to the detector's `read` in `leteo_core`, with the Items the walk
///    claimed for it, and `read` decides its findings, less those under an
///    excluded path ([`run_probe`]). A failed probe never fails the Scan (S5);
/// 7. each version manager's global default is read
///    ([`toolchain_defaults::read`]), and `leteo_core` assembles the report,
///    the unpinned flag and pre-selection included.
///
/// `progress` receives what the walk has counted so far, on the calling
/// thread after a directory is listed, at most once per
/// [`ProgressThrottle::INTERVAL_MS`]. The first directory is always reported.
/// Each message also carries the time since the Scan started, the Volume's
/// used bytes, and, with `input.early_findings`, the [`early_findings`]
/// totals that arrived since the last message. The early pass runs on its
/// own thread beside the walk and is stopped once the walk ends or is
/// cancelled; what it had not sent by then is dropped, since the completed
/// report supersedes it. It never changes the report.
///
/// # Errors
///
/// - [`ScanError::RootUnreadable`]: a root cannot be `lstat`ed or is not a
///   directory;
/// - [`ScanError::Walk`]: no worker thread could start, or one panicked.
///
/// A set `cancel` flag gives [`ScanOutcome::Cancelled`], never a partial
/// report. It is checked before each directory is taken, after the walk,
/// before each probe and before assembly.
pub fn scan(
    input: &ScanInput<'_>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanOutcome, ScanError> {
    let started = Instant::now();
    scan_with_clock(
        input,
        FileFloors::SCAN,
        cancel,
        &mut || millis(started.elapsed()),
        progress,
    )
}

/// [`scan`] with the engine's clock and the file passes' thresholds passed
/// in: `clock` gives milliseconds since the Scan started, and only the
/// progress throttle reads it, so a test can drive it; `files` bounds both
/// the walk's file candidates and the passes, so a test can list small files.
/// [`scan`] gives [`FileFloors::SCAN`], the passes' own constants. Its
/// [`FileFloors::uid`] is always replaced by the owner of `input.home`.
fn scan_with_clock(
    input: &ScanInput<'_>,
    files: FileFloors,
    cancel: &AtomicBool,
    clock: &mut dyn FnMut() -> u64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanOutcome, ScanError> {
    scan_with(input, files, &LibvirtHost::SYSTEM, cancel, clock, progress)
}

/// Where libvirt keeps its images outside home, and how its volumes are
/// listed: a parameter so a test can use a fixture and a fake `virsh`.
struct LibvirtHost {
    /// The system's images directory.
    system_dir: &'static str,
    /// The command listing the session pool's volumes.
    vol_list: &'static [&'static str],
}

impl LibvirtHost {
    /// The real machine's.
    const SYSTEM: Self = Self {
        system_dir: libvirt::SYSTEM_DIR,
        vol_list: libvirt::VOL_LIST_ARGV,
    };
}

/// [`scan_with_clock`] with libvirt's system side passed in too.
fn scan_with(
    input: &ScanInput<'_>,
    files: FileFloors,
    libvirt_host: &LibvirtHost,
    cancel: &AtomicBool,
    clock: &mut dyn FnMut() -> u64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanOutcome, ScanError> {
    let started = Instant::now();
    let files = FileFloors {
        uid: fs::symlink_metadata(input.home).ok().map(|m| m.uid()),
        ..files
    };
    let excluded = &input.settings.excluded_paths;
    let roots = input
        .roots
        .iter()
        .filter(|path| !is_excluded(path, excluded))
        .map(|path| root_unit(path, input))
        .collect::<Result<Vec<_>, _>>()?;
    let exclude: BTreeSet<PathBuf> = excluded.iter().cloned().collect();

    let cache = input.home.join(".cache");
    let next_item = AtomicUsize::new(0);
    let next_entry = AtomicUsize::new(0);
    // Each libvirt images directory's files go to its own pass, or to none.
    let (image_dirs, withheld): (Vec<_>, Vec<_>) = [
        (libvirt::SESSION_ID, libvirt::session_dir(input.home)),
        (libvirt::SYSTEM_ID, PathBuf::from(libvirt_host.system_dir)),
    ]
    .into_iter()
    .partition(|(id, _)| input.settings.detector_enabled(id));
    let [image_dirs, withheld] =
        [image_dirs, withheld].map(|dirs| dirs.into_iter().map(|(_, dir)| dir).collect::<Vec<_>>());
    let visit = |dir: &Dir<'_>| visit_dir(dir, input, &cache, &withheld, &next_item, &next_entry);
    let wanted = Wanted::for_scan(input.registry).with_versions_under(input.home);
    let options = WalkOptions {
        threads: input.threads,
        cancel: Some(cancel),
        skip: &input.skip,
        exclude: &exclude,
        wanted: &wanted,
        files,
        file_dirs: &image_dirs,
    };
    let mut items = BTreeMap::new();
    let mut entries = BTreeMap::new();
    let mut denied = Vec::new();
    let mut worktrees = BTreeMap::new();
    let mut pins = PinIndex::default();
    let mut throttle = ProgressThrottle::new();
    let (found_tx, found_rx) = mpsc::channel::<FoundSoFar>();
    // Ends the early pass: set once the walk is over, or as soon as the
    // coordinator sees the Scan's cancel flag.
    let early_stop = AtomicBool::new(false);
    let walked = thread::scope(|scope| {
        let early = if input.early_findings {
            let stop = &early_stop;
            thread::Builder::new()
                .name("leteo-scan-early".to_owned())
                .spawn_scoped(scope, move || {
                    early_findings(input, stop, &mut |found| {
                        // The receiver outlives this thread; a failed send
                        // only loses a display figure.
                        let _ = found_tx.send(found);
                    });
                })
                // Without the thread the Scan only loses its early figures.
                .inspect_err(|e| eprintln!("[leteo] no early findings: {e}"))
                .ok()
        } else {
            drop(found_tx);
            None
        };
        let walked = walk(roots, &options, visit, |listed| {
            if cancel.load(Ordering::Relaxed) {
                early_stop.store(true, Ordering::Relaxed);
            }
            let now = clock();
            if throttle.should_emit(now) {
                progress(ScanProgress {
                    files: listed.totals.files,
                    bytes: listed.totals.bytes,
                    current_path: listed.path.to_string_lossy().into_owned(),
                    elapsed_ms: now,
                    used_bytes: input.volume.used_bytes,
                    // Only on an emission, so the throttle bounds them too.
                    found: found_rx.try_iter().collect(),
                });
            }
            let Some(reported) = listed.report else {
                return;
            };
            pins.insert(listed.path, reported.pins);
            if let Some(project) = reported.worktree {
                worktrees.insert(listed.path.to_path_buf(), project);
            }
            match reported.found {
                Some(Found::Item(n, item)) => {
                    items.insert(n, *item);
                }
                Some(Found::CacheEntry(m, path)) => {
                    entries.insert(m, path);
                }
                Some(Found::Denied(path)) => denied.push(path),
                None => {}
            }
        });
        // The walk's own figures supersede the early ones from here on.
        early_stop.store(true, Ordering::Relaxed);
        if let Some(handle) = early {
            // A panic there loses only display figures; the Scan goes on.
            if handle.join().is_err() {
                eprintln!("[leteo] the early findings pass panicked");
            }
        }
        walked
    });
    let walked = match walked {
        Ok(walked) => walked,
        Err(_) if cancel.load(Ordering::Relaxed) => return Ok(ScanOutcome::Cancelled),
        Err(e) => return Err(ScanError::Walk(e)),
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(ScanOutcome::Cancelled);
    }
    let size_of = |owner| walked.sizes.get(&owner).copied().unwrap_or(0);
    let complete = |owner| !walked.incomplete.contains(&owner);
    // The paths that hold a non-empty read-only folder, for the warning.
    let mut read_only = BTreeSet::new();

    let mut found: BTreeMap<&'static str, Findings> = BTreeMap::new();
    let mut claimed = Vec::with_capacity(items.len());
    for (n, mut item) in items {
        item.size_bytes = size_of(Owner::Item(n));
        if walked.read_only.contains(&Owner::Item(n)) {
            read_only.insert(item.path.clone());
        }
        claimed.push(item.clone());
        let findings = found.entry(item.detector).or_default();
        findings.items.push((item, complete(Owner::Item(n))));
    }

    let mut incomplete_entries = Vec::new();
    let cache_entries: Vec<CacheEntry> = entries
        .into_iter()
        .map(|(m, path)| {
            if !complete(Owner::CacheEntry(m)) {
                incomplete_entries.push(path.clone());
            }
            if walked.read_only.contains(&Owner::CacheEntry(m)) {
                read_only.insert(path.clone());
            }
            CacheEntry {
                size_bytes: size_of(Owner::CacheEntry(m)),
                path,
            }
        })
        .collect();
    let cache_items = remainder_items(input.home, &cache_entries, &incomplete_entries, &claimed);

    let enabled = |id| input.settings.detector_enabled(id);
    let mut vm_image_items =
        vm_image::images_over(input.home, &walked.images, &claimed, files.image);
    claimed.extend(vm_image_items.iter().cloned());
    if !enabled(vm_image::ID) {
        vm_image_items.clear();
    }
    let large_file_items = if enabled(large_file::ID) {
        let candidates = [walked.large_files.as_slice(), &walked.images].concat();
        large_file::largest_with(input.home, &candidates, &claimed, files.large, files.cap)
    } else {
        Vec::new()
    };

    let Ok(agent_worktrees) =
        agent_worktree_items(input, &worktrees, &wanted, cancel, &mut read_only)
    else {
        return Ok(ScanOutcome::Cancelled);
    };

    let Ok((libvirt_session, libvirt_system)) = libvirt_passes(
        input,
        libvirt_host,
        &walked.dir_files,
        &claimed,
        &denied,
        cancel,
    ) else {
        // Only a cancel ends the listing without a result.
        return Ok(ScanOutcome::Cancelled);
    };

    for detector in input.registry {
        if !matches!(detector.signature, Signature::Probe { .. })
            || !input.settings.detector_enabled(detector.id)
        {
            continue;
        }
        let findings = found.entry(detector.id).or_default();
        if run_probe(detector, input, cancel, findings).is_err() {
            return Ok(ScanOutcome::Cancelled);
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Ok(ScanOutcome::Cancelled);
    }
    let mut report = report(ReportInput {
        volume: input.volume.clone(),
        registry: input.registry,
        found,
        cache_items,
        vm_image_items,
        large_file_items,
        libvirt_session,
        libvirt_system,
        agent_worktrees,
        denied,
        counted_bytes: walked.totals.bytes,
        duration_ms: millis(started.elapsed()),
        now: input.now,
        settings: input.settings,
        pins,
        toolchain_defaults: toolchain_defaults::read(input.home, excluded),
        home: input.home,
    });
    for category in &mut report.categories {
        core_scan::mark_read_only(&mut category.items, &read_only);
    }
    Ok(ScanOutcome::Completed {
        report: Box::new(report),
    })
}

/// What a rescan root was accepted as.
#[derive(Debug)]
enum Accepted {
    /// The named detector wins it: one Item, sized once the walk is done.
    Item(Box<Item>),
    /// No detector claims it and it sits directly inside `~/.cache`.
    CacheEntry(PathBuf),
}

/// Rescans the one Category `id` of the Scan that produced `last`, without
/// walking the whole Volume again (S10).
///
/// It starts from the directories the Category can claim:
///
/// - for a detector: the paths its Items occupied in `last`
///   ([`cache_remainder::occupied`]: a folded `python-pycache` Item's
///   `__pycache__` operands, not the repository root it sits at), and its
///   [`known_roots`](core_scan::known_roots), each pattern's `*` expanded by
///   listing the directory above it;
/// - for `cache-remainder`: every directory directly inside `home/.cache`.
///
/// A root is kept only if `lstat` finds a directory there, under one of
/// `input.roots` that is not excluded, on that root's device, outside every
/// `input.skip` path strictly inside that root, outside every one of
/// `input.settings.excluded_paths` (read for this rescan, not taken from the
/// Scan), and outside
/// every other Category's Item in `last`: the Scan never classifies inside a
/// claimed Item. The grouped `~/.cache` remainder Item occupies only the
/// entries it lists ([`cache_remainder::occupied`]), not `~/.cache` itself.
/// Each root is offered to the full registry less the detectors
/// `input.settings` disables, with its parent listed for evidence and the
/// project context the walk would reach it in, and is accepted only if
/// `id` still wins it; for `cache-remainder`, only if no enabled detector
/// claims it and the full registry would not give it to a disabled one. A
/// root inside another accepted one is dropped, so nothing is counted twice.
///
/// The accepted roots are then walked as the Scan walks a claimed Item: the
/// same counting rules, excluded paths left out, one `(dev, ino)` set across
/// them, throttled
/// `progress`. A detector's probe runs again. `cache-remainder` re-applies
/// the remainder rule with every other Item in `last` as claimed. The result
/// is assembled by [`category_result`](core_scan::category_result).
///
/// No pin file is read and the Scan's [`PinIndex`] is not rebuilt: the
/// result is one Category, and the stored report keeps the `pins` its walk
/// built. An installed toolchain is flagged unpinned again by
/// [`flag_rescanned`](core_scan::flag_rescanned), from those pins, `last`'s
/// denied paths and other managers' versions, and the managers' defaults read
/// now.
///
/// # Errors
///
/// - [`ScanError::UnknownCategory`]: `id` is neither a registry detector nor
///   `cache-remainder`. This includes `vm-image`, `large-file`,
///   `agent-worktree` and the libvirt passes: their files are found by the whole walk, so there are
///   no roots to walk again; a new Scan refreshes them;
/// - [`ScanError::CategoryDisabled`]: `input.settings` disables `id`;
/// - [`ScanError::CategoryNotInScan`]: `last` has no Category with `id`, as
///   when its detector was off at Scan time; checked before any walk;
/// - [`ScanError::Walk`]: no worker thread could start, or one panicked.
///
/// A set `cancel` flag gives [`RescanOutcome::Cancelled`]. It is checked
/// before each root is classified, before each directory is taken, after the
/// walk, before the probe and before assembly.
pub fn rescan(
    input: &ScanInput<'_>,
    last: &ScanReport,
    id: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<RescanOutcome, ScanError> {
    let started = Instant::now();
    rescan_with_clock(
        input,
        last,
        id,
        cancel,
        &mut || millis(started.elapsed()),
        progress,
    )
}

/// [`rescan`] with the progress throttle's clock passed in, as
/// [`scan_with_clock`] takes it.
fn rescan_with_clock(
    input: &ScanInput<'_>,
    last: &ScanReport,
    id: &str,
    cancel: &AtomicBool,
    clock: &mut dyn FnMut() -> u64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<RescanOutcome, ScanError> {
    let detector = detector_in(input.registry, id);
    if detector.is_none() && id != cache_remainder::ID {
        return Err(ScanError::UnknownCategory(id.to_owned()));
    }
    if !input.settings.detector_enabled(id) {
        return Err(ScanError::CategoryDisabled(id.to_owned()));
    }
    // Its detector was off at Scan time: there is no row to swap a result
    // into, so refuse now rather than after the walk.
    if !last.categories.iter().any(|c| c.id == id) {
        return Err(ScanError::CategoryNotInScan(id.to_owned()));
    }
    let wanted = Wanted::from_registry(input.registry).with_versions_under(input.home);
    let walk_roots: Vec<(&Path, u64)> = input
        .roots
        .iter()
        .filter_map(|root| {
            let meta = fs::symlink_metadata(root).ok()?;
            meta.is_dir().then_some((root.as_path(), meta.dev()))
        })
        .collect();
    let others: Vec<&Path> = last
        .categories
        .iter()
        .filter(|c| c.id != id)
        .flat_map(|c| &c.items)
        .flat_map(|i| cache_remainder::occupied(&i.item))
        .collect();

    let mut accepted: Vec<(PathBuf, Accepted)> = Vec::new();
    for path in rescan_roots(input, last, id, detector) {
        if cancel.load(Ordering::Relaxed) {
            return Ok(RescanOutcome::Cancelled);
        }
        let Some((walk_root, dev)) = walk_root_of(
            &path,
            &walk_roots,
            &input.skip,
            &input.settings.excluded_paths,
        ) else {
            continue;
        };
        if others.iter().any(|item| path.starts_with(item)) {
            continue;
        }
        if let Some(found) = accept(&path, walk_root, dev, id, input, &wanted) {
            accepted.push((path, found));
        }
    }
    // Ancestors sort before their descendants.
    accepted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut kept: Vec<(PathBuf, Accepted)> = Vec::with_capacity(accepted.len());
    for (path, found) in accepted {
        if !kept.iter().any(|(k, _)| path.starts_with(k)) {
            kept.push((path, found));
        }
    }

    let paths: Vec<&Path> = kept.iter().map(|(path, _)| path.as_path()).collect();
    let mut throttle = ProgressThrottle::new();
    let walked = size_whole(
        &paths,
        input,
        input.threads,
        cancel,
        &wanted,
        |listed: Listed<'_, ()>| {
            let now = clock();
            if throttle.should_emit(now) {
                progress(ScanProgress {
                    files: listed.totals.files,
                    bytes: listed.totals.bytes,
                    current_path: listed.path.to_string_lossy().into_owned(),
                    elapsed_ms: now,
                    used_bytes: input.volume.used_bytes,
                    found: Vec::new(),
                });
            }
        },
    );
    let walked = match walked {
        Ok(walked) => walked,
        Err(_) if cancel.load(Ordering::Relaxed) => return Ok(RescanOutcome::Cancelled),
        Err(e) => return Err(ScanError::Walk(e)),
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(RescanOutcome::Cancelled);
    }
    let size_of = |n| walked.sizes.get(&Owner::Item(n)).copied().unwrap_or(0);
    let complete = |n| !walked.incomplete.contains(&Owner::Item(n));

    let mut findings = Findings::default();
    let mut entries = Vec::new();
    let mut incomplete_entries = Vec::new();
    let mut read_only = BTreeSet::new();
    for (n, (_, found)) in kept.into_iter().enumerate() {
        if walked.read_only.contains(&Owner::Item(n)) {
            read_only.insert(match &found {
                Accepted::Item(item) => item.path.clone(),
                Accepted::CacheEntry(path) => path.clone(),
            });
        }
        match found {
            Accepted::Item(mut item) => {
                item.size_bytes = size_of(n);
                findings.items.push((*item, complete(n)));
            }
            Accepted::CacheEntry(path) => {
                if !complete(n) {
                    incomplete_entries.push(path.clone());
                }
                entries.push(CacheEntry {
                    size_bytes: size_of(n),
                    path,
                });
            }
        }
    }

    let (id, category, label) = match detector {
        Some(d) => {
            if run_probe(d, input, cancel, &mut findings).is_err() {
                return Ok(RescanOutcome::Cancelled);
            }
            let defaults = toolchain_defaults::read(input.home, &input.settings.excluded_paths);
            core_scan::flag_rescanned(&mut findings, d.id, last, &defaults, input.home);
            (d.id, d.category, d.label)
        }
        None => {
            let claimed: Vec<Item> = last
                .categories
                .iter()
                .filter(|c| c.id != cache_remainder::ID)
                .flat_map(|c| &c.items)
                .map(|i| i.item.clone())
                .collect();
            findings.items = remainder_items(input.home, &entries, &incomplete_entries, &claimed);
            (
                cache_remainder::ID,
                cache_remainder::CATEGORY,
                cache_remainder::LABEL,
            )
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(RescanOutcome::Cancelled);
    }
    let mut category =
        core_scan::category_result(id, category, label, findings, input.now, input.settings);
    core_scan::mark_read_only(&mut category.items, &read_only);
    Ok(RescanOutcome::Completed { category })
}

/// Walks each of `paths` whole, as the Scan sizes a claimed Item: the `n`th
/// path's bytes count towards [`Owner::Item`]`(n)`, nothing inside is offered
/// to the registry, and the walk keeps the Scan's rules: never off the
/// path's own device, never through a symlink, never into `input.skip` or an
/// excluded path, one `(dev, ino)` set across them all. A path gone since it
/// was chosen is simply not walked. `on_dir` is called after each directory
/// is listed, on the calling thread.
///
/// # Errors
///
/// Those of [`walk`]: no worker could start, one panicked, or `cancel` was
/// set.
fn size_whole(
    paths: &[&Path],
    input: &ScanInput<'_>,
    threads: NonZeroUsize,
    cancel: &AtomicBool,
    wanted: &Wanted,
    on_dir: impl FnMut(Listed<'_, ()>),
) -> io::Result<walker::Walked> {
    let mut units = Vec::with_capacity(paths.len());
    for (n, path) in paths.iter().enumerate() {
        // Gone since it was classified: it is simply not walked.
        let Ok(mut unit) = Unit::root(path.to_path_buf(), None, Arc::default()) else {
            continue;
        };
        // Owned by an Item from the start, so it is sized whole and nothing
        // inside it is offered to the visitor.
        unit.owner = Owner::Item(n);
        units.push(unit);
    }
    let exclude: BTreeSet<PathBuf> = input.settings.excluded_paths.iter().cloned().collect();
    let options = WalkOptions {
        threads,
        cancel: Some(cancel),
        skip: &input.skip,
        exclude: &exclude,
        wanted,
        // One Category at a time, never a file pass's.
        files: FileFloors::NONE,
        file_dirs: &[],
    };
    walk(units, &options, keep_owner, on_dir)
}

/// The most worker threads the early pass walks with, beside the Scan's own.
const EARLY_THREADS: usize = 2;

/// The emergency fast path: sizes each enabled detector's known locations
/// while the full walk runs, and hands each Category's total to `emit` as
/// soon as it is measured, so a full disk shows where its space went within
/// seconds.
///
/// The locations are the ones a rescan would start from, with nothing
/// subtracted (there is no last report here): each detector's
/// [`known_roots`](core_scan::known_roots), a pattern's `*`
/// expanded one level, and for `cache-remainder` every directory directly
/// inside `home/.cache`. Each must pass the rescan's checks
/// ([`walk_root_of`]: a directory under a walked root, on its device, with no
/// symlink on the way, outside `input.skip` and every excluded path) and be
/// won by its own Category ([`accept`]). A location inside another kept one
/// is dropped, so nothing is counted twice. Each Category's locations are
/// then sized by [`size_whole`], on at most [`EARLY_THREADS`] workers, in
/// registry order with `cache-remainder` after them; the remainder rule
/// treats every other early Item as claimed. Probe detectors run last, each
/// through [`run_probe`], since a probe may take seconds.
///
/// A Category that found nothing is not emitted. These figures are display
/// data: the completed Scan replaces them, and a Plan is never built from
/// them. A figure is only emitted whole: `stop` ends the pass between
/// directories or kills a running probe, and what was being measured is
/// dropped.
fn early_findings(input: &ScanInput<'_>, stop: &AtomicBool, emit: &mut dyn FnMut(FoundSoFar)) {
    let excluded = &input.settings.excluded_paths;
    let enabled = |id| input.settings.detector_enabled(id);
    let walk_roots: Vec<(&Path, u64)> = input
        .roots
        .iter()
        .filter_map(|root| {
            let meta = fs::symlink_metadata(root).ok()?;
            meta.is_dir().then_some((root.as_path(), meta.dev()))
        })
        .collect();
    let wanted = Wanted::from_registry(input.registry);

    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    for detector in input.registry.iter().filter(|d| enabled(d.id)) {
        let known = core_scan::known_roots(detector, input.home, input.host);
        let expanded = known.patterns.iter().flat_map(|p| expand_pattern(p));
        candidates.extend(
            known
                .exact
                .into_iter()
                .chain(expanded)
                .map(|p| (p, detector.id)),
        );
    }
    if enabled(cache_remainder::ID) {
        let entries = child_dirs(&input.home.join(".cache"));
        candidates.extend(entries.into_iter().map(|p| (p, cache_remainder::ID)));
    }
    candidates.retain(|(path, _)| !is_excluded(path, excluded));

    let mut accepted: Vec<(PathBuf, &'static str, Accepted)> = Vec::new();
    for (path, id) in candidates {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let Some((walk_root, dev)) = walk_root_of(&path, &walk_roots, &input.skip, excluded) else {
            continue;
        };
        if let Some(found) = accept(&path, walk_root, dev, id, input, &wanted) {
            accepted.push((path, id, found));
        }
    }
    // Ancestors sort before their descendants; an equal path is a duplicate.
    accepted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut kept: Vec<(PathBuf, &'static str, Accepted)> = Vec::with_capacity(accepted.len());
    for found in accepted {
        if !kept.iter().any(|(k, _, _)| found.0.starts_with(k)) {
            kept.push(found);
        }
    }

    let threads = NonZeroUsize::new(EARLY_THREADS).map_or(input.threads, |n| n.min(input.threads));
    let mut claimed: Vec<Item> = Vec::new();
    let mut probes: Vec<(&Detector, Findings)> = Vec::new();
    let mut entries: Vec<CacheEntry> = Vec::new();
    let mut incomplete_entries: Vec<PathBuf> = Vec::new();
    let ids = input
        .registry
        .iter()
        .map(|d| d.id)
        .chain([cache_remainder::ID]);
    for id in ids {
        let group: Vec<&(PathBuf, &'static str, Accepted)> =
            kept.iter().filter(|(_, owner, _)| *owner == id).collect();
        let detector = detector_in(input.registry, id);
        let probe = detector.filter(|d| matches!(d.signature, Signature::Probe { .. }));
        if group.is_empty() && probe.is_none() {
            continue;
        }
        let paths: Vec<&Path> = group.iter().map(|(path, _, _)| path.as_path()).collect();
        let Ok(walked) = size_whole(&paths, input, threads, stop, &wanted, |_| {}) else {
            return;
        };
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let mut findings = Findings::default();
        for (n, (_, _, found)) in group.into_iter().enumerate() {
            let size = walked.sizes.get(&Owner::Item(n)).copied().unwrap_or(0);
            let complete = !walked.incomplete.contains(&Owner::Item(n));
            match found {
                Accepted::Item(item) => {
                    let item = Item {
                        size_bytes: size,
                        ..Item::clone(item)
                    };
                    claimed.push(item.clone());
                    findings.items.push((item, complete));
                }
                Accepted::CacheEntry(path) => {
                    if !complete {
                        incomplete_entries.push(path.clone());
                    }
                    entries.push(CacheEntry {
                        size_bytes: size,
                        path: path.clone(),
                    });
                }
            }
        }
        match detector {
            Some(d) if probe.is_some() => probes.push((d, findings)),
            Some(d) => emit_found(d.id, d.category, d.label, findings, input, emit),
            None => {
                findings.items =
                    remainder_items(input.home, &entries, &incomplete_entries, &claimed);
                emit_found(
                    cache_remainder::ID,
                    cache_remainder::CATEGORY,
                    cache_remainder::LABEL,
                    findings,
                    input,
                    emit,
                );
            }
        }
    }
    for (detector, mut findings) in probes {
        if run_probe(detector, input, stop, &mut findings).is_err() {
            return;
        }
        emit_found(
            detector.id,
            detector.category,
            detector.label,
            findings,
            input,
            emit,
        );
    }
}

/// Assembles `findings` as the Scan would, and emits its early total unless
/// it found nothing.
fn emit_found(
    id: &'static str,
    category: leteo_core::domain::Category,
    label: &'static str,
    findings: Findings,
    input: &ScanInput<'_>,
    emit: &mut dyn FnMut(FoundSoFar),
) {
    let result =
        core_scan::category_result(id, category, label, findings, input.now, input.settings);
    if let Some(found) = FoundSoFar::of(&result) {
        emit(found);
    }
}

/// The visitor of a rescan's walk, which never runs: every root is owned by
/// an Item, and nothing inside an Item is offered to the visitor.
fn keep_owner(dir: &Dir<'_>) -> Visit<()> {
    Visit {
        decision: Decision::Descend {
            owner: dir.unit.owner,
            project: Arc::clone(&dir.unit.project),
            offers_files: true,
        },
        report: None,
    }
}

/// The directories a rescan of `id` may start from, before any other check:
/// see [`rescan`]. Those at or under one of `input.settings.excluded_paths`
/// are already dropped. `detector` is `id`'s detector, `None` for
/// `cache-remainder`.
///
/// A detector's Items are seeded by the paths they occupy, which is each
/// Item's own path except for a grouped Item. A folded `python-pycache` Item
/// sits at its repository root, which no detector wins, so seeding from that
/// path would give an empty Category; its `__pycache__` operands are each
/// won again, and [`category_result`](core_scan::category_result) folds them
/// back into one Item per repository.
fn rescan_roots(
    input: &ScanInput<'_>,
    last: &ScanReport,
    id: &str,
    detector: Option<&Detector>,
) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    if let Some(detector) = detector {
        if let Some(found) = last.categories.iter().find(|c| c.id == id) {
            paths.extend(
                found
                    .items
                    .iter()
                    .flat_map(|i| cache_remainder::occupied(&i.item))
                    .map(Path::to_path_buf),
            );
        }
        let known = core_scan::known_roots(detector, input.home, input.host);
        paths.extend(known.exact);
        for pattern in &known.patterns {
            paths.extend(expand_pattern(pattern));
        }
    } else {
        paths.extend(child_dirs(&input.home.join(".cache")));
    }
    paths.retain(|path| !is_excluded(path, &input.settings.excluded_paths));
    paths
}

/// The paths `pattern` names once its first `*` component is replaced by
/// each directory the directory above it holds. A pattern with a second `*`
/// gives nothing: it is expanded one level only.
fn expand_pattern(pattern: &Path) -> Vec<PathBuf> {
    let star = Path::new("*");
    let mut parts = pattern.iter();
    let above: PathBuf = parts.by_ref().take_while(|c| *c != star).collect();
    let below: PathBuf = parts.collect();
    if below.iter().any(|c| c == star) {
        return Vec::new();
    }
    child_dirs(&above)
        .into_iter()
        .map(|dir| dir.join(&below))
        .collect()
}

/// The directories directly inside `dir`, by the type its listing reports:
/// a symlink is not a directory. Empty when `dir` cannot be listed.
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

/// The walked root `path` lies under, with that root's device, when `lstat`
/// finds a directory at `path` on that device, no component between that
/// root and `path` is a symlink, and `path` is not at or below a skipped path
/// strictly inside that root. A rescan root is built by joining names, so
/// without the component check `~/.steam/steam/steamapps/...` would reach
/// the native library through the `~/.steam/steam` link, which the walk never
/// follows. A skipped path at or above the
/// root (`/`, the root itself, another Volume's mount above it) never
/// rejects: as in the walk, a root is never skipped itself (D77). A root at
/// or under one of `excluded` is not walked, so it is never the answer.
fn walk_root_of<'r>(
    path: &Path,
    walk_roots: &[(&'r Path, u64)],
    skip: &BTreeSet<PathBuf>,
    excluded: &[PathBuf],
) -> Option<(&'r Path, u64)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let (root, dev) = walk_roots
        .iter()
        .filter(|(root, _)| !is_excluded(root, excluded))
        .find(|(root, dev)| path.starts_with(root) && meta.dev() == *dev)
        .copied()?;
    let linked = path
        .ancestors()
        .skip(1)
        .take_while(|a| *a != root)
        .any(|a| !fs::symlink_metadata(a).is_ok_and(|m| m.is_dir()));
    if linked {
        return None;
    }
    let skipped = skip
        .iter()
        .any(|s| s != root && s.starts_with(root) && path.starts_with(s));
    (!skipped).then_some((root, dev))
}

/// What the registry makes of the rescan root `path`, below `walk_root` on
/// `dev`, if it belongs to the Category `id`.
fn accept(
    path: &Path,
    walk_root: &Path,
    dev: u64,
    id: &str,
    input: &ScanInput<'_>,
    wanted: &Wanted,
) -> Option<Accepted> {
    let (dir, error) = walker::evidence(path, dev, wanted)?;
    let parent = if path == walk_root {
        None
    } else {
        path.parent()
            .and_then(|p| walker::evidence(p, dev, wanted))
            .map(|(evidence, _)| evidence)
    };
    let grandparent = match path.parent() {
        Some(p) if parent.is_some() && p != walk_root => p
            .parent()
            .and_then(|g| walker::evidence(g, dev, wanted))
            .map(|(evidence, _)| evidence),
        _ => None,
    };
    let project = project_at(walk_root, dev, &dir, parent.as_ref(), input);
    let candidate = Candidate {
        dir: &dir,
        parent: parent.as_ref(),
        grandparent: grandparent.as_ref(),
        project: &project,
        home: input.home,
        host: input.host,
    };
    let disabled = &input.settings.disabled_detectors;
    match visit_enabled(input.registry, disabled, candidate) {
        CoreVisit::Claimed(claim) if claim.detector.id == id => {
            Some(Accepted::Item(Box::new(claim.item(0))))
        }
        // An unreadable entry is denied by the Scan, not grouped.
        CoreVisit::Descend
            if id == cache_remainder::ID
                && error.is_none()
                && path.parent() == Some(input.home.join(".cache").as_path())
                && !claimed_by_disabled(input.registry, disabled, candidate) =>
        {
            Some(Accepted::CacheEntry(path.to_path_buf()))
        }
        CoreVisit::Claimed(_) | CoreVisit::Descend => None,
    }
}

/// The project context `dir` is classified in, as the Scan's walk reaches
/// it from `walk_root`: the root's own context, then what each directory
/// from `walk_root` down to `dir` itself gives through [`child_context`]. A
/// directory above `parent` is told only by an `lstat` of each of the
/// [`CONTEXT_MARKERS`].
fn project_at(
    walk_root: &Path,
    dev: u64,
    dir: &DirEvidence,
    parent: Option<&DirEvidence>,
    input: &ScanInput<'_>,
) -> ProjectContext {
    let mut project = ProjectContext {
        under_agent_checkout: input.settings.is_agent_checkout(walk_root, input.home),
        ..ProjectContext::default()
    };
    let mut step = |evidence: &DirEvidence| {
        if let Some(context) = child_context(&project, evidence, input.settings, input.home) {
            project = context;
        }
    };
    if let Some(parent) = parent {
        let above: Vec<&Path> = parent
            .path
            .ancestors()
            .skip(1)
            .take_while(|a| a.starts_with(walk_root))
            .collect();
        for ancestor in above.into_iter().rev() {
            step(&marker_evidence(ancestor, dev));
        }
        step(parent);
    }
    step(dir);
    project
}

/// Evidence of `dir` holding only those of the [`CONTEXT_MARKERS`] it has on
/// `dev`: all [`child_context`] reads from a directory's listing.
fn marker_evidence(dir: &Path, dev: u64) -> DirEvidence {
    let entries = CONTEXT_MARKERS
        .into_iter()
        .filter_map(|name| {
            let meta = fs::symlink_metadata(dir.join(name)).ok()?;
            (meta.dev() == dev).then(|| Entry {
                name: name.to_owned(),
                kind: entry_kind(&meta),
            })
        })
        .collect();
    DirEvidence {
        path: dir.to_path_buf(),
        dev,
        entries,
        ..DirEvidence::default()
    }
}

/// The probe was stopped by the cancel flag.
#[derive(Debug)]
struct Cancelled;

/// Runs `detector`'s command if it is a `Signature::Probe` that
/// [`probe_runs`](core_scan::probe_runs) on this walk, and replaces `findings`
/// with what its `read` makes of the outcome and of the Items the walk claimed
/// for it (S5). This only routes: what an outcome means is the detector's to
/// decide, and whether it runs is `leteo_core`'s (D105). Anything else is left
/// as it is.
///
/// What `read` gives is then cut to the user's excluded paths: an Item at or
/// under one is dropped. A reading carries no path; it measures the tree the
/// probe [`claims`](Signature::Probe::claims), so the readings are dropped
/// when that path is excluded.
///
/// # Errors
///
/// [`Cancelled`] when `cancel` is set before or while the command runs.
fn run_probe(
    detector: &Detector,
    input: &ScanInput<'_>,
    cancel: &AtomicBool,
    findings: &mut Findings,
) -> Result<(), Cancelled> {
    let Signature::Probe { argv, read, .. } = detector.signature else {
        return Ok(());
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(Cancelled);
    }
    if !core_scan::probe_runs(detector, &findings.items) {
        return Ok(());
    }
    let walked = mem::take(&mut findings.items);
    *findings = with_probe(argv, input, cancel, |run| read(run, walked, input.host))?;
    let excluded = &input.settings.excluded_paths;
    findings
        .items
        .retain(|(item, _)| !is_excluded(&item.path, excluded));
    let claimed = core_scan::known_roots(detector, input.home, input.host).exact;
    if claimed.iter().any(|path| is_excluded(path, excluded)) {
        findings.readings.clear();
    }
    Ok(())
}

/// Runs `argv`, with no shell and for at most `input.probe_timeout`, and
/// gives `read` what came of it.
///
/// # Errors
///
/// [`Cancelled`] when `cancel` is set while the command runs.
fn with_probe<T>(
    argv: &'static [&'static str],
    input: &ScanInput<'_>,
    cancel: &AtomicBool,
    read: impl FnOnce(ProbeRun<'_>) -> T,
) -> Result<T, Cancelled> {
    let outcome = probe::run(argv, input.probe_timeout, cancel);
    let message = outcome.as_ref().err().map(ToString::to_string);
    let message = message.as_deref().unwrap_or_default();
    let run = match &outcome {
        Ok(stdout) => ProbeRun::Printed { stdout },
        Err(ProbeError::Tool(ToolError::Cancelled { .. })) => return Err(Cancelled),
        Err(ProbeError::Tool(ToolError::Failed { stderr, .. })) => ProbeRun::Exited {
            stderr: stderr.trim(),
            message,
        },
        Err(ProbeError::Tool(ToolError::Spawn { source, .. }))
            if source.kind() == io::ErrorKind::NotFound =>
        {
            ProbeRun::NotInstalled
        }
        Err(_) => ProbeRun::Failed { message },
    };
    Ok(read(run))
}

/// What the two libvirt passes, session then system, make of the `files` the
/// walk kept from their images directories, less those the settings disable.
///
/// The session's volumes are listed by `host.vol_list` only when the walk
/// found a file in its images directory, so on the scanned Volume and outside
/// every excluded path. A listing that fails never fails the Scan: it is the
/// Category's error, and no image is then offered. A system images directory
/// the walk could not read, as it is for most users, denies that Category.
///
/// # Errors
///
/// [`Cancelled`] when `cancel` is set before or while the volumes are listed.
fn libvirt_passes(
    input: &ScanInput<'_>,
    host: &LibvirtHost,
    files: &[FileEntry],
    claimed: &[Item],
    denied: &[DeniedPath],
    cancel: &AtomicBool,
) -> Result<(Findings, Findings), Cancelled> {
    let mut session = Findings::default();
    let session_dir = libvirt::session_dir(input.home);
    let holds_images = files.iter().any(|f| f.path.parent() == Some(&session_dir));
    if holds_images && input.settings.detector_enabled(libvirt::SESSION_ID) {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        session = with_probe(host.vol_list, input, cancel, |run| {
            libvirt::session(input.home, files, claimed, run)
        })?;
    }
    let mut system = Findings::default();
    if input.settings.detector_enabled(libvirt::SYSTEM_ID) {
        let dir = Path::new(host.system_dir);
        system = libvirt::system_in(dir, files, claimed);
        let unread = denied.iter().find(|d| Path::new(&d.path) == dir);
        system.denied = system.denied.or(unread.map(|d| d.reason));
    }
    Ok((session, system))
}

/// The Item of each agent worktree in `worktrees`, by its root, with whether
/// its size is complete (D315). Git is asked what each holds; without git, or
/// when it cannot say, the Item is listed but cannot be selected. Each is
/// then walked again on its own and sized whole, since the Scan's walk gave
/// the build output inside it to other Items. One that holds a non-empty
/// read-only folder is added to `read_only`.
///
/// # Errors
///
/// [`Cancelled`] when `cancel` is set, or when a second walk fails.
fn agent_worktree_items(
    input: &ScanInput<'_>,
    worktrees: &BTreeMap<PathBuf, Arc<ProjectContext>>,
    wanted: &Wanted,
    cancel: &AtomicBool,
    read_only: &mut BTreeSet<PathBuf>,
) -> Result<Vec<(Item, bool)>, Cancelled> {
    let has_git = is_executable(Path::new(worktrees::GIT));
    let mut items = Vec::with_capacity(worktrees.len());
    for (path, project) in worktrees {
        let Some(main) = project.worktree_of.as_deref() else {
            continue;
        };
        let (shown, blocked) = if has_git {
            worktrees::inspect(path, main, input.probe_timeout, Some(cancel))
                .map_err(|_| Cancelled)?
        } else {
            let (shown, _) = agent_worktree::judge(path, path, main, None);
            (shown, Some(agent_worktree::NO_GIT))
        };
        let walked = size_whole(&[path], input, input.threads, cancel, wanted, |_| {})
            .map_err(|_| Cancelled)?;
        let owner = Owner::Item(0);
        let size = walked.sizes.get(&owner).copied().unwrap_or(0);
        if walked.read_only.contains(&owner) {
            read_only.insert(path.clone());
        }
        let item = agent_worktree::item(path, project, shown, blocked, size);
        items.push((item, !walked.incomplete.contains(&owner)));
    }
    Ok(items)
}

/// The `~/.cache` remainder's Items from the measured `entries`, given the
/// `claimed` Items, with whether each size is complete. `incomplete` lists
/// the entries something inside could not be read in.
fn remainder_items(
    home: &Path,
    entries: &[CacheEntry],
    incomplete: &[PathBuf],
    claimed: &[Item],
) -> Vec<(Item, bool)> {
    cache_remainder::remainder(home, entries, claimed)
        .into_iter()
        .map(|item| {
            // The grouped Item sits at `~/.cache` itself, so any unreadable
            // entry marks it incomplete: a lower bound is never shown as exact.
            let complete = !incomplete.iter().any(|p| p.starts_with(&item.path));
            (item, complete)
        })
        .collect()
}

fn millis(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

/// The walk's starting unit for one root: `lstat`ed, and a directory.
fn root_unit(path: &Path, input: &ScanInput<'_>) -> Result<Unit, ScanError> {
    let unreadable = |source| ScanError::RootUnreadable {
        path: path.to_path_buf(),
        source,
    };
    let meta = fs::symlink_metadata(path).map_err(unreadable)?;
    if !meta.is_dir() {
        return Err(unreadable(io::Error::new(
            io::ErrorKind::NotADirectory,
            "not a directory",
        )));
    }
    let project = ProjectContext {
        under_agent_checkout: input.settings.is_agent_checkout(path, input.home),
        ..ProjectContext::default()
    };
    Unit::root(path.to_path_buf(), None, Arc::new(project)).map_err(unreadable)
}

/// The engine's answer for one directory outside any claimed Item: what the
/// registry, less the detectors `input.settings` disables, makes of it, and
/// what the coordinator should record. Its pins are
/// recorded only when it is not claimed and [`indexes_pins_at`] keeps them
/// (D123); they never change what the walk decides. A directory in `withheld`,
/// a disabled file pass's own, offers no file in its subtree to any other.
fn visit_dir(
    dir: &Dir<'_>,
    input: &ScanInput<'_>,
    cache: &Path,
    withheld: &[PathBuf],
    next_item: &AtomicUsize,
    next_entry: &AtomicUsize,
) -> Visit<Reported> {
    let unit = dir.unit;
    let project = child_context(&unit.project, dir.evidence, input.settings, input.home)
        .map_or_else(|| Arc::clone(&unit.project), Arc::new);
    let candidate = Candidate {
        dir: dir.evidence,
        parent: unit.parent.as_deref(),
        grandparent: unit.grandparent.as_deref(),
        project: &project,
        home: input.home,
        host: input.host,
    };
    let disabled = &input.settings.disabled_detectors;
    if let CoreVisit::Claimed(claim) = visit_enabled(input.registry, disabled, candidate) {
        let n = next_item.fetch_add(1, Ordering::Relaxed);
        // Sized once the walk has counted the subtree; nothing else in the
        // Item depends on the size.
        return Visit {
            decision: Decision::Size(n),
            report: Reported::of(
                Some(Found::Item(n, Box::new(claim.item(0)))),
                Vec::new(),
                None,
            ),
        };
    }
    let cache_entry = unit.owner == Owner::Unclaimed && unit.path.parent() == Some(cache);
    // Asked only when something is disabled and the answer matters, so a
    // Scan with nothing disabled pays no extra classify.
    let by_disabled = !disabled.is_empty()
        && (unit.offers_files || cache_entry)
        && claimed_by_disabled(input.registry, disabled, candidate);
    // A directory a disabled detector would claim keeps its bytes unclaimed
    // (D197), but offers nothing in its subtree to the file passes.
    let mut offers_files = !by_disabled && !withheld.contains(&unit.path);
    let (owner, report) = if let Some(error) = dir.error {
        (unit.owner, Some(Found::Denied(denied(&unit.path, error))))
    } else if cache_entry && input.settings.detector_enabled(cache_remainder::ID) && !by_disabled {
        let m = next_entry.fetch_add(1, Ordering::Relaxed);
        let entry = Found::CacheEntry(m, unit.path.clone());
        (Owner::CacheEntry(m), Some(entry))
    } else {
        // Nor does a `~/.cache` entry the remainder does not size.
        offers_files &= !cache_entry;
        (unit.owner, None)
    };
    let pins = if indexes_pins_at(&unit.path, input.home) {
        pins_of(dir.evidence)
    } else {
        Vec::new()
    };
    let worktree = (dir.error.is_none()
        && input.settings.detector_enabled(agent_worktree::ID)
        && agent_worktree::is_agent_worktree(&unit.path, &project, input.home))
    .then(|| Arc::clone(&project));
    Visit {
        decision: Decision::Descend {
            owner,
            project,
            offers_files,
        },
        report: Reported::of(report, pins, worktree),
    }
}

/// A directory that could not be listed, with its owner and permission bits
/// when an `lstat` still tells them.
fn denied(path: &Path, error: &io::Error) -> DeniedPath {
    let reason = if error.kind() == io::ErrorKind::PermissionDenied {
        DeniedReason::PermissionDenied
    } else {
        DeniedReason::Unreadable
    };
    let meta = fs::symlink_metadata(path).ok();
    DeniedPath {
        path: path.to_string_lossy().into_owned(),
        reason,
        uid: meta.as_ref().map(MetadataExt::uid),
        mode: meta.as_ref().map(|m| m.mode() & 0o7777),
    }
}
