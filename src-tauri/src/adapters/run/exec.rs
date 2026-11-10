//! A Run's Steps, executed in order. Each is preflighted again just before
//! it would start, then spawned as the exact argv the user was shown, never
//! through a shell. A Gate waits for the user's decision instead, and runs
//! only through the helper's launch.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use leteo_core::domain::{
    blocking_dependency, gate_launch, GateDecision, GateSkipReason, NotRunReason, OutputStream,
    PreflightResult, RunEvent, StepId, StepOutcome, StepResult,
};

use super::gate::{run_gate, GateWait};
use super::preflight::preflight_step;
use super::{PreflightContext, RunStep};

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
/// draining its pipe lives until it closes that pipe. None of the
/// allowlisted programs leaves one, and any program added to the allowlist
/// must not.
pub(super) const OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// The only `PATH` a Step sees, so a bare program name in its argv finds
/// the system's program and nothing earlier on the user's `PATH`.
pub(super) const STEP_PATH: &str = "/usr/bin";

/// Variables that would move what a Step's command removes away from the
/// path the user was shown; a Step runs without them.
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
/// [`StepOutcome::Skipped`]. Otherwise it is spawned, see [`run_argv`]. A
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
/// [`StepOutcome::Done`] and 0 otherwise, even when a Failed or Stopped
/// Step removed part of its tree first (see [`run_argv`]). Each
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
    on_event: &mut dyn FnMut(RunEvent),
) -> Vec<StepResult> {
    let mut outcomes: BTreeMap<StepId, StepOutcome> = BTreeMap::new();
    let mut results = Vec::with_capacity(steps.len());
    for step in steps {
        let outcome = outcome_of(step, ctx, &outcomes, stop, gates, read_mountinfo, on_event);
        let deleted_bytes = if outcome == StepOutcome::Done {
            step.expected_bytes
        } else {
            0
        };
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
    run_argv(step.id, &step.argv, stop, on_event)
}

/// How `step`, a Gate whose dependencies all ended Done, ends once the user
/// decides.
///
/// It asks `gates` whether the helper is installed. When it is not, the
/// Gate ends [`GateSkipReason::HelperMissing`] at once: no wait is opened,
/// no [`RunEvent::GateWaiting`] is sent and nothing is launched, so the
/// Run goes on to the next Step unattended (D187). Otherwise it opens the
/// wait on `step` and sends [`RunEvent::GateWaiting`], then polls the wait
/// and `stop` every [`POLL_INTERVAL`] until one of them answers. Silence is
/// never taken for an answer: with neither, it waits on. The wait is
/// closed however it ends.
///
/// - A stop gives [`NotRunReason::Stopped`], and is seen before an answer
///   that came in the same poll.
/// - Skip gives [`GateSkipReason::ByYou`]; nothing is launched.
/// - Authenticate launches the command `gates` builds, see [`run_gate`],
///   unless a stop came after the answer was taken; then it is
///   [`NotRunReason::Stopped`] too. It asks `gates` again first, and a
///   helper gone since the wait began gives
///   [`GateSkipReason::HelperMissing`] with nothing launched. A stop that
///   comes once it runs never signals it.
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
    gates.wait.begin_wait(step.id);
    on_event(RunEvent::GateWaiting {
        step: step.id,
        launch: gate_launch(),
        commands: op.commands(),
    });
    let decision = loop {
        if stop.is_requested() {
            break None;
        }
        if let Some(decision) = gates.wait.take_decision() {
            break Some(decision);
        }
        thread::sleep(POLL_INTERVAL);
    };
    gates.wait.end_wait();
    match decision {
        None => StepOutcome::NotRun {
            reason: NotRunReason::Stopped,
        },
        Some(GateDecision::Skip) => StepOutcome::GateSkipped {
            reason: GateSkipReason::ByYou,
        },
        // A Stop that lands after the wait took Authenticate, between that
        // poll and the spawn, is seen here and launches nothing.
        Some(GateDecision::Authenticate) if stop.is_requested() => StepOutcome::NotRun {
            reason: NotRunReason::Stopped,
        },
        // The wait has no time limit, so the helper may have gone since it
        // began; pkexec would then exit 127 and read as polkit's answer.
        Some(GateDecision::Authenticate) if !(gates.helper_installed)() => {
            StepOutcome::GateSkipped {
                reason: GateSkipReason::HelperMissing,
            }
        }
        Some(GateDecision::Authenticate) => run_gate(step.id, op, (gates.launch)(), on_event),
    }
}

/// Runs `argv` as Step `step` to its end: [`StepOutcome::Done`] when it
/// exits 0, else [`StepOutcome::Failed`] with its exit code or signal and
/// its last [`STDERR_TAIL_LINES`] stderr lines.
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
    stop: &StopHandle,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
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
    let mut output = Output::new(step, on_event);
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
                return failed(output.finish(), e.to_string());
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
                read_rest(&lines, &mut output);
                output.finish();
                return StepOutcome::Stopped;
            }
            _ => {}
        }
        thread::sleep(POLL_INTERVAL);
    };
    read_rest(&lines, &mut output);
    let tail = output.finish();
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
/// [`REMOVED_ENV`] unset.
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
    for var in REMOVED_ENV {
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
