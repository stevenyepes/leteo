//! The Run engine's I/O. A Plan is never taken from the webview: it is
//! rebuilt from the Scan the user reviewed, for the paths they selected
//! and the moves they asked for.
//!
//! - [`plan_for_selection`]: the stored Scan's [`ScanResult`] and the Plan
//!   of the selected and moved Items in it.
//! - [`preflight_selection`]: that Plan checked against the reviewed
//!   fingerprint, and each of its Steps preflighted. Nothing runs.
//! - [`start`]: that Plan checked the same way, refused whole if any Step's
//!   path is protected, then run Step by Step.
//! - [`RunSession::stop`]: asks the running Run to stop; see [`StopHandle`].
//! - [`RunSession::answer_gate`]: answers the Gate the running Run waits
//!   on; see [`GateWait`].
//! - [`RunSession::begin_listing`]: holds the busy slot for a snapshot
//!   listing, so a Run, a Scan and a listing never overlap.

mod exec;
mod gate;
mod left_behind;
mod open_files;
mod preflight;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use leteo_core::detectors::cache_remainder;
use leteo_core::domain::{
    attribute_gap, held_open, may_be_compressed, moved_bytes, reconcile, settle_window, settled,
    snapshotted_bytes, touched_mounts, AgentWorktree, DfReading, Fingerprint, GapEvidence,
    GateDecision, MovePath, MoveRequest, OpenFdScan, ParseFingerprintError, Plan, PlanError,
    PreflightResult, PrivilegedOp, Protected, Reconciliation, RunEvent, RunRecord, RunReport,
    ScanResult, SelectionError, SettleReading, SettleWindow, Step, StepId, StepKind, StepPreflight,
    StepResult, Volume, SETTLE_POLL_SECS,
};

use self::exec::{execute, Gates, StopHandle};
use self::gate::GateWait;
pub(crate) use self::gate::{capture_gate, gate_command, helper_installed, Captured};
pub(crate) use self::preflight::read_mountinfo;
use self::preflight::{homes, preflight_live, preflight_paths, MountPoints, ProcCwds};
use super::scan::{
    lock, unix_now, Holder, LastScan, RunGuard as ScanGuard, ScanError, ScanSession,
    LISTING_HOLDS_SLOTS,
};
use super::{df, run_history};

/// Why a Plan could not be built or a Run could not start.
#[derive(Debug)]
pub enum RunError {
    /// Another Run holds the [`RunSession`]'s busy slot.
    Busy,
    /// A snapshot listing holds the busy slots until its polkit dialog is
    /// answered or dismissed.
    Listing,
    /// A Scan or rescan holds the [`ScanSession`]'s busy slot.
    ScanRunning,
    /// No Scan has completed in this session, so there is nothing to plan.
    NoScan,
    /// A selected path names no one Item of the stored Scan.
    Selection(SelectionError),
    /// The reviewed fingerprint is not one.
    BadFingerprint(ParseFingerprintError),
    /// The Plan refused the selection.
    Plan(PlanError),
    /// A Step's path is protected, so the whole Run was refused before any
    /// Step started.
    Protected {
        /// The Step.
        step: StepId,
        /// The path as the Step names it.
        path: PathBuf,
        /// The path with symlinks resolved.
        #[allow(dead_code, reason = "kept for the Run UI; only tests read it so far")]
        resolved: PathBuf,
        /// Why it is protected.
        #[allow(dead_code, reason = "kept for the Run UI; only tests read it so far")]
        protected: Protected,
    },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("a Run is already running"),
            Self::Listing => f.write_str(LISTING_HOLDS_SLOTS),
            Self::ScanRunning => f.write_str("a Scan is running, so a Run cannot start"),
            Self::NoScan => f.write_str("no Scan has run yet"),
            Self::Selection(e) => e.fmt(f),
            Self::BadFingerprint(e) => e.fmt(f),
            Self::Plan(e) => e.fmt(f),
            Self::Protected { step, path, .. } => write!(
                f,
                "Step {} would remove the protected path {}, so the Run was refused",
                step.get(),
                path.display()
            ),
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // Shown as this error, so its source is this error's source.
            Self::Selection(e) => e.source(),
            Self::BadFingerprint(e) => e.source(),
            Self::Plan(e) => e.source(),
            Self::Busy
            | Self::Listing
            | Self::ScanRunning
            | Self::NoScan
            | Self::Protected { .. } => None,
        }
    }
}

/// The Plan that removes the Items at `selection` and moves those of
/// `moves` in the last Scan stored in `scans`, with the [`ScanResult`] it
/// was built from.
///
/// The Plan comes from that stored Scan only, never from a fresh one, so it
/// is the Plan the user reviewed as long as no rescan replaced a Category
/// since; its fingerprint tells the two apart.
///
/// # Errors
///
/// - [`RunError::NoScan`]: no Scan has completed in this session;
/// - [`RunError::Selection`]: a selected or moved path is not the path of
///   exactly one Item;
/// - [`RunError::Plan`]: [`Plan::from_selection`] refused the selection or
///   a move.
pub fn plan_for_selection(
    scans: &ScanSession,
    selection: &[PathBuf],
    moves: &[MovePath],
) -> Result<(ScanResult, Plan), RunError> {
    let scan = scans
        .read_last(LastScan::scan_result)
        .ok_or(RunError::NoScan)?;
    plan_of(scan, selection, moves)
}

/// The Plan that removes the Items at `selection` and moves those of
/// `moves` in `scan`, with `scan`; see [`plan_for_selection`].
fn plan_of(
    scan: ScanResult,
    selection: &[PathBuf],
    moves: &[MovePath],
) -> Result<(ScanResult, Plan), RunError> {
    let ids = scan.ids_of(selection).map_err(RunError::Selection)?;
    let moved: Vec<PathBuf> = moves.iter().map(|m| m.path.clone()).collect();
    let requests: Vec<MoveRequest> = scan
        .ids_of(&moved)
        .map_err(RunError::Selection)?
        .into_iter()
        .zip(moves)
        .map(|(item, m)| MoveRequest {
            item,
            target_dir: m.target_dir.clone(),
        })
        .collect();
    let plan = Plan::from_selection(&scan, &ids, &requests).map_err(RunError::Plan)?;
    Ok((scan, plan))
}

/// A Plan Step as the Run acts on it: what it runs and what its preflight
/// checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStep {
    /// The Step's id in its Plan.
    pub id: StepId,
    /// The exact argv shown to the user, program first; empty for a Gate
    /// and for a Move, whose argvs its [`moving`](Self::moving) holds.
    pub argv: Vec<String>,
    /// The argvs that run after [`argv`](Self::argv), in order, each only
    /// once the one before it ended done: a [`StepKind::UserCommands`]'s
    /// argvs after its first. Empty for any other Step.
    pub then: Vec<Vec<String>>,
    /// Whether the Step is a Gate.
    pub gated: bool,
    /// The operation a Gate asks the privileged helper to run; `Some`
    /// exactly when [`gated`](Self::gated).
    pub op: Option<PrivilegedOp>,
    /// The Steps that must end done before this one starts.
    pub depends_on: Vec<StepId>,
    /// The covered Items' paths.
    pub item_paths: Vec<PathBuf>,
    /// The paths the covered Items occupy, which the preflight judges
    /// protection and use by: each Item's own path, but a grouped Item's
    /// `rm` operands; see [`cache_remainder::occupied`].
    pub occupied_paths: Vec<PathBuf>,
    /// The trees the Step's argv removes; see [`Step::removed_operands`].
    pub removed_operands: Vec<PathBuf>,
    /// The projects the covered Items belong to; see [`Step::project_roots`].
    pub project_roots: Vec<PathBuf>,
    /// The covered Items' scanned size; what the Step deletes when it ends
    /// done.
    pub expected_bytes: u64,
    /// What a Move Step moves and where, which its preflight checks beside
    /// the source's own path checks; `None` for any other Step.
    pub moving: Option<RunMove>,
    /// The agent worktree the Step removes, as the user reviewed it, which
    /// its preflight asks git about again; `None` for any other Step.
    pub worktree: Option<AgentWorktree>,
}

/// The paths a Move Step acts on (D264, D265).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunMove {
    /// The moved file: the Item's path.
    pub source: PathBuf,
    /// Where it is copied to: the target folder joined with the source's
    /// file name. The target folder is its parent.
    pub destination: PathBuf,
    /// The exact argvs shown to the user, program first: copy, sync,
    /// verify and remove, in the order they run (D264).
    pub argvs: Vec<Vec<String>>,
}

impl RunStep {
    /// The Run's view of `step`, a Step of a Plan built from `scan`.
    ///
    /// An Item path `scan` has no Item at, by the Step's
    /// [`Step::item_ids`], occupies itself, so it is judged as any Item.
    pub fn of(step: &Step, scan: &ScanResult) -> Self {
        let (argv, then, op, moving) = match step.kind() {
            StepKind::UserCommand { argv } => (argv.clone(), Vec::new(), None, None),
            StepKind::UserCommands { argvs } => match argvs.split_first() {
                Some((first, rest)) => (first.clone(), rest.to_vec(), None, None),
                None => (Vec::new(), Vec::new(), None, None),
            },
            StepKind::Privileged { op } => (Vec::new(), Vec::new(), Some(op.clone()), None),
            StepKind::Move {
                source,
                destination,
                argvs,
            } => (
                Vec::new(),
                Vec::new(),
                None,
                Some(RunMove {
                    source: source.clone(),
                    destination: destination.clone(),
                    argvs: argvs.clone(),
                }),
            ),
        };
        Self {
            id: step.id(),
            argv,
            then,
            gated: step.needs_root(),
            op,
            depends_on: step.depends_on().to_vec(),
            item_paths: step.item_paths().to_vec(),
            occupied_paths: step
                .item_ids()
                .iter()
                .zip(step.item_paths())
                .flat_map(|(&id, path)| match scan.item(id) {
                    Some(item) if item.path == *path => cache_remainder::occupied(item)
                        .into_iter()
                        .map(Path::to_path_buf)
                        .collect(),
                    _ => vec![path.clone()],
                })
                .collect(),
            removed_operands: step.removed_operands(),
            project_roots: step.project_roots(),
            expected_bytes: step.expected_bytes(),
            moving,
            worktree: step
                .item_ids()
                .iter()
                .find_map(|&id| scan.item(id)?.agent_worktree.clone()),
        }
    }
}

/// What a preflight checks paths against. Taken from the stored Scan, never
/// from the process environment, so tests choose it; only Leteo's own pid
/// comes from the running process.
#[derive(Debug, Clone)]
pub struct PreflightContext {
    /// The user's home directory, as the Scan saw it.
    pub home: PathBuf,
    /// Every mount point the Scan knew of. A preflight pass adds those of
    /// the live mount table; see [`preflight::MountPoints`].
    pub mount_points: Vec<PathBuf>,
    /// Each Item path's device as the Scan recorded it.
    pub item_devs: BTreeMap<PathBuf, u64>,
    /// Leteo's own process id, never reported as holding a Step.
    pub own_pid: u32,
    /// The user's protected paths, as the Settings list them when the
    /// preflight is asked for, never as the Scan saw them.
    pub protected_paths: Vec<PathBuf>,
    /// Whether a Move Step's source and its target folder, each as lstat
    /// reads it now with the resolved folder that holds it, are on one
    /// filesystem by those and the live mount table; an error, such as an
    /// unreadable table, refuses the move. [`preflight::same_device`]
    /// outside tests, which cannot put a second filesystem under the temp
    /// dir.
    pub same_device: fn(
        preflight::OnDevice<'_>,
        preflight::OnDevice<'_>,
        &MountPoints,
    ) -> Result<bool, PreflightResult>,
    /// The bytes available now on the filesystem of a Move Step's target
    /// folder, `None` when they cannot be read; [`preflight::target_avail`],
    /// one `df` reading, outside tests, which cannot fill a filesystem.
    pub target_avail: fn(&Path) -> Option<u64>,
    /// The directory a Step's argv would clean if it ran now, for a tool
    /// whose clean command names none, with home; `None` for any other
    /// argv, and an error when the tool cannot say.
    /// [`preflight::cleaned_dir`] outside tests, which have no such tool.
    pub cleaned_dir: fn(&[String], &Path) -> Option<preflight::Cleans>,
}

impl PreflightContext {
    /// The context of `scan`, the [`ScanResult`] of `last`, with no
    /// protected paths: the public entry points set those.
    fn of(last: &LastScan, scan: &ScanResult) -> Self {
        Self {
            home: scan.home().to_path_buf(),
            mount_points: scan.mount_points().to_vec(),
            item_devs: last.item_devs.clone(),
            own_pid: std::process::id(),
            protected_paths: Vec::new(),
            same_device: preflight::same_device,
            target_avail: preflight::target_avail,
            cleaned_dir: preflight::cleaned_dir,
        }
    }
}

/// The preflight of every Step of the Plan that removes the Items at
/// `selection` and moves those of `moves` in the last Scan stored in
/// `scans`, in Plan order, with
/// `protected_paths` the user's protected paths as the Settings list them
/// now.
///
/// A dry run: it reads the disk, the live mount table, `/proc` and, for a
/// Gate, whether the helper is installed ([`gate::helper_installed`]), asks a
/// tool whose clean command names no path which directory it cleans
/// ([`preflight::cleaned_dir`]), and nothing else. It runs no Step and deletes nothing. The mount table and
/// `/proc` are each read once and every Step checked against that one
/// snapshot; see [`preflight_all`].
///
/// # Errors
///
/// Those of [`plan_for_selection`], and [`RunError::Plan`] with
/// [`PlanError::FingerprintMismatch`] when the rebuilt Plan is not the one
/// whose fingerprint is `reviewed`; then no Step is preflighted.
pub fn preflight_selection(
    scans: &ScanSession,
    selection: &[PathBuf],
    moves: &[MovePath],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
) -> Result<Vec<StepPreflight>, RunError> {
    preflight_selection_reading(
        scans,
        selection,
        moves,
        reviewed,
        protected_paths,
        &mut read_mountinfo,
        &mut helper_installed,
    )
}

/// [`preflight_selection`], reading the live mount table through
/// `read_mountinfo` and whether the helper is installed through
/// `helper_installed`.
fn preflight_selection_reading(
    scans: &ScanSession,
    selection: &[PathBuf],
    moves: &[MovePath],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    helper_installed: &mut dyn FnMut() -> bool,
) -> Result<Vec<StepPreflight>, RunError> {
    let (_, steps, ctx, _) = reviewed_plan(scans, selection, moves, reviewed, protected_paths)?;
    let mounts = MountPoints::read(&ctx, read_mountinfo);
    Ok(preflight_all(
        &steps,
        &ctx,
        &mounts,
        &ProcCwds::read(ctx.own_pid),
        helper_installed,
    ))
}

/// Runs the Plan that removes the Items at `selection` and moves those of
/// `moves` in the last Scan stored in `scans`, Step by Step, sending each Step's start and end to
/// `on_event`. `protected_paths` are the user's protected paths as the
/// Settings list them now; every preflight of the Run checks against them.
///
/// `run` holds the [`RunSession`]'s and the [`ScanSession`]'s busy slots,
/// taken by the caller before the Run is handed to another thread; both
/// are freed when the Run returns.
///
/// Nothing runs unless the rebuilt Plan's fingerprint is `reviewed`, and
/// then only once no Step's [`preflight_paths`] is protected. That
/// whole-Run check reads the live mount table once and no `/proc`: only a
/// protected path refuses a Run, and a Gate's paths are checked against
/// the user's protected paths alone, so a Gate refuses one only by those.
/// Each Step is preflighted in full again just before it starts, and each
/// Gate waits for the user's answer through [`RunSession::answer_gate`]; see
/// [`exec::execute`] for how each one ends.
///
/// The available and used bytes on each mount point of the scanned Volume
/// that any Step of the Plan touches, a Gate included, are read just before
/// the first Step and just after the last, through [`df::readings`], and the
/// clock once before the first reading, when the Run starts, and again at
/// each good after reading; the report's Reconciliation compares the
/// readings with the space deleted. A mount point no longer on the scanned
/// Volume is not read. A reading that fails or is not taken is `None` in
/// the report and never fails the Run.
///
/// On btrfs, which returns freed space only at its next transaction commit,
/// a Run that deleted something and has both readings then waits for the
/// Volume to settle before it publishes (D275): it re-reads every
/// [`SETTLE_POLL_SECS`] until two readings at least one commit interval in
/// agree, or the commit interval plus 10 s has passed, sending a
/// [`RunEvent::Settling`] with the interim numbers at the start and after
/// each re-read that does not end the wait. A Stop ends the wait within
/// about a second, with the last good reading. The Run holds its busy
/// slots throughout.
///
/// When the final readings leave space not yet returned, `/proc` is read
/// once, as the user and within a short budget, for files the Run deleted
/// that a process still holds open, and the Reconciliation names each cause
/// of the gap ([`attribute_gap`]).
///
/// Every finished Run, a stopped one included, is appended to the history
/// under `history_dir` through [`run_history::append`] before its busy
/// slots are freed. With no `history_dir` the Run is not recorded and
/// nothing is logged here, because the caller logs why; a line that cannot
/// be written is logged in one line. Either way the Run still returns its
/// report.
///
/// # Errors
///
/// Those of [`preflight_selection`], and [`RunError::Protected`] with the
/// Step, path and reason of the first Step whose preflight is
/// [`PreflightResult::Protected`]. On any error no Step started and no event
/// was sent.
#[allow(
    clippy::too_many_arguments,
    reason = "the selection and the moves are both what the user reviewed, so each is its own input"
)]
pub fn start(
    run: RunGuard,
    scans: &ScanSession,
    selection: &[PathBuf],
    moves: &[MovePath],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
    history_dir: Option<&Path>,
    on_event: &mut dyn FnMut(RunEvent),
) -> Result<RunReport, RunError> {
    let origin = Instant::now();
    start_reading(
        run,
        scans,
        selection,
        moves,
        reviewed,
        protected_paths,
        &mut df::readings,
        &mut unix_now,
        &mut read_mountinfo,
        &mut helper_installed,
        &mut gate_command,
        &mut |record| record_in(history_dir, record),
        Settle {
            elapsed: &mut || origin.elapsed(),
            sleep: &mut std::thread::sleep,
            open_files: &mut || open_files::read(std::process::id()),
            snapper_subvolumes: &mut || {
                super::snapper::subvolumes(Path::new(super::snapper::CONFIGS_DIR))
            },
        },
        on_event,
    )
}

/// What the settle wait goes through: a monotonic clock and a sleep, so
/// tests can drive the wait without really waiting.
struct Settle<'a> {
    /// The time since an arbitrary, fixed origin, from a monotonic clock:
    /// [`Instant::elapsed`] outside tests. Never the Unix clock.
    elapsed: &'a mut dyn FnMut() -> Duration,
    /// Sleeps for the given time: [`std::thread::sleep`] outside tests.
    sleep: &'a mut dyn FnMut(Duration),
    /// Reads the deleted files processes hold open, once the Run has
    /// settled and only when space is not yet returned:
    /// [`open_files::read`] outside tests.
    open_files: &'a mut dyn FnMut() -> OpenFdScan,
    /// Reads the subvolumes snapper's configs snapshot, under the same
    /// conditions as `open_files` and only when snapshots may pin:
    /// [`snapper::subvolumes`](super::snapper::subvolumes) outside tests.
    snapper_subvolumes: &'a mut dyn FnMut() -> Option<Vec<String>>,
}

/// The longest one sleep of the settle wait lasts, so a Stop ends the wait
/// within about this long.
const SETTLE_SLICE: Duration = Duration::from_secs(1);

/// Appends `record` to the history under `history_dir` through
/// [`run_history::append`]. With no `history_dir` nothing is written and
/// nothing is logged: the caller already logged why there is none.
fn record_in(history_dir: Option<&Path>, record: &RunRecord) -> io::Result<()> {
    match history_dir {
        Some(dir) => run_history::append(dir, record),
        None => Ok(()),
    }
}

/// [`start`], reading the available and used bytes on the mount targets it
/// is given through `read_df`, one reading per target in order, `None` for each it
/// cannot read; the time, in Unix seconds, through `now`: when the Run
/// starts, and at the after reading and each good re-reading of the settle
/// wait, the last of which is when its Reconciliation is measured and when
/// it ends; the settle wait's elapsed time and sleeps through `settle`, never
/// through `now`; and the live mount table through `read_mountinfo`, once for
/// the whole-Run check and once for each Step's own preflight; whether
/// the helper is installed through `helper_installed`, for each Gate in the
/// whole-Run check and again as each Gate waits; and the command an
/// authenticated Gate runs through `launch`. The finished
/// Run's [`RunRecord`] goes to `record` while the Run still holds its busy
/// slots; an error from it is logged in one line and never fails the Run.
///
/// The targets are the scanned Volume's mounts that own a covered Item path
/// or a removed operand of any Step, Gates included, or, when no Step
/// touches a mount, the Volume's first mount. They
/// are taken from the Plan once, so the before and after readings line up
/// target by target. Each reading passes only the targets still on the
/// scanned Volume to `read_df`; see [`read_on_volume`]. The settle wait
/// re-reads those same targets the same way, and never detects the Volume
/// again. A refused Run reads neither the available bytes nor the clock, and
/// records nothing.
#[allow(
    clippy::too_many_arguments,
    reason = "each reader is its own seam, so tests inject them one by one"
)]
fn start_reading(
    run: RunGuard,
    scans: &ScanSession,
    selection: &[PathBuf],
    moves: &[MovePath],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
    read_df: &mut dyn FnMut(&[String]) -> Vec<Option<DfReading>>,
    now: &mut dyn FnMut() -> i64,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    helper_installed: &mut dyn FnMut() -> bool,
    launch: &mut dyn FnMut() -> Command,
    record: &mut dyn FnMut(&RunRecord) -> io::Result<()>,
    mut settle: Settle<'_>,
    on_event: &mut dyn FnMut(RunEvent),
) -> Result<RunReport, RunError> {
    let (plan, steps, ctx, volume) =
        reviewed_plan(scans, selection, moves, reviewed, protected_paths)?;
    let homes = homes(&ctx.home);
    let mounts = MountPoints::read(&ctx, read_mountinfo);
    if let Some(refused) = steps.iter().find_map(|step| {
        match preflight_paths(step, &ctx, &homes, &mounts, helper_installed) {
            PreflightResult::Protected {
                path,
                resolved,
                protected,
            } => Some(RunError::Protected {
                step: step.id,
                path,
                resolved,
                protected,
            }),
            _ => None,
        }
    }) {
        return Err(refused);
    }
    let started_at = now();
    // Every Step can free space, Gates included, so each one's Item paths
    // and removed trees name the mounts df reads. When they touch none, the
    // Volume's first mount stands in: every mount of a Volume reports the
    // same avail, so it measures the same filesystem.
    let mut targets = touched_mounts(
        &volume,
        steps
            .iter()
            .flat_map(|step| step.item_paths.iter().chain(&step.removed_operands))
            .map(PathBuf::as_path),
    );
    if targets.is_empty() {
        targets.extend(volume.mounts.first().map(|mount| mount.target.clone()));
    }
    let devs: BTreeSet<u64> = ctx.item_devs.values().copied().collect();
    let df_before = read_on_volume(&targets, &devs, read_df);
    let mut gates = Gates {
        wait: run.gate(),
        helper_installed,
        launch,
    };
    let results = execute(
        &steps,
        &ctx,
        run.stop_handle(),
        &mut gates,
        read_mountinfo,
        &mut left_behind::measure,
        on_event,
    );
    let mut after = Reading {
        df: read_on_volume(&targets, &devs, read_df),
        measured_at: now(),
    };
    let deleted_bytes = results
        .iter()
        .fold(0u64, |sum, r| sum.saturating_add(r.deleted_bytes));
    // A Move's destination is never a df target: the Reconciliation measures
    // the source Volume, which a done Move frees like any removal (D267).
    let moved = moved_bytes(&plan, &results);
    let compressed = may_be_compressed(&volume, &targets);
    // Waits only when there is something to settle and a reading to compare
    // it with (D275).
    let window = settle_window(&volume, &targets)
        .filter(|_| deleted_bytes > 0 && has_reading(&df_before) && has_reading(&after.df));
    let stop = run.stop_handle();
    let may_still_be_settling = match window {
        None => false,
        Some(_) if stop.is_requested() => true,
        Some(window) => {
            let settle_by = after
                .measured_at
                .saturating_add(i64::try_from(window.deadline_secs).unwrap_or(i64::MAX));
            wait_to_settle(
                window,
                &mut after,
                stop,
                &mut settle,
                &mut || read_on_volume(&targets, &devs, read_df),
                now,
                &mut |reading| {
                    on_event(RunEvent::Settling {
                        reconciliation: reconcile(
                            deleted_bytes,
                            moved,
                            &df_before,
                            &reading.df,
                            reading.measured_at,
                            true,
                            compressed,
                        ),
                        settle_by,
                        commit_secs: window.commit_secs,
                        deadline_secs: window.deadline_secs,
                    });
                },
            )
        }
    };
    let measured_at = after.measured_at;
    let mut reconciliation = reconcile(
        deleted_bytes,
        moved,
        &df_before,
        &after.df,
        measured_at,
        may_still_be_settling,
        compressed,
    );
    let snapper_configured = scans
        .read_last(|last| last.report.snapper_configured)
        .unwrap_or(false);
    explain_gap(
        &mut reconciliation,
        &steps,
        &results,
        &volume,
        volume.fs_type == "btrfs" && snapper_configured,
        &mut settle,
    );
    let report = RunReport {
        steps: results,
        reconciliation,
    };
    let ended_at = measured_at;
    let id = run_history::run_id(started_at);
    // Recorded while the Run still holds its slots, so no other Run's line
    // can come between it and its report.
    // No Scan or listing can replace it while the Run holds the slots, so
    // this is what the Scan the Run was planned from reported.
    let snapper_configured = scans
        .read_last(|last| last.report.snapper_configured)
        .unwrap_or(false);
    if let Err(e) = record(&RunRecord::new(
        id,
        started_at,
        ended_at,
        &volume,
        &plan,
        &report,
        snapper_configured,
    )) {
        eprintln!("[leteo] run history not written: {e}");
    }
    drop(run);
    Ok(report)
}

/// Fills `reconciliation`'s [`Reconciliation::gap_causes`] when space is not
/// yet returned; otherwise leaves it, and reads nothing.
///
/// The paths the Run deleted are the Item paths and removed trees of each
/// Step in `steps` whose result in `results` deleted bytes, less `snapper:`
/// ids. `settle`'s `open_files` is read once, and only the files it finds
/// deleted under those paths count ([`held_open`]). Snapshots may pin the
/// space when `snapshots_may_pin`, a btrfs Volume with snapper configured,
/// and a deleted path is not a snapshot (D277); then `settle`'s
/// `snapper_subvolumes` is read once, and the bytes deleted from those of
/// `volume`'s mounts cap what they can pin ([`snapshotted_bytes`]).
fn explain_gap(
    reconciliation: &mut Reconciliation,
    steps: &[RunStep],
    results: &[StepResult],
    volume: &Volume,
    snapshots_may_pin: bool,
    settle: &mut Settle<'_>,
) {
    if !reconciliation
        .not_yet_returned_bytes
        .is_some_and(|bytes| bytes > 0)
    {
        return;
    }
    let by_step: Vec<(Vec<&Path>, u64)> = steps
        .iter()
        .filter_map(|step| {
            let bytes = results
                .iter()
                .find(|result| result.step == step.id)
                .map_or(0, |result| result.deleted_bytes);
            let paths: Vec<&Path> = step
                .item_paths
                .iter()
                .chain(&step.removed_operands)
                .map(PathBuf::as_path)
                .filter(|path| !path.starts_with("snapper:"))
                .collect();
            (bytes > 0 && !paths.is_empty()).then_some((paths, bytes))
        })
        .collect();
    let deleted: Vec<&Path> = by_step
        .iter()
        .flat_map(|(paths, _)| paths.iter().copied())
        .collect();
    let snapshots_may_pin = snapshots_may_pin && !deleted.is_empty();
    let snapshotted = if snapshots_may_pin {
        (settle.snapper_subvolumes)().map(|subvolumes| {
            let subvolumes: Vec<&Path> = subvolumes.iter().map(Path::new).collect();
            let mounts: Vec<&Path> = volume
                .mounts
                .iter()
                .map(|mount| Path::new(&mount.target))
                .collect();
            snapshotted_bytes(&subvolumes, &mounts, &by_step)
        })
    } else {
        None
    };
    let evidence = GapEvidence {
        open_files: Some(held_open(&(settle.open_files)(), &deleted)),
        snapshots_may_pin,
        snapshotted_bytes: snapshotted,
    };
    reconciliation.gap_causes = attribute_gap(reconciliation, &evidence);
}

/// One after reading: the `df` reading of each target and when, in Unix
/// seconds, they were read.
struct Reading {
    /// One reading per target, as [`read_on_volume`] returns them.
    df: Vec<Option<DfReading>>,
    /// When they were read, in Unix seconds.
    measured_at: i64,
}

/// Whether `readings` holds a reading for any target.
fn has_reading(readings: &[Option<DfReading>]) -> bool {
    readings.iter().any(Option::is_some)
}

/// Waits for btrfs to settle after a Run (D275) and returns whether a Stop
/// cut the wait short.
///
/// Elapsed time is counted on `settle`'s monotonic clock from the call,
/// which is when `after`, the first after reading, was taken. The wait
/// sends `after` to `interim`, then re-reads through `reread` every
/// [`SETTLE_POLL_SECS`], the last poll clamped so one reading is taken at
/// exactly `window.deadline_secs`, and feeds each to [`settled`]. A
/// re-reading with a value replaces `after`, its time read through `now`; a
/// failed one never does. Each re-reading that does not end the wait sends
/// `after` to `interim` again. It sleeps in slices of at most
/// [`SETTLE_SLICE`] and checks `stop` before each, so a Stop ends the wait
/// with the last good reading.
fn wait_to_settle(
    window: SettleWindow,
    after: &mut Reading,
    stop: &StopHandle,
    settle: &mut Settle<'_>,
    reread: &mut dyn FnMut() -> Vec<Option<DfReading>>,
    now: &mut dyn FnMut() -> i64,
    interim: &mut dyn FnMut(&Reading),
) -> bool {
    let origin = (settle.elapsed)();
    let mut previous = Some(SettleReading {
        elapsed_secs: 0,
        used: first_used(&after.df),
    });
    let mut poll = 0u64;
    interim(after);
    loop {
        poll = poll
            .saturating_add(SETTLE_POLL_SECS)
            .min(window.deadline_secs);
        let due = Duration::from_secs(poll);
        let elapsed = loop {
            if stop.is_requested() {
                return true;
            }
            let elapsed = (settle.elapsed)().saturating_sub(origin);
            if elapsed >= due {
                break elapsed;
            }
            (settle.sleep)((due - elapsed).min(SETTLE_SLICE));
        };
        let df = reread();
        let current = SettleReading {
            elapsed_secs: elapsed.as_secs(),
            used: first_used(&df),
        };
        if current.used.is_some() {
            *after = Reading {
                df,
                measured_at: now(),
            };
        }
        if settled(window, previous, current) {
            return false;
        }
        previous = Some(current);
        interim(after);
    }
}

/// The used bytes of the first reading in `readings`, as [`reconcile`]
/// measures gained from it.
fn first_used(readings: &[Option<DfReading>]) -> Option<u64> {
    readings
        .iter()
        .find_map(|reading| reading.map(|r| r.used_bytes))
}

/// The `df` reading of each of `targets`, in order, read through
/// `read_avail`.
///
/// A target is read only when its device, as [`fs::symlink_metadata`] reads
/// it now, is one of `devs`, the devices the Scan recorded for its Items. A
/// target unmounted since the Scan would otherwise have `df` measure the
/// filesystem beneath it. A target that fails the check, or cannot be
/// stat'ed, is `None` and never reaches `read_avail`; the others keep their
/// index. With none left, `read_avail` is not called.
fn read_on_volume<T>(
    targets: &[String],
    devs: &BTreeSet<u64>,
    read_avail: &mut dyn FnMut(&[String]) -> Vec<Option<T>>,
) -> Vec<Option<T>> {
    let on_volume: Vec<bool> = targets
        .iter()
        .map(|target| fs::symlink_metadata(target).is_ok_and(|meta| devs.contains(&meta.dev())))
        .collect();
    let checked: Vec<String> = targets
        .iter()
        .zip(&on_volume)
        .filter(|(_, on)| **on)
        .map(|(target, _)| target.clone())
        .collect();
    let mut read = if checked.is_empty() {
        Vec::new()
    } else {
        read_avail(&checked)
    }
    .into_iter();
    on_volume
        .into_iter()
        .map(|on| if on { read.next().flatten() } else { None })
        .collect()
}

/// The Plan for `selection` and `moves` in the last Scan stored in `scans`,
/// once its fingerprint is shown to be `reviewed`, so a move whose target
/// folder changed since the review is refused, with the Run's view of its
/// Steps, in Plan order, the context their preflights run in, holding
/// `protected_paths`, and the scanned Volume.
fn reviewed_plan(
    scans: &ScanSession,
    selection: &[PathBuf],
    moves: &[MovePath],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
) -> Result<(Plan, Vec<RunStep>, PreflightContext, Volume), RunError> {
    // One snapshot, so the recorded devices and the Volume are those of the
    // Scan planned.
    let (scan, ctx, volume) = scans
        .read_last(|last| {
            let scan = last.scan_result();
            let ctx = PreflightContext {
                protected_paths: protected_paths.to_vec(),
                ..PreflightContext::of(last, &scan)
            };
            (scan, ctx, last.volume.clone())
        })
        .ok_or(RunError::NoScan)?;
    let (scan, plan) = plan_of(scan, selection, moves)?;
    plan.check_fingerprint(reviewed).map_err(RunError::Plan)?;
    let steps = plan
        .steps()
        .iter()
        .map(|step| RunStep::of(step, &scan))
        .collect();
    Ok((plan, steps, ctx, volume))
}

/// The preflight of each of `steps`, in order: its
/// [`preflight_paths`] against `mounts`, then, once those pass, its
/// [`preflight_live`]: whether a process in `procs` holds it, whether its
/// tool still cleans the path shown and, for a Move, whether its source fits. Home is resolved once for the pass, and
/// every Step is checked against the one mount table snapshot `mounts` and
/// the one `/proc` snapshot `procs`. A Gate's preflight is whether
/// `helper_installed` says the helper is installed; see [`preflight_paths`].
fn preflight_all(
    steps: &[RunStep],
    ctx: &PreflightContext,
    mounts: &MountPoints,
    procs: &ProcCwds,
    helper_installed: &mut dyn FnMut() -> bool,
) -> Vec<StepPreflight> {
    let homes = homes(&ctx.home);
    steps
        .iter()
        .map(|step| {
            let result = match preflight_paths(step, ctx, &homes, mounts, helper_installed) {
                PreflightResult::Ok => preflight_live(step, ctx, mounts, procs),
                held => held,
            };
            StepPreflight {
                step: step.id,
                result,
            }
        })
        .collect()
}

/// The app's Run state: which Run or snapshot listing, if any, holds the
/// busy slot. A clone shares the slot, so a Run can own it on another
/// thread.
///
/// The slot is the Run's own: stopping a Run never cancels a Scan, and
/// cancelling a Scan never stops a Run. A Run also holds the
/// [`ScanSession`]'s slot, so a Run and a Scan never run at once; a
/// listing holds both, so it overlaps neither.
#[derive(Debug, Default, Clone)]
pub struct RunSession {
    /// The running Run's controls, or `None` when nothing runs.
    running: Arc<Mutex<Option<Arc<RunControl>>>>,
}

/// What the app reaches a running Run through: its stop handle and the
/// Gate it waits on. Each Run gets fresh ones.
#[derive(Debug, Default)]
struct RunControl {
    stop: StopHandle,
    gate: GateWait,
    /// Whether a snapshot listing holds the slot rather than a Run: it
    /// cannot be stopped and opens no Gate wait.
    listing: bool,
}

impl RunSession {
    /// Takes the busy slot for a new Run, with a fresh stop handle, and the
    /// busy slot of `scans` as [`Holder::Run`], so no Scan starts until the
    /// Run returns. Cancelling a Scan meanwhile returns `false` and does not
    /// stop the Run.
    ///
    /// # Errors
    ///
    /// - [`RunError::Listing`] while a snapshot listing holds the slot;
    /// - [`RunError::Busy`] while another Run holds it;
    /// - [`RunError::ScanRunning`] while a Scan or rescan holds the slot of
    ///   `scans`.
    ///
    /// Either way neither slot is taken.
    pub fn begin(&self, scans: &ScanSession) -> Result<RunGuard, RunError> {
        self.take(scans, RunControl::default())
    }

    /// Takes both busy slots as [`begin`](Self::begin) does, for a snapshot
    /// listing rather than a Run: while it holds them no Run, Scan or other
    /// listing starts, each refused with [`LISTING_HOLDS_SLOTS`];
    /// [`stop`](Self::stop) and [`ScanSession::cancel`] return `false`, and
    /// no Gate answer is accepted.
    ///
    /// # Errors
    ///
    /// Those of [`begin`](Self::begin).
    pub fn begin_listing(&self, scans: &ScanSession) -> Result<RunGuard, RunError> {
        self.take(
            scans,
            RunControl {
                listing: true,
                ..RunControl::default()
            },
        )
    }

    /// Takes the busy slot for `control`, and the busy slot of `scans`.
    fn take(&self, scans: &ScanSession, control: RunControl) -> Result<RunGuard, RunError> {
        let mut running = lock(&self.running);
        match running.as_ref() {
            Some(held) if held.listing => return Err(RunError::Listing),
            Some(_) => return Err(RunError::Busy),
            None => {}
        }
        let holder = if control.listing {
            Holder::Listing
        } else {
            Holder::Run
        };
        // `begin_held` fails only with `ScanError::Busy` or `Listing`.
        let scan = scans.begin_held(holder).map_err(|e| match e {
            ScanError::Listing => RunError::Listing,
            _ => RunError::ScanRunning,
        })?;
        let control = Arc::new(control);
        *running = Some(Arc::clone(&control));
        Ok(RunGuard {
            slot: Arc::clone(&self.running),
            control,
            _scan: scan,
        })
    }

    /// Asks the running Run to stop and returns `true`, or returns `false`
    /// when no Run is running, a snapshot listing included. Returns at once:
    /// the Run itself signals its running Step and ends the rest. A later
    /// Run is never affected: it gets a fresh handle.
    pub fn stop(&self) -> bool {
        match lock(&self.running).as_ref() {
            Some(control) if !control.listing => {
                control.stop.request();
                true
            }
            _ => false,
        }
    }

    /// Accepts `decision` for the Gate `step` and returns `true` only when
    /// a Run is running, no Stop is pending for it, it is waiting on exactly
    /// `step`, no answer was accepted for that wait yet, and `decision` is
    /// not Authenticate while the helper is not installed. Returns `false`
    /// otherwise, including once the Run has ended; an answer refused for a
    /// pending Stop leaves the wait untouched. Returns at once: the Run
    /// reads the answer.
    pub fn answer_gate(&self, step: StepId, decision: GateDecision) -> bool {
        let control = lock(&self.running).clone();
        control.is_some_and(|control| {
            !control.stop.is_requested() && control.gate.answer(step, decision)
        })
    }
}

/// One Run's hold on the [`RunSession`]'s and the [`ScanSession`]'s busy
/// slots. Dropping it frees both, so a Run that errors or panics releases
/// them too.
#[derive(Debug)]
pub struct RunGuard {
    slot: Arc<Mutex<Option<Arc<RunControl>>>>,
    control: Arc<RunControl>,
    /// Held only to keep Scans out; its cancel flag is never set.
    _scan: ScanGuard,
}

impl RunGuard {
    /// The handle [`RunSession::stop`] sets for this Run.
    pub fn stop_handle(&self) -> &StopHandle {
        &self.control.stop
    }

    /// The Gate wait [`RunSession::answer_gate`] answers for this Run.
    pub fn gate(&self) -> &GateWait {
        &self.control.gate
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut running = lock(&self.slot);
        if running
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(c, &self.control))
        {
            *running = None;
        }
    }
}
