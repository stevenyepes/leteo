//! A Run's Steps, executed in order. Each is preflighted again just before
//! it would start, then spawned as the exact argv the user was shown, never
//! through a shell. A Gate waits for the user's decision instead, and runs
//! only through the helper's launch.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::mem;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use leteo_core::domain::{
    blocking_dependency, gate_launch, GateDecision, GateSkipReason, MoveStage, NotRunReason,
    OutputStream, PreflightResult, PrivilegedOp, RunEvent, StepId, StepOutcome, StepResult,
};

use super::gate::{run_gate, GateWait, WaitEnd};
use super::preflight::{preflight_step, MountPoints, OnDevice};
use super::{PreflightContext, RunMove, RunStep};
use crate::adapters::tool_env::moving_vars;

/// How often a running Step is checked for exit, as `adapters::process` does.
pub(super) const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// How many of a failed Step's last stderr lines its outcome keeps.
pub(super) const STDERR_TAIL_LINES: usize = 20;

/// The most bytes of one output line that are read, sent or kept: the
/// rest of a longer line is read past and dropped.
pub const LINE_BYTES: usize = 4096;

/// The most [`RunEvent::Line`]s one Step sends; the lines it writes past
/// them are counted, and their number sent as one
/// [`RunEvent::LinesOmitted`].
pub const STEP_LINE_LIMIT: u64 = 1000;

/// How long, once a Step has exited, its output is still read. A process it
/// left behind may hold its pipes open; the Step does not wait on that.
///
/// Such a process, left in the Step's process group after its leader
/// exits normally, is not signalled: it keeps running, and the thread
/// draining its pipe lives until it closes that pipe. No
/// allowlisted program should leave one there, and any program added to the
/// allowlist must not: rootless podman's pause process and the session daemon
/// `virsh` may start are both meant to detach into a session of their own.
pub(super) const OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// The only `PATH` a Step sees, so a bare program name in its argv finds
/// the system's program and nothing earlier on the user's `PATH`.
pub(super) const STEP_PATH: &str = "/usr/bin";

/// Variables that would move what a Step's command removes away from the
/// path the user was shown; a Step runs without them, and without the ones
/// [`moving_vars`] names for its program.
const REMOVED_ENV: [&str; 4] = [
    "BUN_INSTALL_CACHE_DIR",
    "CARGO_BUILD_BUILD_DIR",
    "UV_CACHE_DIR",
    "UV_CONFIG_FILE",
];

/// How long a stopped Step's process group has to exit after SIGTERM
/// before it is sent SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// How long a Step's program is waited on after SIGKILL before it is left
/// unreaped.
const KILL_WAIT: Duration = Duration::from_secs(1);

/// A Run's stop request: set once by [`super::RunSession::stop`], read
/// before each Step and while a Step runs.
#[derive(Debug)]
pub struct StopHandle {
    /// Whether the Run was asked to stop.
    requested: AtomicBool,
    /// How long a Step is given between SIGTERM and SIGKILL.
    grace: Duration,
}

impl Default for StopHandle {
    fn default() -> Self {
        Self {
            requested: AtomicBool::new(false),
            grace: STOP_GRACE,
        }
    }
}

impl StopHandle {
    /// A handle whose Steps get `grace` between SIGTERM and SIGKILL.
    #[cfg(test)]
    pub fn with_grace(grace: Duration) -> Self {
        Self {
            grace,
            ..Self::default()
        }
    }

    /// Asks the Run to stop.
    pub fn request(&self) {
        self.requested.store(true, Ordering::Relaxed);
    }

    /// Whether the Run was asked to stop.
    pub fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Relaxed)
    }
}

/// What a Run's Gates go through: the wait the user answers, the probe
/// that tells whether the helper is installed, and the launch command.
pub struct Gates<'a> {
    /// The wait [`super::RunSession::answer_gate`] answers.
    pub wait: &'a GateWait,
    /// Whether the helper is installed: [`super::gate::helper_installed`]
    /// outside tests, which is false in an AppImage or when
    /// [`PKEXEC`](leteo_core::domain::PKEXEC),
    /// the helper or its polkit policy file is missing (D183).
    pub helper_installed: &'a mut dyn FnMut() -> bool,
    /// The command a Gate runs once the user authenticates:
    /// [`super::gate::gate_command`] outside tests.
    pub launch: &'a mut dyn FnMut() -> Command,
}

/// Runs `steps` in order and returns how each one ended, in the same order.
///
/// A Step ends without starting when a Step it depends on did not end
/// [`StepOutcome::Done`] ([`NotRunReason::DependsOn`]), or when its
/// preflight against `ctx` and the live mount table, read through
/// `read_mountinfo` for that Step alone, just before it would start is not
/// [`PreflightResult::Ok`]: in use is [`StepOutcome::InUse`], anything else
/// [`StepOutcome::Skipped`]. Otherwise it is spawned, see [`run_argv`], or,
/// for a Move, each of its argvs in turn, see [`run_move`]. A
/// Gate is not preflighted here: it waits for the user's decision through
/// `gates`, see [`run_gated`].
///
/// Once `stop` is requested, the running Step is stopped (see
/// [`run_argv`]) and every Step after it is [`NotRunReason::Stopped`]; so is
/// every Step not yet started when the request comes between Steps, and a
/// Gate still waiting for its decision. A launched Gate is never stopped:
/// its real outcome is kept, and only the Steps after it are Stopped.
///
/// A Step that fails or does not start never stops the Steps after it. A
/// Step's deleted bytes are its scanned size when it ends
/// [`StepOutcome::Done`]. When an ungated Step that removes trees ends
/// [`StepOutcome::Failed`] or [`StepOutcome::Stopped`], it may have removed
/// part of them first (see [`run_argv`]): `measure_left` reads what is left
/// of its [`RunStep::removed_operands`], and its deleted bytes are its scanned
/// size less that, or 0 when nothing could be measured (D307). Every other
/// outcome deletes 0. Each
/// Step sends [`RunEvent::StepFinished`] to `on_event`, preceded, when it
/// was spawned, by [`RunEvent::StepStarted`], a [`RunEvent::Line`] per line
/// of its output, cut to [`LINE_BYTES`], up to [`STEP_LINE_LIMIT`], and one
/// [`RunEvent::LinesOmitted`] counting the lines past that limit, if any.
/// A Gate that waited sends [`RunEvent::GateWaiting`] first; one whose
/// helper is not installed never waits, see [`run_gated`].
pub fn execute(
    steps: &[RunStep],
    ctx: &PreflightContext,
    stop: &StopHandle,
    gates: &mut Gates<'_>,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    measure_left: &mut dyn FnMut(&[PathBuf]) -> Option<u64>,
    on_event: &mut dyn FnMut(RunEvent),
) -> Vec<StepResult> {
    let mut outcomes: BTreeMap<StepId, StepOutcome> = BTreeMap::new();
    let mut results = Vec::with_capacity(steps.len());
    for step in steps {
        let outcome = outcome_of(step, ctx, &outcomes, stop, gates, read_mountinfo, on_event);
        let deleted_bytes = deleted_by(step, &outcome, measure_left);
        outcomes.insert(step.id, outcome.clone());
        on_event(RunEvent::StepFinished {
            step: step.id,
            outcome: outcome.clone(),
            deleted_bytes,
        });
        results.push(StepResult {
            step: step.id,
            outcome,
            deleted_bytes,
        });
    }
    results
}

/// What `step` deleted, ending as `outcome`: see [`execute`].
fn deleted_by(
    step: &RunStep,
    outcome: &StepOutcome,
    measure_left: &mut dyn FnMut(&[PathBuf]) -> Option<u64>,
) -> u64 {
    match outcome {
        StepOutcome::Done => step.expected_bytes,
        StepOutcome::Failed { .. } | StepOutcome::Stopped
            if !step.gated && step.moving.is_none() && !step.removed_operands.is_empty() =>
        {
            measure_left(&step.removed_operands)
                .map_or(0, |left| step.expected_bytes.saturating_sub(left))
        }
        _ => 0,
    }
}

/// How `step` ends, given how the Steps before it ended: see [`execute`].
fn outcome_of(
    step: &RunStep,
    ctx: &PreflightContext,
    outcomes: &BTreeMap<StepId, StepOutcome>,
    stop: &StopHandle,
    gates: &mut Gates<'_>,
    read_mountinfo: &mut dyn FnMut() -> io::Result<String>,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
    let stopped = StepOutcome::NotRun {
        reason: NotRunReason::Stopped,
    };
    if stop.is_requested() {
        return stopped;
    }
    if let Some(blocker) = blocking_dependency(&step.depends_on, outcomes) {
        return StepOutcome::NotRun {
            reason: NotRunReason::DependsOn { step: blocker },
        };
    }
    if step.gated {
        // No preflight again here: a Gate's only path check is against the
        // user's protected paths, which are fixed for the Run, and the
        // whole-Run check already made it before any Step started.
        return run_gated(step, stop, gates, on_event);
    }
    match preflight_step(step, ctx, read_mountinfo, gates.helper_installed) {
        PreflightResult::Ok => {}
        PreflightResult::InUse { pid, comm, cwd } => {
            return StepOutcome::InUse { pid, comm, cwd };
        }
        preflight => return StepOutcome::Skipped { preflight },
    }
    // The preflight reads `/proc`, so a stop may have come during it.
    if stop.is_requested() {
        return stopped;
    }
    on_event(RunEvent::StepStarted { step: step.id });
    match &step.moving {
        Some(moving) => {
            let mounts = MountPoints::read(ctx, read_mountinfo);
            run_move(step.id, moving, ctx, &mounts, stop, on_event)
        }
        None => run_argv(step.id, &step.argv, &step.then, stop, on_event),
    }
}

/// The stages of a Move Step, in the order its argvs run (D264).
const MOVE_STAGES: [MoveStage; 4] = [
    MoveStage::Copy,
    MoveStage::Sync,
    MoveStage::Verify,
    MoveStage::Remove,
];

/// Runs `moving`'s argvs, copy, sync, verify and remove, as Step `step`:
/// each in turn as its own program, as [`run_argv`] runs one, and the next
/// only once it exits 0. [`StepOutcome::Done`] once all four have.
///
/// Each of the four is spawned in its own process group, not one group for
/// the whole Move (D269); a stop signals the group of the stage that is
/// running, and no later stage starts.
///
/// - One that does not exit 0, or cannot start, ends the Step
///   [`StepOutcome::MoveFailed`] at its stage, with its exit code or signal
///   and its own last [`STDERR_TAIL_LINES`] stderr lines.
/// - A stop requested while one runs ends the Step
///   [`StepOutcome::MoveStopped`] at its stage, as [`run_argv`] stops it;
///   one requested between two ends it at the stage that would have
///   started next.
/// - A stop that ends `rm` once it had unlinked the source, which an lstat
///   finding nothing at the source shows, ends the Step
///   [`StepOutcome::Done`] (D269): copy, sync and verify exited 0 and both
///   checks below held, so the move is complete and [`execute`] counts its
///   bytes. When the source is still there, or the lstat fails any other
///   way, it stays MoveStopped at remove, and the Run says the source may
///   already be removed rather than that it is kept.
///
/// Exit codes alone do not make the source safe to remove (D268): a
/// destination that is a symlink to the source lets `cp --no-clobber` skip
/// it and `cmp` compare the source with itself, both exiting 0. So the
/// source is lstat'd before copy, and the destination is lstat'd twice,
/// neither followed:
///
/// - once copy exits 0, it must be a regular file, another file than the
///   source by device and inode, and not on the source's filesystem by
///   `ctx`'s [`PreflightContext::same_device`] against the live mount
///   table `mounts`; its device and inode are kept;
/// - once verify exits 0, it must still be that regular file, and the
///   source still the regular file it was before copy.
///
/// A check that fails ends the Step [`StepOutcome::MoveFailed`] at copy or
/// verify, with no exit code and one line saying why.
///
/// Either way nothing after it runs, so the source is removed only once
/// copy, sync and verify all exited 0 and both checks held (D261), and the
/// destination, which may hold a partial copy, is reported and never
/// touched (D267). A Step without exactly four argvs runs none of them and fails at copy.
///
/// Its commands' lines go to `on_event` as one Step's, under one
/// [`STEP_LINE_LIMIT`].
pub(super) fn run_move(
    step: StepId,
    moving: &RunMove,
    ctx: &PreflightContext,
    mounts: &MountPoints,
    stop: &StopHandle,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
    let mut output = Output::new(step, on_event);
    let outcome = move_stages(moving, ctx, mounts, stop, &mut output);
    output.finish();
    outcome
}

/// How `moving`'s stages end, their lines taken into `output`; see
/// [`run_move`].
fn move_stages(
    moving: &RunMove,
    ctx: &PreflightContext,
    mounts: &MountPoints,
    stop: &StopHandle,
    output: &mut Output<'_>,
) -> StepOutcome {
    let destination = &moving.destination;
    if moving.argvs.len() != MOVE_STAGES.len() {
        return move_refused(
            MoveStage::Copy,
            "the Move Step does not have its four commands".to_owned(),
            destination,
        );
    }
    let source = match regular_file(&moving.source) {
        Ok(source) => source,
        Err(why) => {
            return move_refused(
                MoveStage::Copy,
                format!(
                    "nothing was copied to {}: the source {}",
                    destination.display(),
                    why
                ),
                destination,
            )
        }
    };
    // The copy's device and inode, as the check after copy read them.
    let mut copied = None;
    for (stage, argv) in MOVE_STAGES.into_iter().zip(&moving.argvs) {
        if stop.is_requested() {
            return StepOutcome::MoveStopped {
                stage,
                destination: destination.clone(),
            };
        }
        // Each stage's tail is its own.
        output.tail.clear();
        match run_command(argv, stop, output) {
            StepOutcome::Done => {}
            StepOutcome::Failed {
                exit_code,
                signal,
                stderr_tail,
            } => {
                return StepOutcome::MoveFailed {
                    stage,
                    exit_code,
                    signal,
                    stderr_tail,
                    destination: destination.clone(),
                }
            }
            // Stopped, the only other outcome a command ends with. A stop
            // that landed once `rm` had unlinked the source ends a Move that
            // is complete: its copy was checked and verified (D269).
            _ if stage == MoveStage::Remove && source_is_gone(&moving.source) => {
                return StepOutcome::Done
            }
            _ => {
                return StepOutcome::MoveStopped {
                    stage,
                    destination: destination.clone(),
                }
            }
        }
        let checked = match stage {
            MoveStage::Copy => {
                copy_in_place(moving, &source, ctx, mounts).map(|id| copied = Some(id))
            }
            MoveStage::Verify => still_in_place(moving, &source, copied),
            MoveStage::Sync | MoveStage::Remove => Ok(()),
        };
        if let Err(why) = checked {
            return move_refused(stage, why, destination);
        }
    }
    StepOutcome::Done
}

/// Whether lstat finds nothing at `path`: any other error, or anything
/// there, symlink or not, is not gone.
fn source_is_gone(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// A file's device and inode, as lstat reads them.
type FileId = (u64, u64);

/// The device and inode of a regular file.
fn file_id(meta: &fs::Metadata) -> FileId {
    (meta.dev(), meta.ino())
}

/// `path`'s lstat when it is a regular file, never following a symlink;
/// else why not, as the end of a sentence about it.
fn regular_file(path: &Path) -> Result<fs::Metadata, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(meta),
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "{} is a symlink, not a regular file",
            path.display()
        )),
        Ok(_) => Err(format!("{} is not a regular file", path.display())),
        Err(e) => Err(format!("{} cannot be read: {e}", path.display())),
    }
}

/// The device and inode of `moving`'s destination once copy exited 0, or
/// why the source must not be removed: it is not a regular file, is the
/// source itself, or is on the source's filesystem by `ctx` and `mounts`,
/// or that cannot be told.
fn copy_in_place(
    moving: &RunMove,
    source: &fs::Metadata,
    ctx: &PreflightContext,
    mounts: &MountPoints,
) -> Result<FileId, String> {
    let copy = regular_file(&moving.destination)
        .map_err(|why| format!("the source is kept: the destination {why}"))?;
    let dst = moving.destination.display();
    if file_id(&copy) == file_id(source) {
        return Err(format!(
            "the source is kept: the destination {dst} is the source itself"
        ));
    }
    let kept = |path: &Path, e: io::Error| {
        format!("the source is kept: {} cannot be read: {e}", path.display())
    };
    let resolved_dir = |path: &Path| {
        // The Plan's paths are absolute files, so each has a parent.
        let dir = path.parent().unwrap_or(Path::new("/"));
        fs::canonicalize(dir).map_err(|e| kept(dir, e))
    };
    let source_dir = resolved_dir(&moving.source)?;
    let copy_dir = resolved_dir(&moving.destination)?;
    let on = |dir, meta| OnDevice { dir, meta };
    match (ctx.same_device)(on(&source_dir, source), on(&copy_dir, &copy), mounts) {
        Ok(false) => {}
        Ok(true) => {
            return Err(format!(
                "the source is kept: the destination {dst} is on the source's filesystem"
            ))
        }
        Err(PreflightResult::Unreadable { path, error }) => {
            return Err(format!(
                "the source is kept: {} cannot be read: {error}",
                path.display()
            ))
        }
        Err(other) => return Err(format!("the source is kept: {other:?}")),
    }
    Ok(file_id(&copy))
}

/// Whether, once verify exited 0, `moving`'s destination is still the
/// regular file `copied` and its source still the regular file `source`;
/// else why the source must not be removed.
fn still_in_place(
    moving: &RunMove,
    source: &fs::Metadata,
    copied: Option<FileId>,
) -> Result<(), String> {
    let dst = moving.destination.display();
    let copy = regular_file(&moving.destination)
        .map_err(|why| format!("the source is kept: the destination {why}"))?;
    if Some(file_id(&copy)) != copied {
        return Err(format!(
            "the source is kept: the destination {dst} was replaced after it was copied"
        ));
    }
    let now = regular_file(&moving.source).map_err(|why| {
        format!("the source {why}, so it is not removed; the copy is left at {dst}")
    })?;
    if file_id(&now) != file_id(source) {
        return Err(format!(
            "the source {} was replaced after it was copied, so it is not removed; the copy is left at {dst}",
            moving.source.display()
        ));
    }
    Ok(())
}

/// A Move Step ended at `stage` by Leteo's own check, not a command's exit:
/// [`StepOutcome::MoveFailed`] with no exit code and `why` as its one line.
fn move_refused(stage: MoveStage, why: String, destination: &Path) -> StepOutcome {
    StepOutcome::MoveFailed {
        stage,
        exit_code: None,
        signal: None,
        stderr_tail: vec![why],
        destination: destination.to_path_buf(),
    }
}

/// How `step`, a Gate whose dependencies all ended Done, ends once the user
/// decides.
///
/// It asks `gates` whether the helper is installed. When it is not, the
/// Gate ends [`GateSkipReason::HelperMissing`] at once: no wait is opened,
/// no [`RunEvent::GateWaiting`] is sent and nothing is launched, so the
/// Run goes on to the next Step unattended (D187). When the user approved
/// every Gate of the Run on the Review sheet it launches at once, see
/// [`run_approved`] (D285). Otherwise it opens the wait on `step` and
/// sends [`RunEvent::GateWaiting`] with the wait's timeout, then waits for
/// `stop`, an answer or that timeout, see [`GateWait::await_answer`].
/// Silence is never taken for an answer that runs anything. The wait is
/// closed however it ends.
///
/// - A stop gives [`GateSkipReason::Stopped`] at once, with nothing
///   launched, and is seen before an answer that came in the same poll.
/// - No answer within the timeout gives [`GateSkipReason::TimedOut`] with
///   nothing launched, never a failure.
/// - Skip gives [`GateSkipReason::ByYou`]; nothing is launched.
/// - Authenticate launches the command `gates` builds, see [`run_gate`],
///   unless a stop came after the answer was taken; then it is
///   [`GateSkipReason::Stopped`] too. It asks `gates` again first, and a
///   helper gone since the wait began gives
///   [`GateSkipReason::HelperMissing`] with nothing launched. A stop that
///   comes once it runs never signals it (D174).
///
/// A Gate with no operation fails before it waits.
fn run_gated(
    step: &RunStep,
    stop: &StopHandle,
    gates: &mut Gates<'_>,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
    let Some(op) = &step.op else {
        return failed(VecDeque::new(), "the Gate has no operation".to_owned());
    };
    if !(gates.helper_installed)() {
        return StepOutcome::GateSkipped {
            reason: GateSkipReason::HelperMissing,
        };
    }
    if gates.wait.approved() {
        return run_approved(step.id, op, stop, gates, on_event);
    }
    gates.wait.begin_wait(step.id);
    on_event(RunEvent::GateWaiting {
        step: step.id,
        launch: gate_launch(),
        commands: op.commands(),
        timeout_secs: gates.wait.timeout().as_secs(),
    });
    let stopped = StepOutcome::GateSkipped {
        reason: GateSkipReason::Stopped,
    };
    match gates.wait.await_answer(&|| stop.is_requested()) {
        WaitEnd::Stopped => stopped,
        WaitEnd::TimedOut => StepOutcome::GateSkipped {
            reason: GateSkipReason::TimedOut,
        },
        WaitEnd::Answered(GateDecision::Skip) => StepOutcome::GateSkipped {
            reason: GateSkipReason::ByYou,
        },
        // A Stop that lands after the wait took Authenticate, between that
        // poll and the spawn, is seen here and launches nothing.
        WaitEnd::Answered(GateDecision::Authenticate) if stop.is_requested() => stopped,
        // The wait may have lasted minutes, so the helper may have gone
        // since it began; pkexec would then exit 127 and read as polkit's
        // answer.
        WaitEnd::Answered(GateDecision::Authenticate) if !(gates.helper_installed)() => {
            StepOutcome::GateSkipped {
                reason: GateSkipReason::HelperMissing,
            }
        }
        WaitEnd::Answered(GateDecision::Authenticate) => {
            run_gate(step.id, op, (gates.launch)(), on_event)
        }
    }
}

/// Runs the Gate `step`, whose `op` the user approved on the Review sheet
/// with every other Gate of the Run (D285): no wait is opened and no
/// [`RunEvent::GateWaiting`] sent, and it launches at once, as an answered
/// Authenticate does, unless a Stop is pending. A polkit dialog the user
/// dismissed or denied withdraws the approval, so each later Gate waits for
/// its own answer again rather than raising one more dialog.
fn run_approved(
    step: StepId,
    op: &PrivilegedOp,
    stop: &StopHandle,
    gates: &mut Gates<'_>,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
    if stop.is_requested() {
        return StepOutcome::NotRun {
            reason: NotRunReason::Stopped,
        };
    }
    let outcome = run_gate(step, op, (gates.launch)(), on_event);
    if matches!(
        outcome,
        StepOutcome::GateSkipped {
            reason: GateSkipReason::PolkitDismissed | GateSkipReason::PolkitDenied
        }
    ) {
        gates.wait.withdraw_approval();
    }
    outcome
}

/// Runs `argv` as Step `step` to its end: [`StepOutcome::Done`] when it
/// exits 0, else [`StepOutcome::Failed`] with its exit code or signal and
/// its last [`STDERR_TAIL_LINES`] stderr lines.
///
/// Each of `then` runs after it, in order, the same way, only once the one
/// before it ended done, and the Step ends as the first that did not, or
/// done when all did: so the `rm` of a `chmod` then `rm` Step never runs
/// when the `chmod` failed. A stop requested between two argvs starts no
/// more and ends the Step [`StepOutcome::Stopped`]. They share one output:
/// the line limit counts every argv's lines together.
///
/// Each line it writes is cut to [`LINE_BYTES`]. Its first
/// [`STEP_LINE_LIMIT`] lines are sent to `on_event` as [`RunEvent::Line`]s;
/// the rest are only counted (stderr ones still kept for the tail), and
/// however the spawned program ends, their number is sent as one
/// [`RunEvent::LinesOmitted`] when there are any.
/// A program that cannot start is failed with no code, its error the one
/// line of the tail, not sent as a line.
///
/// Once `stop` is requested the Step is [`StepOutcome::Stopped`], however it
/// exits: its process group is sent SIGTERM, then SIGKILL (and the program
/// [`Child::kill`]) if it is still running after the handle's grace,
/// [`STOP_GRACE`] outside tests. A program still running [`KILL_WAIT`]
/// after SIGKILL, stuck in the kernel, is left unreaped, not waited on.
/// A Step that exits 0 once SIGTERM was sent, even one that had finished
/// its work, is Stopped too, so it deletes 0 bytes in the report: the
/// Reconciliation has only the Volume's available bytes, read before and
/// after the Run, to see what it freed.
/// Likewise a Failed or Stopped Step, such as an `rm` that hit one
/// permission error, may have removed part of its tree before it ended,
/// yet deletes 0 bytes in the report. Only the available bytes show it, so
/// the Run UI and the Reconciliation present such a Step as possibly
/// partial, never as "nothing deleted".
///
/// It runs as [`step_command`] builds it. Each pipe is drained on its own
/// thread, line by line as lossy UTF-8, so a large output never stalls the
/// Step; the Step is polled every [`POLL_INTERVAL`].
fn run_argv(
    step: StepId,
    argv: &[String],
    then: &[Vec<String>],
    stop: &StopHandle,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
    let mut output = Output::new(step, on_event);
    let mut outcome = run_command(argv, stop, &mut output);
    for next in then {
        if outcome != StepOutcome::Done {
            break;
        }
        outcome = if stop.is_requested() {
            StepOutcome::Stopped
        } else {
            run_command(next, stop, &mut output)
        };
    }
    output.finish();
    outcome
}

/// [`run_argv`], taking the lines `argv` writes into `output`, which the
/// caller finishes: a failure's tail is the stderr lines `output` holds
/// when it ends, which it takes.
fn run_command(argv: &[String], stop: &StopHandle, output: &mut Output<'_>) -> StepOutcome {
    let Some(mut command) = step_command(argv) else {
        return failed(VecDeque::new(), "the Step has no command".to_owned());
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return failed(VecDeque::new(), e.to_string()),
    };
    let (sender, lines) = mpsc::channel();
    drain(child.stdout.take(), OutputStream::Stdout, sender.clone());
    drain(child.stderr.take(), OutputStream::Stderr, sender);
    // When SIGTERM, then SIGKILL, was sent once the stop was seen.
    let mut terminated: Option<Instant> = None;
    let mut killed: Option<Instant> = None;
    let status = loop {
        while let Ok(line) = lines.try_recv() {
            output.take(line);
        }
        // Signals go to the group only while `child` is unreaped, so its
        // pid, the group's id, cannot have been reused.
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                // Best effort: the error that matters is the one returned.
                let _ = child.kill();
                let _ = child.try_wait();
                return failed(mem::take(&mut output.tail), e.to_string());
            }
        }
        match (terminated, killed) {
            (None, _) if stop.is_requested() => {
                signal_group(&child, "TERM");
                terminated = Some(Instant::now());
            }
            (Some(since), None) if since.elapsed() >= stop.grace => {
                signal_group(&child, "KILL");
                // Best effort: the group's signal may not have been sent.
                let _ = child.kill();
                killed = Some(Instant::now());
            }
            (_, Some(since)) if since.elapsed() >= KILL_WAIT => {
                // Stuck in the kernel: left unreaped, never waited on.
                read_rest(&lines, output);
                return StepOutcome::Stopped;
            }
            _ => {}
        }
        thread::sleep(POLL_INTERVAL);
    };
    read_rest(&lines, output);
    let tail = mem::take(&mut output.tail);
    if terminated.is_some() {
        StepOutcome::Stopped
    } else if status.success() {
        StepOutcome::Done
    } else {
        StepOutcome::Failed {
            exit_code: status.code(),
            signal: status.signal(),
            stderr_tail: tail.into(),
        }
    }
}

/// The command that runs `argv` as a Step; `None` when it is empty.
///
/// `argv[0]` is the program and the rest its arguments, exactly as shown:
/// no shell, no rewriting. It runs in its own process group, in `/`, with
/// stdin closed, stdout and stderr piped, `PATH` set to [`STEP_PATH`] and
/// [`REMOVED_ENV`] and the program's [`moving_vars`] unset.
pub fn step_command(argv: &[String]) -> Option<Command> {
    let (program, args) = argv.split_first()?;
    let mut command = Command::new(program);
    command
        .args(args)
        .process_group(0)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PATH", STEP_PATH);
    for var in REMOVED_ENV.iter().chain(moving_vars(program)) {
        command.env_remove(var);
    }
    Some(command)
}

/// Sends `signal` to `child`'s process group with `/usr/bin/kill`, as an
/// argv, never through a shell. Best effort: the program is killed directly
/// if it outlives the grace.
fn signal_group(child: &Child, signal: &str) {
    let group = format!("-{}", child.id());
    let _ = Command::new("/usr/bin/kill")
        .args(["-s", signal, "--", &group])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// What a running Step has written so far.
pub(super) struct Output<'a> {
    /// The Step.
    step: StepId,
    /// Its last stderr lines; see [`keep`].
    tail: VecDeque<String>,
    /// How many lines it has written, sent or not.
    lines: u64,
    /// Where each line is sent.
    on_event: &'a mut dyn FnMut(RunEvent),
}

impl<'a> Output<'a> {
    /// Nothing written yet by `step`, whose lines go to `on_event`.
    pub(super) fn new(step: StepId, on_event: &'a mut dyn FnMut(RunEvent)) -> Self {
        Self {
            step,
            tail: VecDeque::with_capacity(STDERR_TAIL_LINES),
            lines: 0,
            on_event,
        }
    }

    /// Sends `line` as a [`RunEvent::Line`] of the Step unless it is past
    /// [`STEP_LINE_LIMIT`], then keeps it in the tail if it is a stderr
    /// line.
    pub(super) fn take(&mut self, (stream, line): (OutputStream, String)) {
        self.lines += 1;
        if self.lines <= STEP_LINE_LIMIT {
            (self.on_event)(RunEvent::Line {
                step: self.step,
                stream,
                line: line.clone(),
            });
        }
        keep(&mut self.tail, (stream, line));
    }

    /// Sends a [`RunEvent::LinesOmitted`] for the lines not sent, if any,
    /// and returns the tail.
    pub(super) fn finish(self) -> VecDeque<String> {
        let count = self.lines.saturating_sub(STEP_LINE_LIMIT);
        if count > 0 {
            (self.on_event)(RunEvent::LinesOmitted {
                step: self.step,
                count,
            });
        }
        self.tail
    }
}

/// A Step that failed with no exit code: `error` after the stderr `tail`.
pub(super) fn failed(mut tail: VecDeque<String>, error: String) -> StepOutcome {
    keep(&mut tail, (OutputStream::Stderr, error));
    StepOutcome::Failed {
        exit_code: None,
        signal: None,
        stderr_tail: tail.into(),
    }
}

/// Reads `pipe` line by line on a new thread, sending each line, newline
/// stripped and cut (see [`cut`]), to `sender` as from `stream`, until the
/// pipe closes or nobody receives. No more than [`LINE_BYTES`] of a line
/// is ever held: the rest of a longer one is read past.
pub(super) fn drain<R: Read + Send + 'static>(
    pipe: Option<R>,
    stream: OutputStream,
    sender: Sender<(OutputStream, String)>,
) {
    drain_into(pipe, stream, move |line| sender.send(line).is_ok());
}

/// [`drain`], handing each line to `take` on the draining thread, until the
/// pipe closes or `take` returns false; `take` is dropped when the thread
/// ends, or at once with no `pipe`.
pub(super) fn drain_into<R, F>(pipe: Option<R>, stream: OutputStream, mut take: F)
where
    R: Read + Send + 'static,
    F: FnMut((OutputStream, String)) -> bool + Send + 'static,
{
    let Some(pipe) = pipe else {
        return;
    };
    thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut bytes = Vec::with_capacity(LINE_BYTES);
        loop {
            let (ended, used) = match pipe.fill_buf() {
                Ok([]) => break,
                Ok(buf) => {
                    let newline = buf.iter().position(|&b| b == b'\n');
                    let end = newline.unwrap_or(buf.len());
                    let room = LINE_BYTES - bytes.len();
                    bytes.extend_from_slice(&buf[..end.min(room)]);
                    (newline.is_some(), newline.map_or(end, |at| at + 1))
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            pipe.consume(used);
            if ended && !send_line(&mut take, stream, &mut bytes) {
                return;
            }
        }
        // A last line with no newline; every line read holds a byte.
        if !bytes.is_empty() {
            send_line(&mut take, stream, &mut bytes);
        }
    });
}

/// Hands `bytes` to `take` as one line from `stream`, decoded as lossy
/// UTF-8 and cut, then clears them; false when `take` wants no more.
fn send_line(
    take: &mut impl FnMut((OutputStream, String)) -> bool,
    stream: OutputStream,
    bytes: &mut Vec<u8>,
) -> bool {
    let mut line = String::from_utf8_lossy(bytes).into_owned();
    bytes.clear();
    cut(&mut line);
    take((stream, line))
}

/// Cuts `line` to at most [`LINE_BYTES`], on a char boundary: decoding a
/// line already cut to that many bytes can lengthen it, as a char split at
/// the cut becomes U+FFFD.
fn cut(line: &mut String) {
    if line.len() > LINE_BYTES {
        let mut end = LINE_BYTES;
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        line.truncate(end);
    }
}

/// Takes what is left of an exited Step's output into `output`, until
/// both pipes close or [`OUTPUT_GRACE`] passes.
pub(super) fn read_rest(lines: &Receiver<(OutputStream, String)>, output: &mut Output<'_>) {
    let deadline = Instant::now() + OUTPUT_GRACE;
    while let Ok(line) = lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        output.take(line);
    }
}

/// Adds a stderr `line` to `tail`, cut to [`LINE_BYTES`] and dropping the
/// oldest past [`STDERR_TAIL_LINES`]; a stdout line is not kept.
pub(super) fn keep(tail: &mut VecDeque<String>, (stream, mut line): (OutputStream, String)) {
    if stream != OutputStream::Stderr {
        return;
    }
    cut(&mut line);
    if tail.len() == STDERR_TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(line);
}
