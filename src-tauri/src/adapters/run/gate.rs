//! A gated Step's launch: [`PKEXEC`] running the installed [`HELPER`], and
//! the probe that tells whether both are installed with [`POLKIT_POLICY`]
//! outside an AppImage. Never a shell, and never `pkexec` with the Step's
//! own tool: the helper reads the operation it runs on its stdin.

use std::collections::VecDeque;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::mem;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use leteo_core::domain::{
    gate_outcome, GateDecision, GateSkipReason, OutputStream, PrivilegedOp, RunEvent, StepId,
    StepOutcome, HELPER, PKEXEC, PKEXEC_ARGS, POLKIT_POLICY,
};

use super::exec::{
    drain, drain_into, failed, keep, read_rest, Output, OUTPUT_GRACE, POLL_INTERVAL, STEP_PATH,
};
use super::lock;

/// The command that launches a Gate: [`PKEXEC`] with [`PKEXEC_ARGS`],
/// `--disable-internal-agent` then [`HELPER`], the argv the Gate card shows
/// as [`gate_launch`](leteo_core::domain::gate_launch) (D184). Its process
/// group, working directory, environment and stdio are set where it is
/// spawned.
pub fn gate_command() -> Command {
    let mut command = Command::new(PKEXEC);
    command.args(PKEXEC_ARGS);
    command
}

/// Runs `command`, the Gate's launch (see [`gate_command`]), as Step
/// `step` to its end, with `op` as JSON on its stdin, and returns
/// [`gate_outcome`] of how it exited.
///
/// It runs with no shell, in its own process group, in `/`, with `PATH`
/// set to [`STEP_PATH`] and the rest of the environment kept, since
/// [`PKEXEC`] needs the session's to reach polkit. Its stdin gets exactly
/// `serde_json::to_string(op)` and is then closed; a launch that exits
/// before reading it, a broken pipe, is left to its exit status. Its
/// output goes to `on_event` after a [`RunEvent::StepStarted`], as a
/// spawned Step's does (see [`super::exec::execute`]), and a Failed
/// outcome keeps its stderr tail.
///
/// It is never signalled: running as root, it cannot be, and a Stop
/// waits for it to exit. A launch that cannot start, or whose status
/// cannot be read, is failed with no code, its error the last line of the
/// tail.
pub fn run_gate(
    step: StepId,
    op: &PrivilegedOp,
    mut command: Command,
    on_event: &mut dyn FnMut(RunEvent),
) -> StepOutcome {
    on_event(RunEvent::StepStarted { step });
    let json = match serde_json::to_string(op) {
        Ok(json) => json,
        Err(e) => return failed(VecDeque::new(), e.to_string()),
    };
    command
        .process_group(0)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PATH", STEP_PATH);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return failed(VecDeque::new(), e.to_string()),
    };
    let (sender, lines) = mpsc::channel();
    drain(child.stdout.take(), OutputStream::Stdout, sender.clone());
    drain(child.stderr.take(), OutputStream::Stderr, sender);
    let write_error = match write_op(child.stdin.take(), &json) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Some(e.to_string()),
        _ => None,
    };
    let mut output = Output::new(step, on_event);
    let status = loop {
        while let Ok(line) = lines.try_recv() {
            output.take(line);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return failed(output.finish(), e.to_string()),
        }
        thread::sleep(POLL_INTERVAL);
    };
    read_rest(&lines, &mut output);
    let mut tail = output.finish();
    if let Some(error) = write_error {
        keep(&mut tail, (OutputStream::Stderr, error));
    }
    gate_outcome(status.code(), status.signal(), tail.into())
}

/// The most bytes of stdout a query launch may write; more is an error,
/// and none of it is parsed.
pub const QUERY_STDOUT_CAP: usize = 4 * 1024 * 1024;

/// What a query launch that ran gave back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Captured {
    /// The launch exited 0: its whole stdout, the helper's document.
    Document(String),
    /// [`PKEXEC`] exited 126 or 127, mapped as [`gate_outcome`] does.
    Skipped(GateSkipReason),
}

/// Runs `command`, the Gate's launch (see [`gate_command`]), for the query
/// `op` and returns its whole stdout, or why polkit skipped it. The
/// caller checks [`helper_installed`] first: a missing helper is never
/// launched (D187).
///
/// It is launched as [`run_gate`] launches a Step: no shell, its own
/// process group, `/`, `PATH` set to [`STEP_PATH`], and `op` as JSON on
/// its stdin, then closed, a broken pipe left to its exit status. Its
/// stdout is not read line by line but kept whole, up to
/// [`QUERY_STDOUT_CAP`] bytes: the helper writes its document as one line.
///
/// An error carries the stderr tail, which is all of its stderr that is
/// ever held, while it runs too (see [`stderr_tail`]): stdout over the cap
/// or not UTF-8, stdout still open [`OUTPUT_GRACE`] after it exits, any
/// exit [`gate_outcome`] fails, a signal, a launch that cannot start, or a
/// status that cannot be read. It is never signalled, as [`run_gate`]'s
/// launch is not.
pub fn capture_gate(op: &PrivilegedOp, mut command: Command) -> Result<Captured, String> {
    let json = serde_json::to_string(op).map_err(|e| e.to_string())?;
    command
        .process_group(0)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PATH", STEP_PATH);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let (stderr, stderr_closed) = stderr_tail(child.stderr.take());
    let document = capture(child.stdout.take());
    let write_error = match write_op(child.stdin.take(), &json) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Some(e.to_string()),
        _ => None,
    };
    let status = child.wait();
    let deadline = Instant::now() + OUTPUT_GRACE;
    // Never sent on: it disconnects once the pipe closes.
    let _ = stderr_closed.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    let mut tail = mem::take(&mut *lock(&stderr));
    if let Some(error) = write_error {
        keep(&mut tail, (OutputStream::Stderr, error));
    }
    let status = match status {
        Ok(status) => status,
        Err(e) => return Err(query_error(&e.to_string(), tail)),
    };
    let stdout = match document.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(stdout)) => stdout,
        Ok(Err(e)) => return Err(query_error(&e, tail)),
        Err(_) => return Err(query_error("the query's stdout did not close", tail)),
    };
    match gate_outcome(status.code(), status.signal(), Vec::new()) {
        StepOutcome::GateSkipped { reason } => Ok(Captured::Skipped(reason)),
        StepOutcome::Done => String::from_utf8(stdout)
            .map(Captured::Document)
            .map_err(|_| query_error("the query's stdout is not UTF-8", tail)),
        _ => {
            let ended = match (status.code(), status.signal()) {
                (Some(code), _) => format!("the query exited {code}"),
                (None, Some(signal)) => format!("the query was killed by signal {signal}"),
                (None, None) => "the query ended with no status".to_owned(),
            };
            Err(query_error(&ended, tail))
        }
    }
}

/// Drains a query's stderr `pipe` on a new thread into the tail it
/// returns, which [`keep`] bounds as each line is read, so no more than its
/// last lines are ever held. The receiver is never sent on: it disconnects
/// once the pipe closes, or at once with no `pipe`.
fn stderr_tail<R: Read + Send + 'static>(
    pipe: Option<R>,
) -> (Arc<Mutex<VecDeque<String>>>, Receiver<()>) {
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let (closed, closing) = mpsc::channel::<()>();
    let kept = Arc::clone(&tail);
    drain_into(pipe, OutputStream::Stderr, move |line| {
        // Moved in so it is dropped with this closure, when the pipe closes.
        let _closed = &closed;
        keep(&mut lock(&kept), line);
        true
    });
    (tail, closing)
}

/// Reads `pipe` to its end on a new thread and sends its bytes once, or an
/// error once they pass [`QUERY_STDOUT_CAP`]: no more than the cap and a
/// byte is ever held, and the rest is read past so the launch never blocks
/// writing it.
fn capture<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<Result<Vec<u8>, String>> {
    let (sender, document) = mpsc::channel();
    let Some(pipe) = pipe else {
        let _ = sender.send(Err("the query has no stdout".to_owned()));
        return document;
    };
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut pipe = pipe.take(QUERY_STDOUT_CAP as u64 + 1);
        let result = match pipe.read_to_end(&mut bytes) {
            Err(e) => Err(e.to_string()),
            Ok(_) if bytes.len() > QUERY_STDOUT_CAP => {
                let _ = io::copy(&mut pipe.into_inner(), &mut io::sink());
                Err(format!(
                    "the query wrote more than {QUERY_STDOUT_CAP} bytes of stdout"
                ))
            }
            Ok(_) => Ok(bytes),
        };
        let _ = sender.send(result);
    });
    document
}

/// `error` then the stderr `tail`, one per line.
fn query_error(error: &str, tail: VecDeque<String>) -> String {
    std::iter::once(error.to_owned())
        .chain(tail)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Writes `json` to the launch's `stdin`, then closes it so the helper
/// reads to its end.
fn write_op(stdin: Option<ChildStdin>, json: &str) -> io::Result<()> {
    let Some(mut stdin) = stdin else {
        return Err(io::Error::other("the launch has no stdin"));
    };
    stdin.write_all(json.as_bytes())
}

/// Whether the helper is installed: [`helper_installed_in`] this
/// process's `APPIMAGE`, [`PKEXEC`], [`HELPER`] and [`POLKIT_POLICY`] (D183).
pub fn helper_installed() -> bool {
    helper_installed_in(
        env::var_os("APPIMAGE").as_deref(),
        &[
            Path::new(PKEXEC),
            Path::new(HELPER),
            Path::new(POLKIT_POLICY),
        ],
    )
}

/// Whether the helper counts as installed: never when `appimage`, the
/// `APPIMAGE` variable, is set, whatever its value, and otherwise only when
/// every one of `paths` is; see [`installed_at`]. An AppImage would show
/// its own commands on the Gate while root runs the installed helper's,
/// so it degrades even with the package installed (D10, D183).
pub(super) fn helper_installed_in(appimage: Option<&OsStr>, paths: &[&Path]) -> bool {
    appimage.is_none() && installed_at(paths)
}

/// Whether every one of `paths` is a regular file owned by root. A path
/// that is missing, cannot be stat'ed, or is a symlink is not: it is read
/// through [`fs::symlink_metadata`], so a symlink is never followed.
fn installed_at(paths: &[&Path]) -> bool {
    paths.iter().all(|path| {
        fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file() && meta.uid() == 0)
    })
}

/// How long a Gate waits for the user's Skip or Authenticate before it
/// ends [`GateSkipReason::TimedOut`] with nothing launched, so a Run left
/// at "Waiting on you" frees its Run and Scan slots. Ten minutes: long
/// enough to read the card and find a password, short enough that a
/// forgotten window does not block Scans for the rest of the session. It
/// is measured on the monotonic clock, so time the machine spends
/// suspended does not count.
pub const GATE_WAIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// How an open wait on a Gate ended; see [`GateWait::await_answer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitEnd {
    /// The user answered.
    Answered(GateDecision),
    /// The Run was asked to stop first.
    Stopped,
    /// No answer came within the wait's timeout.
    TimedOut,
}

/// The Gate a Run is waiting on, if any, and the answer accepted for it.
/// The Run opens a wait with [`GateWait::begin_wait`], then waits for its
/// end with [`GateWait::await_answer`], which closes it;
/// [`RunSession::answer_gate`](super::RunSession::answer_gate) answers it.
///
/// It also holds whether the user approved every Gate of the Run on the
/// Review sheet (D285): then the Run opens no wait while the approval
/// stands, and a polkit dialog dismissed or denied withdraws it.
#[derive(Debug)]
pub struct GateWait {
    open: Mutex<Option<Wait>>,
    approved: AtomicBool,
    /// How long each wait lasts unanswered: [`GATE_WAIT_TIMEOUT`] outside
    /// tests.
    timeout: Duration,
}

impl Default for GateWait {
    fn default() -> Self {
        Self::with_timeout(GATE_WAIT_TIMEOUT)
    }
}

/// One open wait on a Gate.
#[derive(Debug)]
struct Wait {
    /// The Step the Run is waiting on.
    step: StepId,
    /// Whether an answer was accepted for this wait, taken or not.
    answered: bool,
    /// The accepted answer, until the Run takes it.
    decision: Option<GateDecision>,
}

impl GateWait {
    /// A wait whose Gates each time out after `timeout` unanswered.
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            open: Mutex::new(None),
            approved: AtomicBool::new(false),
            timeout,
        }
    }

    /// How long each wait lasts unanswered.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Records that the user approved every Gate of the Run before it
    /// started, so each one launches without waiting for an answer.
    pub fn approve_all(&self) {
        self.approved.store(true, Ordering::SeqCst);
    }

    /// Withdraws the approval [`GateWait::approve_all`] gave, so every
    /// later Gate waits for its own answer again.
    pub fn withdraw_approval(&self) {
        self.approved.store(false, Ordering::SeqCst);
    }

    /// Whether every Gate of the Run is approved and launches unasked.
    pub fn approved(&self) -> bool {
        self.approved.load(Ordering::SeqCst)
    }

    /// Opens a wait on `step`, replacing any earlier one. The Run opens
    /// one only when the helper is installed (D187).
    pub fn begin_wait(&self, step: StepId) {
        *lock(&self.open) = Some(Wait {
            step,
            answered: false,
            decision: None,
        });
    }

    /// Waits for the open wait to end, polling `stop_requested`, then the
    /// answer, every [`POLL_INTERVAL`], and closes it however it ends, so
    /// a later answer is never accepted.
    ///
    /// A Stop wins over an answer seen in the same poll. Once
    /// [`GateWait::timeout`] has passed since the call, the wait is closed
    /// under its lock: an answer accepted before that still counts, and
    /// none is accepted after, so an Authenticate the user saw accepted is
    /// never dropped for a timeout.
    pub fn await_answer(&self, stop_requested: &dyn Fn() -> bool) -> WaitEnd {
        let deadline = Instant::now() + self.timeout;
        loop {
            if stop_requested() {
                self.end_wait();
                return WaitEnd::Stopped;
            }
            if let Some(decision) = self.take_decision() {
                self.end_wait();
                return WaitEnd::Answered(decision);
            }
            if Instant::now() >= deadline {
                let decision = lock(&self.open)
                    .take()
                    .and_then(|mut wait| wait.decision.take());
                return decision.map_or(WaitEnd::TimedOut, WaitEnd::Answered);
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    /// The answer accepted for the open wait, once: later calls return
    /// `None`, and the wait stays answered. Never blocks.
    pub fn take_decision(&self) -> Option<GateDecision> {
        lock(&self.open)
            .as_mut()
            .and_then(|wait| wait.decision.take())
    }

    /// Closes the open wait, if any, so no later answer is accepted.
    pub fn end_wait(&self) {
        *lock(&self.open) = None;
    }

    /// Accepts `decision` and returns `true` only when the open wait is on
    /// `step` and has no accepted answer yet.
    pub fn answer(&self, step: StepId, decision: GateDecision) -> bool {
        match lock(&self.open).as_mut() {
            Some(wait) if wait.step == step && !wait.answered => {
                wait.answered = true;
                wait.decision = Some(decision);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::super::exec::STDERR_TAIL_LINES;
    use super::*;

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("leteo-gate-{}-{n}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A regular file in `scratch` that root does not own.
    fn user_file(scratch: &Scratch) -> PathBuf {
        let path = scratch.0.join("file");
        fs::write(&path, b"").unwrap();
        if fs::metadata(&path).unwrap().uid() == 0 {
            // Run as root: hand the file to `nobody`.
            std::os::unix::fs::chown(&path, Some(65534), None).unwrap();
        }
        path
    }

    /// A root-owned regular file on this machine, if one of a few common
    /// ones is.
    fn root_file() -> Option<&'static Path> {
        ["/etc/passwd", "/etc/hostname", "/usr/bin/env", "/bin/sh"]
            .into_iter()
            .map(Path::new)
            .find(|path| {
                fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.uid() == 0)
            })
    }

    /// A pipe that yields `lines` numbered lines, then blocks until
    /// `release` is dropped, then ends.
    struct HeldPipe {
        pending: io::Cursor<Vec<u8>>,
        written: Option<mpsc::Sender<()>>,
        release: Receiver<()>,
    }

    impl Read for HeldPipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.pending.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            // Every line was read: say so, then wait to be let go.
            self.written.take();
            let _ = self.release.recv();
            Ok(0)
        }
    }

    /// The Step the waits below are on.
    fn step() -> StepId {
        serde_json::from_value(4.into()).unwrap()
    }

    #[test]
    fn an_unanswered_wait_times_out_closed_so_a_late_answer_is_refused() {
        let wait = GateWait::with_timeout(Duration::from_millis(60));
        wait.begin_wait(step());
        let started = Instant::now();
        assert_eq!(wait.await_answer(&|| false), WaitEnd::TimedOut);
        assert!(started.elapsed() >= Duration::from_millis(60));
        assert!(!wait.answer(step(), GateDecision::Authenticate));
    }

    #[test]
    fn an_answer_before_the_timeout_ends_the_wait_with_it() {
        let wait = Arc::new(GateWait::with_timeout(Duration::from_secs(30)));
        wait.begin_wait(step());
        let answering = Arc::clone(&wait);
        let answerer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            assert!(answering.answer(step(), GateDecision::Skip));
        });
        assert_eq!(
            wait.await_answer(&|| false),
            WaitEnd::Answered(GateDecision::Skip)
        );
        answerer.join().unwrap();
        assert!(!wait.answer(step(), GateDecision::Authenticate), "closed");
    }

    #[test]
    fn an_answer_accepted_when_the_timeout_passes_still_counts() {
        let wait = GateWait::with_timeout(Duration::ZERO);
        wait.begin_wait(step());
        assert!(wait.answer(step(), GateDecision::Authenticate));
        assert_eq!(
            wait.await_answer(&|| false),
            WaitEnd::Answered(GateDecision::Authenticate)
        );
    }

    #[test]
    fn a_stop_ends_the_wait_at_once_before_any_answer_or_timeout() {
        let wait = GateWait::with_timeout(Duration::from_secs(30));
        wait.begin_wait(step());
        assert!(wait.answer(step(), GateDecision::Authenticate));
        let started = Instant::now();
        assert_eq!(wait.await_answer(&|| true), WaitEnd::Stopped);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(wait.take_decision(), None, "closed");
    }

    #[test]
    fn a_default_wait_times_out_after_ten_minutes() {
        assert_eq!(GateWait::default().timeout(), Duration::from_secs(600));
        assert_eq!(GATE_WAIT_TIMEOUT, Duration::from_secs(600));
    }

    #[test]
    fn a_query_stderr_tail_holds_only_the_last_lines_while_the_pipe_is_open() {
        let (release, released) = mpsc::channel();
        let (written, all_written) = mpsc::channel::<()>();
        let text: String = (0..1000).map(|n| format!("line {n}\n")).collect();
        let pipe = HeldPipe {
            pending: io::Cursor::new(text.into_bytes()),
            written: Some(written),
            release: released,
        };

        let (tail, closed) = stderr_tail(Some(pipe));
        assert!(all_written.recv().is_err(), "never sent on");
        let held: Vec<String> = lock(&tail).iter().cloned().collect();
        let expected: Vec<String> = (980..1000).map(|n| format!("line {n}")).collect();
        assert_eq!(held, expected, "the pipe is still open");
        assert!(matches!(closed.try_recv(), Err(mpsc::TryRecvError::Empty)));

        drop(release);
        assert!(closed.recv().is_err(), "disconnects once the pipe closes");
        assert_eq!(lock(&tail).len(), STDERR_TAIL_LINES);
    }

    #[test]
    fn a_missing_stderr_pipe_has_an_empty_tail_already_closed() {
        let (tail, closed) = stderr_tail(None::<io::Empty>);
        assert!(closed.recv().is_err());
        assert!(lock(&tail).is_empty());
    }

    #[test]
    fn gate_command_is_pkexec_without_its_internal_agent_then_the_helper() {
        let command = gate_command();
        assert_eq!(command.get_program(), OsStr::new(PKEXEC));
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            [OsStr::new("--disable-internal-agent"), OsStr::new(HELPER)]
        );
    }

    #[test]
    fn a_missing_path_is_not_installed() {
        let scratch = Scratch::new();
        assert!(!installed_at(&[&scratch.0.join("missing")]));
    }

    #[test]
    fn a_symlink_is_not_installed() {
        let scratch = Scratch::new();
        let link = scratch.0.join("link");
        // A symlink to a root-owned file when there is one, so only the
        // symlink itself can make the probe fail.
        let target = root_file().map_or_else(|| user_file(&scratch), Path::to_path_buf);
        symlink(&target, &link).unwrap();
        assert!(!installed_at(&[&link]));
    }

    #[test]
    fn a_file_root_does_not_own_is_not_installed() {
        let scratch = Scratch::new();
        assert!(!installed_at(&[&user_file(&scratch)]));
    }

    #[test]
    fn a_directory_is_not_installed() {
        let scratch = Scratch::new();
        assert!(!installed_at(&[&scratch.0]));
        assert!(!installed_at(&[Path::new("/")]));
    }

    #[test]
    fn a_root_owned_regular_file_is_installed_only_with_every_path() {
        let Some(root) = root_file() else {
            eprintln!("no root-owned regular file found; skipped");
            return;
        };
        let scratch = Scratch::new();
        assert!(installed_at(&[root]));
        assert!(installed_at(&[root, root]));
        assert!(!installed_at(&[root, &scratch.0.join("missing")]));
        assert!(!installed_at(&[&scratch.0.join("missing"), root]));
    }

    #[test]
    fn an_appimage_is_never_installed_even_with_every_path() {
        let Some(root) = root_file() else {
            eprintln!("no root-owned regular file found; skipped");
            return;
        };
        for appimage in ["/tmp/Leteo.AppImage", ""] {
            assert!(!helper_installed_in(
                Some(OsStr::new(appimage)),
                &[root, root, root]
            ));
        }
    }

    #[test]
    fn a_missing_policy_file_is_not_installed() {
        let Some(root) = root_file() else {
            eprintln!("no root-owned regular file found; skipped");
            return;
        };
        let scratch = Scratch::new();
        assert!(!helper_installed_in(
            None,
            &[root, root, &scratch.0.join("missing")]
        ));
    }

    #[test]
    fn three_root_owned_files_outside_an_appimage_are_installed() {
        let Some(root) = root_file() else {
            eprintln!("no root-owned regular file found; skipped");
            return;
        };
        assert!(helper_installed_in(None, &[root, root, root]));
    }
}
