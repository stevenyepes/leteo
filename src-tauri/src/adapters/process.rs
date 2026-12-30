//! Runs a tool with a deadline and an optional cancel flag.
//!
//! The tool runs by absolute path, with a fixed argv, no shell, stdin closed
//! and `LC_ALL=C.UTF-8`, so its labels and numbers are in the English shape
//! the parsers read whatever the user's locale (D222). Its stdout comes back
//! as text, unparsed: what it means is for the caller, and in the end
//! `leteo_core`, to decide.

use std::fmt;
use std::io::{self, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::tool_env::moving_vars;

/// The only `PATH` a Step sees, so a bare program name in its argv finds
/// the system's program and nothing earlier on the user's `PATH`. It is one
/// directory: a Scan offers a tool's own command only when the tool is in it.
pub const STEP_PATH: &str = "/usr/bin";

/// How often [`run`] checks whether the tool has exited or been cancelled.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Why a tool run by [`run`] produced no output.
#[derive(Debug)]
pub enum ToolError {
    /// The tool could not be started, or its output could not be read.
    Spawn {
        /// The tool's name, e.g. `findmnt`.
        tool: &'static str,
        /// The error from starting it or reading from it.
        source: io::Error,
    },
    /// The tool ran and exited unsuccessfully.
    Failed {
        /// The tool's name, e.g. `lsblk`.
        tool: &'static str,
        /// How it exited.
        status: ExitStatus,
        /// What it wrote to stderr, lossily decoded and trimmed.
        stderr: String,
    },
    /// The tool did not exit before its deadline and was killed.
    TimedOut {
        /// The tool's name.
        tool: &'static str,
        /// The deadline it missed.
        timeout: Duration,
    },
    /// The tool's stdout was not UTF-8.
    NotUtf8 {
        /// The tool's name.
        tool: &'static str,
    },
    /// The cancel flag was set before the tool finished, and it was killed.
    Cancelled {
        /// The tool's name.
        tool: &'static str,
    },
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn { tool, source } => write!(f, "could not run {tool}: {source}"),
            Self::Failed {
                tool,
                status,
                stderr,
            } => {
                match status.code() {
                    Some(code) => write!(f, "{tool} exited with status {code}")?,
                    None => write!(f, "{tool} was stopped ({status})")?,
                }
                if stderr.is_empty() {
                    Ok(())
                } else {
                    write!(f, ": {stderr}")
                }
            }
            Self::TimedOut { tool, timeout } => {
                write!(f, "{tool} did not finish within ")?;
                if timeout.subsec_millis() == 0 && timeout.as_secs() > 0 {
                    write!(f, "{} s", timeout.as_secs())
                } else {
                    write!(f, "{} ms", timeout.as_millis())
                }
            }
            Self::NotUtf8 { tool } => write!(f, "{tool} printed output that is not UTF-8"),
            Self::Cancelled { tool } => write!(f, "{tool} was cancelled"),
        }
    }
}

impl std::error::Error for ToolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } => Some(source),
            Self::Failed { .. }
            | Self::TimedOut { .. }
            | Self::NotUtf8 { .. }
            | Self::Cancelled { .. } => None,
        }
    }
}

/// Runs `program` with `args` and returns its stdout, giving up after
/// `timeout` or as soon as `cancel` is seen set; see [`run_command`].
///
/// # Errors
///
/// Those of [`run_command`].
pub fn run(
    tool: &'static str,
    program: &str,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String, ToolError> {
    run_command(tool, tool_command(program, args), timeout, cancel)
}

/// Runs `command`, whose working directory and environment the caller may
/// have set, and returns its stdout, giving up after `timeout` or as soon as
/// `cancel` is seen set.
///
/// It is run directly, never through a shell, with stdin closed and
/// `LC_ALL=C.UTF-8`, which glibc reads as C, so `LANGUAGE` is ignored. Each
/// pipe is drained on its own thread, so a large output cannot stall the tool
/// on a full pipe buffer. The cancel flag is checked every
/// [`POLL_INTERVAL`] while the tool runs. A tool that misses the deadline or
/// is cancelled is killed and reaped only if it has already died: a process
/// stuck in uninterruptible sleep may never exit, so nothing here blocks on
/// it or on its readers.
///
/// # Errors
///
/// A [`ToolError`] when the tool cannot be started, exits unsuccessfully,
/// misses its deadline, is cancelled or prints non-UTF-8.
pub fn run_command(
    tool: &'static str,
    mut command: Command,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String, ToolError> {
    let deadline = Instant::now() + timeout;
    let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
    let mut child = command
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| ToolError::Spawn { tool, source })?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = loop {
        let error = match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if cancelled() => ToolError::Cancelled { tool },
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(
                    POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())),
                );
                continue;
            }
            Ok(None) => ToolError::TimedOut { tool, timeout },
            Err(source) => ToolError::Spawn { tool, source },
        };
        // Best effort: the error that matters is the one returned below.
        let _ = child.kill();
        let _ = child.try_wait();
        return Err(error);
    };
    let stdout = collect(tool, &stdout, deadline, timeout)?;
    let stderr = collect(tool, &stderr, deadline, timeout)?;
    if !status.success() {
        return Err(ToolError::Failed {
            tool,
            status,
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        });
    }
    String::from_utf8(stdout).map_err(|_| ToolError::NotUtf8 { tool })
}

/// Reads `pipe` to its end on a new thread and sends back what it read.
fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = mpsc::channel();
    match pipe {
        Some(mut pipe) => {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                // The receiver is gone only if `run` already gave up.
                let _ = sender.send(pipe.read_to_end(&mut bytes).map(|_| bytes));
            });
        }
        None => {
            let _ = sender.send(Ok(Vec::new()));
        }
    }
    receiver
}

/// Waits for a [`drain`] thread's bytes until `deadline`.
fn collect(
    tool: &'static str,
    receiver: &Receiver<io::Result<Vec<u8>>>,
    deadline: Instant,
    timeout: Duration,
) -> Result<Vec<u8>, ToolError> {
    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(read) => read.map_err(|source| ToolError::Spawn { tool, source }),
        Err(RecvTimeoutError::Timeout) => Err(ToolError::TimedOut { tool, timeout }),
        Err(RecvTimeoutError::Disconnected) => Err(ToolError::Spawn {
            tool,
            source: io::Error::other("its output could not be read"),
        }),
    }
}

/// `program` with `args`, in [`run`]'s environment.
fn tool_command(program: &str, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    command.args(args).env("LC_ALL", "C.UTF-8");
    for var in moving_vars(program) {
        command.env_remove(var);
    }
    command
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn a_podman_probe_follows_no_remote_service() {
        let removed: Vec<_> = tool_command("/usr/bin/podman", &["system", "df"])
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(var, _)| var.to_owned())
            .collect();
        for var in ["CONTAINER_HOST", "CONTAINER_CONNECTION"] {
            assert!(removed.contains(&var.into()), "{removed:?}");
        }
        assert_eq!(tool_command("/usr/bin/df", &[]).get_envs().count(), 1);
    }

    #[test]
    fn spawn_error_names_the_tool() {
        let e = ToolError::Spawn {
            tool: "findmnt",
            source: io::Error::new(io::ErrorKind::NotFound, "no such file"),
        };
        assert_eq!(e.to_string(), "could not run findmnt: no such file");
        assert!(std::error::Error::source(&e).is_some());
    }

    #[test]
    fn failed_error_names_the_tool_status_and_stderr() {
        let e = ToolError::Failed {
            tool: "lsblk",
            status: ExitStatus::from_raw(1 << 8),
            stderr: "lsblk: failed to access sysfs directory".to_string(),
        };
        assert_eq!(
            e.to_string(),
            "lsblk exited with status 1: lsblk: failed to access sysfs directory"
        );
    }

    #[test]
    fn failed_error_without_stderr_ends_at_the_status() {
        let e = ToolError::Failed {
            tool: "findmnt",
            status: ExitStatus::from_raw(2 << 8),
            stderr: String::new(),
        };
        assert_eq!(e.to_string(), "findmnt exited with status 2");
    }

    #[test]
    fn failed_error_by_signal_names_the_tool() {
        let e = ToolError::Failed {
            tool: "lsblk",
            status: ExitStatus::from_raw(9),
            stderr: String::new(),
        };
        let message = e.to_string();
        assert!(message.starts_with("lsblk was stopped ("), "{message}");
    }

    #[test]
    fn not_utf8_error_names_the_tool() {
        let e = ToolError::NotUtf8 { tool: "findmnt" };
        assert_eq!(e.to_string(), "findmnt printed output that is not UTF-8");
    }

    #[test]
    fn timed_out_error_names_the_tool_and_the_deadline() {
        let e = ToolError::TimedOut {
            tool: "findmnt",
            timeout: Duration::from_secs(10),
        };
        assert_eq!(e.to_string(), "findmnt did not finish within 10 s");
        assert!(std::error::Error::source(&e).is_none());
    }

    #[test]
    fn timed_out_error_below_a_second_reads_in_milliseconds() {
        let e = ToolError::TimedOut {
            tool: "lsblk",
            timeout: Duration::from_millis(200),
        };
        assert_eq!(e.to_string(), "lsblk did not finish within 200 ms");
    }

    #[test]
    fn cancelled_error_names_the_tool() {
        let e = ToolError::Cancelled { tool: "pacman" };
        assert_eq!(e.to_string(), "pacman was cancelled");
        assert!(std::error::Error::source(&e).is_none());
    }

    #[test]
    fn a_tool_that_outlives_its_deadline_times_out() {
        let started = Instant::now();
        let result = run(
            "sleep",
            "/usr/bin/sleep",
            &["5"],
            Duration::from_millis(200),
            None,
        );
        let elapsed = started.elapsed();
        assert!(
            matches!(result, Err(ToolError::TimedOut { tool: "sleep", .. })),
            "{result:?}"
        );
        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    }

    #[test]
    fn a_set_cancel_flag_stops_the_tool_well_before_its_deadline() {
        let cancel = AtomicBool::new(true);
        let started = Instant::now();
        let result = run(
            "sleep",
            "/usr/bin/sleep",
            &["5"],
            Duration::from_secs(10),
            Some(&cancel),
        );
        let elapsed = started.elapsed();
        assert!(
            matches!(result, Err(ToolError::Cancelled { tool: "sleep" })),
            "{result:?}"
        );
        assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
    }

    #[test]
    fn an_unset_cancel_flag_lets_the_tool_finish() {
        let cancel = AtomicBool::new(false);
        let result = run(
            "echo",
            "/usr/bin/echo",
            &["leteo"],
            Duration::from_secs(5),
            Some(&cancel),
        );
        assert_eq!(result.expect("echo failed"), "leteo\n");
    }

    #[test]
    fn a_quick_tool_returns_its_stdout() {
        let result = run(
            "echo",
            "/usr/bin/echo",
            &["leteo"],
            Duration::from_secs(5),
            None,
        );
        assert_eq!(result.expect("echo failed"), "leteo\n");
    }

    #[test]
    fn the_tool_runs_in_the_c_utf8_locale() {
        let result = run(
            "printenv",
            "/usr/bin/printenv",
            &["LC_ALL"],
            Duration::from_secs(5),
            None,
        );
        assert_eq!(result.expect("printenv failed"), "C.UTF-8\n");
    }

    #[test]
    fn a_large_output_is_drained_without_deadlock() {
        let result = run(
            "head",
            "/usr/bin/head",
            &["-c", "1000000", "/dev/zero"],
            Duration::from_secs(5),
            None,
        );
        assert_eq!(result.expect("head failed").len(), 1_000_000);
    }

    #[test]
    fn a_failing_tool_reports_its_status() {
        let result = run("false", "/usr/bin/false", &[], Duration::from_secs(5), None);
        assert!(
            matches!(result, Err(ToolError::Failed { tool: "false", .. })),
            "{result:?}"
        );
    }
}
