//! Detects the machine's Volumes by running `findmnt` and `lsblk`.
//!
//! Both tools run read-only, by absolute path, with a fixed argv and no
//! shell. Their text goes to `leteo_core` unparsed: all splitting, filtering
//! and grouping happen there.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use leteo_core::adapters::pairs::ParseError;
use leteo_core::adapters::volumes::volumes;
use leteo_core::domain::Volume;

const FINDMNT: &str = "/usr/bin/findmnt";
const FINDMNT_ARGS: [&str; 6] = [
    "-P",
    "-b",
    "-t",
    FINDMNT_SKIPPED_TYPES,
    "-o",
    "TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS,UUID,SIZE,USED,AVAIL",
];
/// Network and automount filesystem types `findmnt` must not print.
///
/// The SIZE, USED and AVAIL columns make `findmnt` call `statvfs()` on every
/// mount it prints, and on a hard NFS mount whose server is gone, or a dead
/// sshfs connection, that call can block forever. None of these types can
/// become a Volume anyway — they have no UUID, or `leteo_core` denies them —
/// so they are excluded before `findmnt` touches them. The `no` prefix
/// negates the whole comma-separated list (findmnt(8), mount(8)). This is
/// defence in depth: the core denylist still applies to whatever gets through.
const FINDMNT_SKIPPED_TYPES: &str = "nonfs,nfs4,cifs,smb3,smbfs,ncpfs,afs,ceph,glusterfs,9p,\
autofs,fuse.sshfs,fuse.rclone,fuse.s3fs,davfs";
const LSBLK: &str = "/usr/bin/lsblk";
const LSBLK_ARGS: [&str; 5] = ["-P", "-b", "-s", "-o", "NAME,KNAME,PKNAME,TYPE,PATH"];
/// How long each tool may run before detection gives up on it.
const TOOL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often [`run`] checks whether the tool has exited.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Why the Volumes of the machine could not be detected.
#[derive(Debug)]
pub enum VolumeDetectError {
    /// The tool could not be started.
    Spawn {
        /// The tool's name, e.g. `findmnt`.
        tool: &'static str,
        /// The error from starting it.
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
        after: Duration,
    },
    /// The tool's stdout was not UTF-8.
    NotUtf8 {
        /// The tool's name.
        tool: &'static str,
    },
    /// The tool's output did not parse.
    Parse(ParseError),
}

impl fmt::Display for VolumeDetectError {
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
            Self::TimedOut { tool, after } => {
                write!(f, "{tool} did not finish within ")?;
                if after.subsec_millis() == 0 && after.as_secs() > 0 {
                    write!(f, "{} s", after.as_secs())
                } else {
                    write!(f, "{} ms", after.as_millis())
                }
            }
            Self::NotUtf8 { tool } => write!(f, "{tool} printed output that is not UTF-8"),
            Self::Parse(e) => write!(f, "could not read the output of {e}"),
        }
    }
}

impl std::error::Error for VolumeDetectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } => Some(source),
            Self::Parse(e) => Some(e),
            Self::Failed { .. } | Self::TimedOut { .. } | Self::NotUtf8 { .. } => None,
        }
    }
}

impl From<ParseError> for VolumeDetectError {
    fn from(e: ParseError) -> Self {
        Self::Parse(e)
    }
}

/// Lists the Volumes mounted on this machine, flagging the one that holds
/// `$HOME` when it is set. `$HOME` is resolved through [`home_path`] first.
///
/// # Errors
///
/// A [`VolumeDetectError`] when either tool cannot be run, exits non-zero,
/// misses its deadline, prints non-UTF-8 or prints something that does not
/// parse. A failure of
/// either tool fails the whole detection, so a Volume is never reported as
/// unencrypted only because `lsblk` could not say.
pub fn detect() -> Result<Vec<Volume>, VolumeDetectError> {
    let findmnt = run("findmnt", FINDMNT, &FINDMNT_ARGS, TOOL_TIMEOUT)?;
    let lsblk = run("lsblk", LSBLK, &LSBLK_ARGS, TOOL_TIMEOUT)?;
    let home = home_path(std::env::var_os("HOME"));
    Ok(volumes(&findmnt, &lsblk, home.as_deref())?)
}

/// Resolves `raw`, the value of `$HOME`, to its canonical path, so a home
/// reached through a symlink (e.g. `/home` → `/var/home`) is matched to the
/// mount that really holds it.
///
/// When the path cannot be resolved — it does not exist, or a component is
/// unreadable — `raw` is kept verbatim, as the best guess there is.
fn home_path(raw: Option<OsString>) -> Option<PathBuf> {
    raw.map(PathBuf::from)
        .map(|home| std::fs::canonicalize(&home).unwrap_or(home))
}

/// Runs `program` with `args` and returns its stdout, giving up after
/// `timeout`.
///
/// Each pipe is drained on its own thread, so a large output cannot stall the
/// tool on a full pipe buffer. A tool that misses the deadline is killed and
/// reaped only if it has already died: a process stuck in uninterruptible
/// sleep may never exit, so nothing here blocks on it or on its readers.
fn run(
    tool: &'static str,
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<String, VolumeDetectError> {
    let deadline = Instant::now() + timeout;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| VolumeDetectError::Spawn { tool, source })?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = loop {
        let error = match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(
                    POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())),
                );
                continue;
            }
            Ok(None) => VolumeDetectError::TimedOut {
                tool,
                after: timeout,
            },
            Err(source) => VolumeDetectError::Spawn { tool, source },
        };
        // Best effort: the error that matters is the one returned below.
        let _ = child.kill();
        let _ = child.try_wait();
        return Err(error);
    };
    let stdout = collect(tool, &stdout, deadline, timeout)?;
    let stderr = collect(tool, &stderr, deadline, timeout)?;
    if !status.success() {
        return Err(VolumeDetectError::Failed {
            tool,
            status,
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        });
    }
    String::from_utf8(stdout).map_err(|_| VolumeDetectError::NotUtf8 { tool })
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
) -> Result<Vec<u8>, VolumeDetectError> {
    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(read) => read.map_err(|source| VolumeDetectError::Spawn { tool, source }),
        Err(RecvTimeoutError::Timeout) => Err(VolumeDetectError::TimedOut {
            tool,
            after: timeout,
        }),
        Err(RecvTimeoutError::Disconnected) => Err(VolumeDetectError::Spawn {
            tool,
            source: io::Error::other("its output could not be read"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn spawn_error_names_the_tool() {
        let e = VolumeDetectError::Spawn {
            tool: "findmnt",
            source: io::Error::new(io::ErrorKind::NotFound, "no such file"),
        };
        assert_eq!(e.to_string(), "could not run findmnt: no such file");
    }

    #[test]
    fn failed_error_names_the_tool_status_and_stderr() {
        let e = VolumeDetectError::Failed {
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
        let e = VolumeDetectError::Failed {
            tool: "findmnt",
            status: ExitStatus::from_raw(2 << 8),
            stderr: String::new(),
        };
        assert_eq!(e.to_string(), "findmnt exited with status 2");
    }

    #[test]
    fn failed_error_by_signal_names_the_tool() {
        let e = VolumeDetectError::Failed {
            tool: "lsblk",
            status: ExitStatus::from_raw(9),
            stderr: String::new(),
        };
        let message = e.to_string();
        assert!(message.starts_with("lsblk was stopped ("), "{message}");
    }

    #[test]
    fn not_utf8_error_names_the_tool() {
        let e = VolumeDetectError::NotUtf8 { tool: "findmnt" };
        assert_eq!(e.to_string(), "findmnt printed output that is not UTF-8");
    }

    #[test]
    fn parse_error_names_the_tool() {
        let Err(parse) = volumes("TARGET=\"/\" SIZE=\"x\"", "", None) else {
            panic!("malformed findmnt output parsed");
        };
        let e = VolumeDetectError::from(parse);
        let message = e.to_string();
        assert!(message.contains("findmnt"), "{message}");
    }

    #[test]
    fn timed_out_error_names_the_tool_and_the_deadline() {
        let e = VolumeDetectError::TimedOut {
            tool: "findmnt",
            after: Duration::from_secs(10),
        };
        assert_eq!(e.to_string(), "findmnt did not finish within 10 s");
        assert!(std::error::Error::source(&e).is_none());
    }

    #[test]
    fn timed_out_error_below_a_second_reads_in_milliseconds() {
        let e = VolumeDetectError::TimedOut {
            tool: "lsblk",
            after: Duration::from_millis(200),
        };
        assert_eq!(e.to_string(), "lsblk did not finish within 200 ms");
    }

    #[test]
    fn findmnt_skips_network_and_automount_types() {
        let i = FINDMNT_ARGS
            .iter()
            .position(|&a| a == "-t")
            .expect("findmnt has no -t argument");
        let types = FINDMNT_ARGS[i + 1];
        assert!(types.starts_with("no"), "{types}");
        assert!(!types.contains(char::is_whitespace), "{types}");
        let listed: Vec<&str> = types["no".len()..].split(',').collect();
        for fs in ["nfs", "nfs4", "cifs", "smb3", "autofs", "fuse.sshfs"] {
            assert!(listed.contains(&fs), "{fs} is not skipped: {types}");
        }
        assert!(
            listed.iter().all(|t| !t.starts_with("no")),
            "only the first type may carry the no prefix: {types}"
        );
    }

    #[test]
    fn a_tool_that_outlives_its_deadline_times_out() {
        let started = Instant::now();
        let result = run(
            "sleep",
            "/usr/bin/sleep",
            &["5"],
            Duration::from_millis(200),
        );
        let elapsed = started.elapsed();
        assert!(
            matches!(
                result,
                Err(VolumeDetectError::TimedOut { tool: "sleep", .. })
            ),
            "{result:?}"
        );
        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    }

    #[test]
    fn a_quick_tool_returns_its_stdout() {
        let result = run("echo", "/usr/bin/echo", &["leteo"], Duration::from_secs(5));
        assert_eq!(result.expect("echo failed"), "leteo\n");
    }

    #[test]
    fn a_large_output_is_drained_without_deadlock() {
        let result = run(
            "head",
            "/usr/bin/head",
            &["-c", "1000000", "/dev/zero"],
            Duration::from_secs(5),
        );
        assert_eq!(result.expect("head failed").len(), 1_000_000);
    }

    #[test]
    fn a_symlinked_home_resolves_to_its_target() {
        let dir = std::env::temp_dir().join(format!("leteo-home-{}", std::process::id()));
        let target = dir.join("var-home");
        let link = dir.join("home");
        std::fs::create_dir_all(&target).expect("could not create the target");
        std::os::unix::fs::symlink(&target, &link).expect("could not create the symlink");
        let resolved = home_path(Some(link.into_os_string()));
        let expected = std::fs::canonicalize(&target);
        std::fs::remove_dir_all(&dir).expect("could not remove the temp dir");
        assert_eq!(
            resolved,
            Some(expected.expect("could not resolve the target"))
        );
    }

    #[test]
    fn a_missing_home_is_kept_verbatim() {
        let missing = std::env::temp_dir().join(format!("leteo-missing-{}", std::process::id()));
        assert!(!missing.exists(), "{missing:?} exists");
        let resolved = home_path(Some(missing.clone().into_os_string()));
        assert_eq!(resolved, Some(missing));
    }

    #[test]
    fn an_unset_home_stays_unset() {
        assert_eq!(home_path(None), None);
    }

    #[test]
    fn a_failing_tool_reports_its_status() {
        let result = run("false", "/usr/bin/false", &[], Duration::from_secs(5));
        assert!(
            matches!(result, Err(VolumeDetectError::Failed { tool: "false", .. })),
            "{result:?}"
        );
    }
}
