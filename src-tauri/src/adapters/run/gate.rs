//! A gated Step's launch: [`PKEXEC`] running the installed [`HELPER`], and
//! the probe that tells whether both are installed with [`POLKIT_POLICY`]
//! outside an AppImage. Never a shell, and never `pkexec` with the Step's
//! own tool: the helper reads the operation it runs on its stdin.

use std::collections::VecDeque;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread;

use leteo_core::domain::{
    gate_outcome, GateDecision, OutputStream, PrivilegedOp, RunEvent, StepId, StepOutcome, HELPER,
    PKEXEC, PKEXEC_ARGS, POLKIT_POLICY,
};

use super::exec::{drain, failed, keep, read_rest, Output, POLL_INTERVAL, STEP_PATH};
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

/// The Gate a Run is waiting on, if any, and the answer accepted for it.
/// The Run opens a wait with [`GateWait::begin_wait`], polls it with
/// [`GateWait::take_decision`] and closes it with [`GateWait::end_wait`];
/// [`RunSession::answer_gate`](super::RunSession::answer_gate) answers it.
#[derive(Debug, Default)]
pub struct GateWait(Mutex<Option<Wait>>);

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
    /// Opens a wait on `step`, replacing any earlier one. The Run opens
    /// one only when the helper is installed (D187).
    pub fn begin_wait(&self, step: StepId) {
        *lock(&self.0) = Some(Wait {
            step,
            answered: false,
            decision: None,
        });
    }

    /// The answer accepted for the open wait, once: later calls return
    /// `None`, and the wait stays answered. Never blocks.
    pub fn take_decision(&self) -> Option<GateDecision> {
        lock(&self.0).as_mut().and_then(|wait| wait.decision.take())
    }

    /// Closes the open wait, if any, so no later answer is accepted.
    pub fn end_wait(&self) {
        *lock(&self.0) = None;
    }

    /// Accepts `decision` and returns `true` only when the open wait is on
    /// `step` and has no accepted answer yet.
    pub fn answer(&self, step: StepId, decision: GateDecision) -> bool {
        match lock(&self.0).as_mut() {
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
