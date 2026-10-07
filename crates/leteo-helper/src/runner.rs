//! Runs an op's argvs, one child at a time, behind the [`Runner`] port so that
//! the `&&` loop can be tested with a fake.
//!
//! [`OpRunner`] runs each argv by its absolute path, with no shell, an
//! environment holding only `PATH`, `LC_ALL=C` and `HOME=/root`, a null stdin
//! and `/` as its working directory. It has no deadline: pacman and snapper
//! may take long. The loop that stops at the first failure records each
//! child's status, and never makes it the helper's exit code.
//!
//! The child's stdout and stderr are pipes the helper owns, never the
//! caller's. The helper relays them live to its own stdout and stderr, and
//! when the caller's end is gone it keeps reading and drops what it reads. So
//! a caller that crashes or closes its pipe never kills a root tool with
//! `SIGPIPE`, part way through a pacman transaction say: the helper ignores
//! `SIGPIPE`, as every Rust program does, and its child never writes to the
//! dead pipe.

use std::io::{self, PipeReader, Read, Write};
use std::os::unix::prelude::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::exit::Exit;
use crate::system::CHILD_PATH;

/// The `HOME` every op child gets, in place of the caller's: the Docker CLI
/// reads its config from `$HOME/.docker`.
const CHILD_HOME: &str = "/root";
/// How long, once a child has exited, its output may still take to be
/// relayed. A process it left behind may hold its pipes open for ever, so the
/// helper stops waiting after this and leaves that relay running.
const RELAY_GRACE: Duration = Duration::from_secs(2);
/// The size of each read a relay makes.
const RELAY_CHUNK: usize = 8 * 1024;

/// Runs one op argv to completion, streaming its output. The real one is
/// [`OpRunner`]; tests inject a fake that records its argvs.
pub trait Runner {
    /// Runs `argv`, whose first element is the tool's absolute path, and
    /// waits for it to exit.
    ///
    /// # Errors
    ///
    /// An [`io::Error`] when the argv could not be spawned: the tool is
    /// missing or not executable, or the argv is not one this runner accepts.
    fn run(&mut self, argv: &[String]) -> io::Result<ExitStatus>;
}

/// The [`Runner`] that really runs an op's argvs, as root.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpRunner;

impl Runner for OpRunner {
    fn run(&mut self, argv: &[String]) -> io::Result<ExitStatus> {
        relayed(argv, io::stdout(), io::stderr())
    }
}

/// Runs `argv` with its stdout and stderr relayed to `out` and `err`, and
/// waits for it to exit.
///
/// Both relays start before the child does, so a thread that cannot be
/// created stops the argv before it runs. Once the child has exited, the
/// relays get [`RELAY_GRACE`] to pass on what is left in the pipes.
///
/// # Errors
///
/// An [`io::Error`] when the argv is not one [`op_command`] accepts, or a pipe,
/// a relay thread or the child could not be created. Nothing ran then.
fn relayed(
    argv: &[String],
    out: impl Write + Send + 'static,
    err: impl Write + Send + 'static,
) -> io::Result<ExitStatus> {
    let mut command = op_command(argv)?;
    let (out_reader, out_writer) = io::pipe()?;
    let (err_reader, err_writer) = io::pipe()?;
    let out_done = spawn_relay(out_reader, out)?;
    let err_done = spawn_relay(err_reader, err)?;
    command.stdout(out_writer).stderr(err_writer);
    let spawned = command.spawn();
    // Closes the helper's copies of the write ends, so that each relay sees
    // the end of its pipe once the child and anything it started close theirs.
    drop(command);
    let status = spawned?.wait();
    let deadline = Instant::now() + RELAY_GRACE;
    for done in [out_done, err_done] {
        let _ = done.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
    status
}

/// Starts a thread that [`relay`]s `from` to `to`. The receiver hears from it
/// once `from` has ended.
fn spawn_relay(from: PipeReader, to: impl Write + Send + 'static) -> io::Result<Receiver<()>> {
    let (done, finished) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        relay(from, to);
        let _ = done.send(());
    })?;
    Ok(finished)
}

/// Copies `from` to `to` until `from` ends, flushing after each read so the
/// output streams live. After the first error writing to `to`, the rest of
/// `from` is still read, and dropped: the child writing to `from` must never
/// see a closed pipe.
fn relay(mut from: impl Read, mut to: impl Write) {
    let mut buffer = [0; RELAY_CHUNK];
    let mut open = true;
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        if open {
            open = to.write_all(&buffer[..n]).and_then(|()| to.flush()).is_ok();
        }
    }
}

/// The [`Command`] for `argv`, not yet spawned, with no stdout or stderr set:
/// [`relayed`] gives it its pipes.
///
/// The child gets an empty environment but for `PATH`, `LC_ALL=C` and
/// `HOME=/root`, a null stdin, and `/` as its working directory. An empty
/// argv, or one whose program is not an absolute path, is an
/// [`io::ErrorKind::InvalidInput`] error: nothing is looked up through
/// `PATH`.
fn op_command(argv: &[String]) -> io::Result<Command> {
    let Some((program, args)) = argv.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the argv is empty",
        ));
    };
    if !Path::new(program).is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{program} is not an absolute path"),
        ));
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("PATH", CHILD_PATH)
        .env("LC_ALL", "C")
        .env("HOME", CHILD_HOME)
        .current_dir("/")
        .stdin(Stdio::null());
    Ok(command)
}

/// How an op's argvs ran.
#[derive(Debug)]
pub(crate) struct Execution {
    /// `Ok`, `OpFailed` or `ToolMissing`. Never built from a child's code.
    pub(crate) exit: Exit,
    /// One entry per argv that was started: its exit code, or `None` when a
    /// signal killed it.
    pub(crate) statuses: Vec<Option<i32>>,
    /// `None` for `Ok`, otherwise the tool and how it failed.
    pub(crate) reason: Option<String>,
}

/// Runs `argvs` through `runner` in order, with `&&` semantics: the first
/// argv that cannot be spawned (`ToolMissing`) or does not exit 0
/// (`OpFailed`) stops the run, and the argvs after it never run.
///
/// Before each argv, writes `leteo-helper: $ <argv joined by spaces>` to
/// `stderr`. A write error is ignored: the op runs whether or not anyone
/// reads its log.
pub(crate) fn execute(
    argvs: &[Vec<String>],
    runner: &mut dyn Runner,
    stderr: &mut dyn Write,
) -> Execution {
    let mut statuses = Vec::with_capacity(argvs.len());
    for argv in argvs {
        let _ = writeln!(stderr, "leteo-helper: $ {}", argv.join(" "));
        let tool = argv.first().map_or("an empty argv", String::as_str);
        let status = match runner.run(argv) {
            Ok(status) => status,
            Err(e) => {
                return Execution {
                    exit: Exit::ToolMissing,
                    statuses,
                    reason: Some(format!("could not run {tool}: {e}")),
                };
            }
        };
        statuses.push(status.code());
        if !status.success() {
            return Execution {
                exit: Exit::OpFailed,
                statuses,
                reason: Some(failure(tool, status)),
            };
        }
    }
    Execution {
        exit: Exit::Ok,
        statuses,
        reason: None,
    }
}

/// Says how `tool` failed: its real exit code or the signal that killed it.
fn failure(tool: &str, status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("{tool} exited with status {code}"),
        (None, Some(signal)) => format!("{tool} was killed by signal {signal}"),
        (None, None) => format!("{tool} ended with {status}"),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use leteo_core::domain::PrivilegedOp;

    use super::*;
    use crate::test_support::{exited, killed, FakeRunner};

    /// The two argvs of a real op: `paccache -r -k 1`, then
    /// `paccache -r -u -k 0`.
    fn paccache_argvs() -> Vec<Vec<String>> {
        PrivilegedOp::PaccacheTrim {
            keep: 1,
            keep_uninstalled: 0,
        }
        .commands()
    }

    /// Runs `argvs` through `runner`, and returns how they ran and what was
    /// written to stderr.
    fn execute_into_string(argvs: &[Vec<String>], runner: &mut dyn Runner) -> (Execution, String) {
        let mut stderr = Vec::new();
        let execution = execute(argvs, runner, &mut stderr);
        (execution, String::from_utf8(stderr).unwrap())
    }

    /// A shared stderr buffer, so a runner can see what was written before it
    /// was called.
    #[derive(Clone, Default)]
    struct SharedStderr(Rc<RefCell<Vec<u8>>>);

    impl Write for SharedStderr {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A runner that succeeds, and records the stderr written so far each
    /// time it is called.
    struct StderrSnoop {
        stderr: SharedStderr,
        seen: Vec<String>,
    }

    impl Runner for StderrSnoop {
        fn run(&mut self, _argv: &[String]) -> io::Result<ExitStatus> {
            let written = self.stderr.0.borrow().clone();
            self.seen.push(String::from_utf8(written).unwrap());
            Ok(exited(0))
        }
    }

    /// A pipe whose reader is gone.
    struct ClosedPipe;

    impl Write for ClosedPipe {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn an_op_child_gets_a_clean_environment_and_no_shell() {
        let argv = &paccache_argvs()[0];
        let command = op_command(argv).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/paccache");
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(args, ["-r", "-k", "1"]);
        let mut envs: Vec<(&OsStr, Option<&OsStr>)> = command.get_envs().collect();
        envs.sort_unstable();
        let expected: [(&OsStr, Option<&OsStr>); 3] = [
            ("HOME".as_ref(), Some("/root".as_ref())),
            ("LC_ALL".as_ref(), Some("C".as_ref())),
            ("PATH".as_ref(), Some("/usr/bin:/usr/sbin".as_ref())),
        ];
        assert_eq!(envs, expected);
        assert_eq!(command.get_current_dir(), Some(Path::new("/")));
    }

    /// A writer that keeps what it is given, shared with the test.
    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Sink {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Runs `argv`, which is not an op but a harmless coreutils tool, as an
    /// op child, and returns how it exited and what it wrote to stdout and
    /// stderr.
    fn run_tool(argv: &[&str]) -> (ExitStatus, String, String) {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let (out, err) = (Sink::default(), Sink::default());
        let status = relayed(&argv, out.clone(), err.clone()).unwrap();
        (status, out.text(), err.text())
    }

    #[test]
    fn an_op_child_starts_from_an_empty_environment() {
        let (status, out, _) = run_tool(&["/usr/bin/env"]);
        assert!(status.success());
        let mut vars: Vec<&str> = out.lines().collect();
        vars.sort_unstable();
        assert_eq!(vars, ["HOME=/root", "LC_ALL=C", "PATH=/usr/bin:/usr/sbin"]);
    }

    #[test]
    fn an_op_child_has_a_null_stdin_and_runs_in_root() {
        let (status, out, _) = run_tool(&["/usr/bin/readlink", "/proc/self/fd/0"]);
        assert!(status.success());
        assert_eq!(out, "/dev/null\n");
        let (status, out, _) = run_tool(&["/usr/bin/pwd"]);
        assert!(status.success());
        assert_eq!(out, "/\n");
    }

    #[test]
    fn an_op_childs_stdout_and_stderr_are_relayed_apart() {
        let (status, out, err) = run_tool(&["/usr/bin/ls", "-d", "/", "/leteo-missing"]);
        assert_eq!(status.code(), Some(2));
        assert_eq!(out, "/\n");
        assert!(err.contains("/leteo-missing"), "{err}");
    }

    #[test]
    fn an_op_child_survives_a_caller_that_stopped_reading() {
        // 4 MiB is far more than a pipe buffer holds, so the child keeps
        // writing long after the first write to the caller failed.
        let argv: Vec<String> = ["/usr/bin/head", "-c", "4194304", "/dev/zero"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let status = relayed(&argv, ClosedPipe, ClosedPipe).unwrap();
        assert_eq!(status.signal(), None, "{status:?}");
        assert!(status.success(), "{status:?}");
    }

    #[test]
    fn relay_drains_its_input_after_the_output_closes() {
        let mut input = io::Cursor::new(vec![0_u8; 3 * RELAY_CHUNK + 1]);
        relay(&mut input, ClosedPipe);
        assert_eq!(input.position(), 3 * RELAY_CHUNK as u64 + 1);
    }

    #[test]
    fn an_op_child_is_never_looked_up_through_path() {
        let cases: [&[&str]; 3] = [&[], &["paccache", "-r"], &["usr/bin/paccache"]];
        for argv in cases {
            let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
            let result = op_command(&argv);
            assert!(
                matches!(&result, Err(e) if e.kind() == io::ErrorKind::InvalidInput),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn runs_every_command_when_each_succeeds() {
        let argvs = paccache_argvs();
        let mut runner = FakeRunner::default();
        let (execution, stderr) = execute_into_string(&argvs, &mut runner);
        assert_eq!(runner.calls, argvs);
        assert_eq!(execution.exit, Exit::Ok);
        assert_eq!(execution.statuses, [Some(0), Some(0)]);
        assert_eq!(execution.reason, None);
        assert_eq!(
            stderr,
            "leteo-helper: $ /usr/bin/paccache -r -k 1\n\
             leteo-helper: $ /usr/bin/paccache -r -u -k 0\n"
        );
    }

    #[test]
    fn stops_at_the_first_failing_command() {
        let argvs = paccache_argvs();
        let mut runner = FakeRunner::scripted([Ok(exited(1))]);
        let (execution, stderr) = execute_into_string(&argvs, &mut runner);
        assert_eq!(runner.calls, argvs[..1]);
        assert_eq!(execution.exit, Exit::OpFailed);
        assert_eq!(execution.statuses, [Some(1)]);
        assert_eq!(
            execution.reason.as_deref(),
            Some("/usr/bin/paccache exited with status 1")
        );
        assert_eq!(stderr, "leteo-helper: $ /usr/bin/paccache -r -k 1\n");
    }

    #[test]
    fn never_passes_a_child_exit_code_through() {
        let cases = [
            (exited(1), None, "exited with status 1"),
            (exited(2), None, "exited with status 2"),
            (exited(126), None, "exited with status 126"),
            (exited(127), None, "exited with status 127"),
            (killed(9), Some(9), "was killed by signal 9"),
        ];
        for (status, signal, how) in cases {
            // The second argv fails, so the first one's status is kept too.
            let mut runner = FakeRunner::scripted([Ok(exited(0)), Ok(status)]);
            let (execution, _) = execute_into_string(&paccache_argvs(), &mut runner);
            assert_eq!(execution.exit, Exit::OpFailed, "{status:?}");
            assert_eq!(execution.exit.code(), 1, "{status:?}");
            assert_eq!(execution.statuses, [Some(0), status.code()], "{status:?}");
            assert_eq!(status.signal(), signal, "{status:?}");
            assert_eq!(
                execution.reason,
                Some(format!("/usr/bin/paccache {how}")),
                "{status:?}"
            );
        }
    }

    #[test]
    fn reports_a_missing_tool() {
        let argvs = paccache_argvs();
        let mut runner = FakeRunner::scripted([Err(io::ErrorKind::NotFound.into())]);
        let (execution, stderr) = execute_into_string(&argvs, &mut runner);
        assert_eq!(runner.calls, argvs[..1]);
        assert_eq!(execution.exit, Exit::ToolMissing);
        assert_eq!(execution.statuses, []);
        let reason = execution.reason.unwrap();
        assert!(
            reason.starts_with("could not run /usr/bin/paccache: "),
            "{reason}"
        );
        assert_eq!(stderr, "leteo-helper: $ /usr/bin/paccache -r -k 1\n");
    }

    #[test]
    fn a_missing_later_tool_keeps_the_statuses_before_it() {
        let argvs = paccache_argvs();
        let mut runner = FakeRunner::scripted([
            Ok(exited(0)),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        ]);
        let (execution, _) = execute_into_string(&argvs, &mut runner);
        assert_eq!(runner.calls, argvs);
        assert_eq!(execution.exit, Exit::ToolMissing);
        assert_eq!(execution.statuses, [Some(0)]);
    }

    #[test]
    fn writes_each_command_line_before_running_it() {
        let stderr = SharedStderr::default();
        let mut runner = StderrSnoop {
            stderr: stderr.clone(),
            seen: Vec::new(),
        };
        let execution = execute(&paccache_argvs(), &mut runner, &mut stderr.clone());
        assert_eq!(execution.exit, Exit::Ok);
        assert_eq!(
            runner.seen,
            [
                "leteo-helper: $ /usr/bin/paccache -r -k 1\n",
                "leteo-helper: $ /usr/bin/paccache -r -k 1\n\
                 leteo-helper: $ /usr/bin/paccache -r -u -k 0\n",
            ]
        );
    }

    #[test]
    fn a_closed_stderr_does_not_stop_the_op() {
        let argvs = paccache_argvs();
        let mut runner = FakeRunner::default();
        let execution = execute(&argvs, &mut runner, &mut ClosedPipe);
        assert_eq!(runner.calls, argvs);
        assert_eq!(execution.exit, Exit::Ok);
        assert_eq!(execution.statuses, [Some(0), Some(0)]);
    }
}
