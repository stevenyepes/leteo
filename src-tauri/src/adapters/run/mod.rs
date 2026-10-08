//! The Run engine's I/O. A Plan is never taken from the webview: it is
//! rebuilt from the Scan the user reviewed, for the paths they selected.
//!
//! - [`plan_for_selection`]: the stored Scan's [`ScanResult`] and the Plan
//!   of the selected Items in it.
//! - [`preflight_selection`]: that Plan checked against the reviewed
//!   fingerprint, and each of its Steps preflighted. Nothing runs.
//! - [`start`]: that Plan checked the same way, refused whole if any Step's
//!   path is protected, then run Step by Step.
//! - [`RunSession::stop`]: asks the running Run to stop; see [`StopHandle`].

mod exec;
mod preflight;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use leteo_core::domain::{
    Fingerprint, ParseFingerprintError, Plan, PlanError, PreflightResult, Protected, RunEvent,
    RunReport, ScanResult, SelectionError, Step, StepId, StepKind, StepPreflight, Volume,
};

use self::exec::{execute, StopHandle};
use self::preflight::{homes, in_use, preflight_paths, read_mountinfo, MountPoints, ProcCwds};
use super::scan::{lock, LastScan, RunGuard as ScanGuard, ScanSession};
use super::volumes;

/// Why a Plan could not be built or a Run could not start.
#[derive(Debug)]
pub enum RunError {
    /// Another Run holds the [`RunSession`]'s busy slot.
    Busy,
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
            Self::Busy | Self::ScanRunning | Self::NoScan | Self::Protected { .. } => None,
        }
    }
}

/// The Plan that removes the Items at `selection` in the last Scan stored in
/// `scans`, with the [`ScanResult`] it was built from.
///
/// The Plan comes from that stored Scan only, never from a fresh one, so it
/// is the Plan the user reviewed as long as no rescan replaced a Category
/// since; its fingerprint tells the two apart.
///
/// # Errors
///
/// - [`RunError::NoScan`]: no Scan has completed in this session;
/// - [`RunError::Selection`]: a path is not the path of exactly one Item;
/// - [`RunError::Plan`]: [`Plan::from_selection`] refused the selection.
pub fn plan_for_selection(
    scans: &ScanSession,
    selection: &[PathBuf],
) -> Result<(ScanResult, Plan), RunError> {
    let scan = scans
        .read_last(LastScan::scan_result)
        .ok_or(RunError::NoScan)?;
    plan_of(scan, selection)
}

/// The Plan that removes the Items at `selection` in `scan`, with `scan`;
/// see [`plan_for_selection`].
fn plan_of(scan: ScanResult, selection: &[PathBuf]) -> Result<(ScanResult, Plan), RunError> {
    let ids = scan.ids_of(selection).map_err(RunError::Selection)?;
    let plan = Plan::from_selection(&scan, &ids).map_err(RunError::Plan)?;
    Ok((scan, plan))
}

/// A Plan Step as the Run acts on it: what it runs and what its preflight
/// checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStep {
    /// The Step's id in its Plan.
    pub id: StepId,
    /// The exact argv shown to the user, program first; empty for a Gate.
    pub argv: Vec<String>,
    /// Whether the Step is a Gate.
    pub gated: bool,
    /// The Steps that must end done before this one starts.
    pub depends_on: Vec<StepId>,
    /// The covered Items' paths.
    pub item_paths: Vec<PathBuf>,
    /// The trees the Step's argv removes; see [`Step::removed_operands`].
    pub removed_operands: Vec<PathBuf>,
    /// The projects the covered Items belong to; see [`Step::project_roots`].
    pub project_roots: Vec<PathBuf>,
    /// The covered Items' scanned size; what the Step deletes when it ends
    /// done.
    pub expected_bytes: u64,
}

impl RunStep {
    /// The Run's view of `step`.
    pub fn of(step: &Step) -> Self {
        let argv = match step.kind() {
            StepKind::UserCommand { argv } => argv.clone(),
            StepKind::Privileged { .. } => Vec::new(),
        };
        Self {
            id: step.id(),
            argv,
            gated: step.needs_root(),
            depends_on: step.depends_on().to_vec(),
            item_paths: step.item_paths().to_vec(),
            removed_operands: step.removed_operands(),
            project_roots: step.project_roots(),
            expected_bytes: step.expected_bytes(),
        }
    }
}

/// What a preflight checks paths against. Taken from the stored Scan, never
/// from the process environment, so tests choose it; only Leteo's own pid
/// comes from the running process.
#[derive(Debug, Clone, PartialEq, Eq)]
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
        }
    }
}

/// The preflight of every Step of the Plan that removes the Items at
/// `selection` in the last Scan stored in `scans`, in Plan order, with
/// `protected_paths` the user's protected paths as the Settings list them
/// now.
///
/// A dry run: it reads the disk, the live mount table and `/proc` and
/// nothing else. It runs no Step and deletes nothing. The mount table and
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
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
) -> Result<Vec<StepPreflight>, RunError> {
    preflight_selection_reading(
        scans,
        selection,
        reviewed,
        protected_paths,
        &mut read_mountinfo,
    )
}

/// [`preflight_selection`], reading the live mount table through
/// `read_mountinfo`.
fn preflight_selection_reading(
    scans: &ScanSession,
    selection: &[PathBuf],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
) -> Result<Vec<StepPreflight>, RunError> {
    let (plan, ctx, _) = reviewed_plan(scans, selection, reviewed, protected_paths)?;
    let mounts = MountPoints::read(&ctx, read_mountinfo);
    Ok(preflight_all(
        &plan,
        &ctx,
        &mounts,
        &ProcCwds::read(ctx.own_pid),
    ))
}

/// Runs the Plan that removes the Items at `selection` in the last Scan
/// stored in `scans`, Step by Step, sending each Step's start and end to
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
/// protected path refuses a Run.
/// Each Step is preflighted in full again just before it starts; see
/// [`exec::execute`] for how each one ends.
///
/// The scanned Volume's available bytes are read just before the first Step
/// and just after the last, through [`volumes::detect`]; a reading that
/// fails is `None` in the report and never fails the Run.
///
/// # Errors
///
/// Those of [`preflight_selection`], and [`RunError::Protected`] with the
/// Step, path and reason of the first Step whose preflight is
/// [`PreflightResult::Protected`]. On any error no Step started and no event
/// was sent.
pub fn start(
    run: RunGuard,
    scans: &ScanSession,
    selection: &[PathBuf],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
    on_event: &mut dyn FnMut(RunEvent),
) -> Result<RunReport, RunError> {
    start_reading(
        run,
        scans,
        selection,
        reviewed,
        protected_paths,
        Readers {
            avail: &mut read_avail,
            mountinfo: &mut read_mountinfo,
        },
        on_event,
    )
}

/// What a Run reads the system through, so tests choose what it reads.
struct Readers<'a> {
    /// The available bytes of the Volume whose UUID it is given, or `None`
    /// when it cannot read them.
    avail: &'a mut dyn FnMut(&str) -> Option<u64>,
    /// The live mount table, read once for the whole-Run check and once for
    /// each Step's own preflight.
    mountinfo: &'a mut dyn FnMut() -> io::Result<String>,
}

/// [`start`], reading the available bytes and the live mount table through
/// `read`.
fn start_reading(
    run: RunGuard,
    scans: &ScanSession,
    selection: &[PathBuf],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
    read: Readers<'_>,
    on_event: &mut dyn FnMut(RunEvent),
) -> Result<RunReport, RunError> {
    let Readers {
        avail: read_avail,
        mountinfo: read_mountinfo,
    } = read;
    let (plan, ctx, uuid) = reviewed_plan(scans, selection, reviewed, protected_paths)?;
    let steps: Vec<RunStep> = plan.steps().iter().map(RunStep::of).collect();
    let homes = homes(&ctx.home);
    let mounts = MountPoints::read(&ctx, read_mountinfo);
    if let Some(refused) =
        steps
            .iter()
            .find_map(|step| match preflight_paths(step, &ctx, &homes, &mounts) {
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
            })
    {
        return Err(refused);
    }
    let avail_before_bytes = read_avail(&uuid);
    let results = execute(&steps, &ctx, run.stop_handle(), read_mountinfo, on_event);
    let avail_after_bytes = read_avail(&uuid);
    drop(run);
    let deleted_bytes = results
        .iter()
        .fold(0u64, |sum, r| sum.saturating_add(r.deleted_bytes));
    Ok(RunReport {
        steps: results,
        deleted_bytes,
        avail_before_bytes,
        avail_after_bytes,
    })
}

/// The available bytes of the Volume whose UUID is `uuid`, as detected now,
/// or `None` when detection fails or finds no such Volume.
fn read_avail(uuid: &str) -> Option<u64> {
    avail_in(&volumes::detect().ok()?, uuid)
}

/// The available bytes of the Volume among `volumes` whose UUID is `uuid`.
fn avail_in(volumes: &[Volume], uuid: &str) -> Option<u64> {
    volumes
        .iter()
        .find(|v| v.uuid == uuid)
        .map(|v| v.avail_bytes)
}

/// The Plan for `selection` in the last Scan stored in `scans`, once its
/// fingerprint is shown to be `reviewed`, with the context its Steps'
/// preflights run in, holding `protected_paths`, and the scanned Volume's
/// UUID.
fn reviewed_plan(
    scans: &ScanSession,
    selection: &[PathBuf],
    reviewed: Fingerprint,
    protected_paths: &[PathBuf],
) -> Result<(Plan, PreflightContext, String), RunError> {
    // One snapshot, so the recorded devices are those of the Scan planned.
    let (scan, ctx, uuid) = scans
        .read_last(|last| {
            let scan = last.scan_result();
            let ctx = PreflightContext {
                protected_paths: protected_paths.to_vec(),
                ..PreflightContext::of(last, &scan)
            };
            (scan, ctx, last.volume.uuid.clone())
        })
        .ok_or(RunError::NoScan)?;
    let (_, plan) = plan_of(scan, selection)?;
    plan.check_fingerprint(reviewed).map_err(RunError::Plan)?;
    Ok((plan, ctx, uuid))
}

/// The preflight of every Step of `plan`, in Plan order: its
/// [`preflight_paths`] against `mounts`, then, once those pass, whether a
/// process in `procs` holds it. Home is resolved once for the pass, and
/// every Step is checked against the one mount table snapshot `mounts` and
/// the one `/proc` snapshot `procs`.
fn preflight_all(
    plan: &Plan,
    ctx: &PreflightContext,
    mounts: &MountPoints,
    procs: &ProcCwds,
) -> Vec<StepPreflight> {
    let homes = homes(&ctx.home);
    plan.steps()
        .iter()
        .map(|step| {
            let step = RunStep::of(step);
            let result = match preflight_paths(&step, ctx, &homes, mounts) {
                PreflightResult::Ok => in_use(&step, procs),
                held => held,
            };
            StepPreflight {
                step: step.id,
                result,
            }
        })
        .collect()
}

/// The app's Run state: which Run, if any, holds the busy slot. A clone
/// shares the slot, so a Run can own it on another thread.
///
/// The slot is the Run's own: stopping a Run never cancels a Scan, and
/// cancelling a Scan never stops a Run. A Run also holds the
/// [`ScanSession`]'s slot, so a Run and a Scan never run at once.
#[derive(Debug, Default, Clone)]
pub struct RunSession {
    /// The running Run's stop handle, or `None` when nothing runs.
    running: Arc<Mutex<Option<Arc<StopHandle>>>>,
}

impl RunSession {
    /// Takes the busy slot for a new Run, with a fresh stop handle, and the
    /// busy slot of `scans`, so no Scan starts until the Run returns. The
    /// Scan slot's cancel flag is never read: cancelling a Scan does not
    /// stop the Run.
    ///
    /// # Errors
    ///
    /// - [`RunError::Busy`] while another Run holds the slot;
    /// - [`RunError::ScanRunning`] while a Scan or rescan holds the slot of
    ///   `scans`.
    ///
    /// Either way neither slot is taken.
    pub fn begin(&self, scans: &ScanSession) -> Result<RunGuard, RunError> {
        let mut running = lock(&self.running);
        if running.is_some() {
            return Err(RunError::Busy);
        }
        // `begin` fails only with `ScanError::Busy`.
        let scan = scans.begin().map_err(|_| RunError::ScanRunning)?;
        let stop = Arc::new(StopHandle::default());
        *running = Some(Arc::clone(&stop));
        Ok(RunGuard {
            slot: Arc::clone(&self.running),
            stop,
            _scan: scan,
        })
    }

    /// Asks the running Run to stop and returns `true`, or returns `false`
    /// when no Run is running. Returns at once: the Run itself signals its
    /// running Step and ends the rest. A later Run is never affected: it
    /// gets a fresh handle.
    pub fn stop(&self) -> bool {
        match lock(&self.running).as_ref() {
            Some(stop) => {
                stop.request();
                true
            }
            None => false,
        }
    }
}

/// One Run's hold on the [`RunSession`]'s and the [`ScanSession`]'s busy
/// slots. Dropping it frees both, so a Run that errors or panics releases
/// them too.
#[derive(Debug)]
pub struct RunGuard {
    slot: Arc<Mutex<Option<Arc<StopHandle>>>>,
    stop: Arc<StopHandle>,
    /// Held only to keep Scans out; its cancel flag is never read.
    _scan: ScanGuard,
}

impl RunGuard {
    /// The handle [`RunSession::stop`] sets for this Run.
    pub fn stop_handle(&self) -> &StopHandle {
        &self.stop
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut running = lock(&self.slot);
        if running.as_ref().is_some_and(|s| Arc::ptr_eq(s, &self.stop)) {
            *running = None;
        }
    }
}
