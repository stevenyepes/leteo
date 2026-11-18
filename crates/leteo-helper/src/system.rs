//! Read-only lookups of the live system, behind the [`System`] port so that
//! the privilege checks and the re-checks can be tested with a fake.
//!
//! [`RealSystem`] reads `/proc/self/status`, `PKEXEC_UID`, `/usr/bin/snapper`,
//! `/etc/snapper/configs` and the config files in it, and runs three probe tools: `pacman -Qdtq`,
//! `findmnt -no FSROOT /` and `btrfs subvolume get-default /`. Each probe runs
//! by absolute path, with a fixed argv and no shell, an environment holding
//! only `PATH` and `LC_ALL=C`, a null stdin and a 10 s deadline. Its text is
//! handed back unparsed: the parsers are in `leteo_core::adapters` (D5).
//!
//! For the read-only query ops, [`System::capture`] runs an argv the caller
//! built with `leteo_core`'s snapshot-query builders, in the same way but with
//! a 30 s deadline, and hands back its exit code, stdout and stderr whatever
//! the exit. Neither looks for a file anywhere but those paths: no symlink is
//! followed, and config names come only from the configs directory.

use std::env;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use leteo_core::domain::is_valid_config_name;

/// The `PATH` every child of the helper gets, in place of the caller's.
pub(crate) const CHILD_PATH: &str = "/usr/bin:/usr/sbin";
/// How long each probe may run before its lookup gives up on it, as D41's
/// `TOOL_TIMEOUT`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long each [`System::capture`] may run before it gives up on the tool.
/// Longer than [`PROBE_TIMEOUT`]: a listing of many snapshots takes a while.
pub(crate) const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// How often [`probe`] checks whether the tool has exited.
const POLL_INTERVAL: Duration = Duration::from_millis(25);
/// The directory holding one file per snapper config, named after it.
const SNAPPER_CONFIGS: &str = "/etc/snapper/configs";
/// What the snapper config check reads, as a [`ProbeError::Read`] names it.
const SNAPPER_CONFIG_CHECK: &str = "the snapper config";
/// The most [`System::snapper_config`] reads of a config file; a longer
/// file is not read at all.
const SNAPPER_CONFIG_MAX_BYTES: u64 = 64 * 1024;
/// What the snapper config listing reads, as a [`ProbeError::Read`] names it.
pub(crate) const SNAPPER_CONFIG_LIST: &str = "the snapper configs directory";
/// The snapper binary, whose presence picks the snapper source for a listing.
const SNAPPER: &str = "/usr/bin/snapper";
/// The tools a capture may name in a [`ProbeError`], by file name.
const QUERY_TOOLS: [&str; 3] = ["btrfs", "findmnt", "snapper"];
/// What a capture's errors call a program not in [`QUERY_TOOLS`].
const OTHER_TOOL: &str = "the query tool";
/// Where the kernel reports this process's uids.
const PROC_STATUS: &str = "/proc/self/status";
const PACMAN: &str = "/usr/bin/pacman";
const PACMAN_ARGS: [&str; 1] = ["-Qdtq"];
const FINDMNT: &str = "/usr/bin/findmnt";
const FINDMNT_ARGS: [&str; 3] = ["-no", "FSROOT", "/"];
const BTRFS: &str = "/usr/bin/btrfs";
const BTRFS_ARGS: [&str; 3] = ["subvolume", "get-default", "/"];

/// Read-only lookups of the live system. The real one is [`RealSystem`];
/// tests inject a fake that records its calls.
pub trait System {
    /// The effective uid of this process, or `None` when it cannot be read.
    fn euid(&self) -> Option<u32>;

    /// The raw value of `PKEXEC_UID`, the uid that asked pkexec to run the
    /// helper, or `None` when it is unset. It is not parsed here.
    fn pkexec_uid(&self) -> Option<OsString>;

    /// The stdout of `pacman -Qdtq`: one orphan package name per line. When
    /// there is no orphan pacman exits 1, and that is `Ok("")`, as
    /// [`orphan_output`] decides.
    ///
    /// # Errors
    ///
    /// A [`ProbeError`] when pacman cannot run, exits in any other way, times
    /// out or prints non-UTF-8.
    fn orphans(&self) -> Result<String, ProbeError>;

    /// The stdout of `findmnt -no FSROOT /`: the path, inside its filesystem,
    /// of the subvolume mounted as `/`.
    ///
    /// # Errors
    ///
    /// A [`ProbeError`] when findmnt cannot run, exits non-zero, times out or
    /// prints non-UTF-8.
    fn root_fsroot(&self) -> Result<String, ProbeError>;

    /// The stdout of `btrfs subvolume get-default /`: the default subvolume
    /// of the btrfs filesystem holding `/`.
    ///
    /// # Errors
    ///
    /// A [`ProbeError`] when btrfs cannot run, exits non-zero (as it does when
    /// `/` is not btrfs), times out or prints non-UTF-8.
    fn default_subvolume(&self) -> Result<String, ProbeError>;

    /// Whether `config` names a snapper config: `/etc/snapper/configs/<config>`
    /// is a regular file. A symlink is not followed and does not count, and
    /// neither does a name that is not one plain file name.
    ///
    /// # Errors
    ///
    /// A [`ProbeError`] when the file's metadata cannot be read for any reason
    /// but its absence.
    fn snapper_config_exists(&self, config: &str) -> Result<bool, ProbeError>;

    /// Whether `/usr/bin/snapper` is a regular file. A symlink is not
    /// followed and does not count, and neither does a file that cannot be
    /// looked at.
    fn snapper_installed(&self) -> bool;

    /// The snapper configs, sorted: the names in `/etc/snapper/configs` of
    /// regular files, not symlinks, that are UTF-8 and pass
    /// [`is_valid_config_name`]. Any other entry is skipped. A missing
    /// directory has no config.
    ///
    /// # Errors
    ///
    /// A [`ProbeError::Read`] when the directory or one of its entries cannot
    /// be read for any reason but the directory's absence.
    fn snapper_configs(&self) -> Result<Vec<String>, ProbeError>;

    /// The text of `/etc/snapper/configs/<config>`, unparsed, when `config`
    /// passes [`is_valid_config_name`] and the file is a regular file of at
    /// most 64 KiB holding UTF-8. The file is never read through a symlink.
    /// `None` otherwise, or when it cannot be read: a config whose file
    /// cannot be read still lists.
    fn snapper_config(&self, config: &str) -> Option<String>;

    /// Runs `argv`, whose first element is the program's absolute path, and
    /// hands back how it exited and what it printed, whatever the exit. It
    /// runs as a probe does, but with a 30 s deadline.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Spawn`] when `argv` is empty, or the tool cannot be
    /// started or its output read; [`ProbeError::TimedOut`] when it misses
    /// the deadline; [`ProbeError::NotUtf8`] when its stdout is not UTF-8.
    /// Each names the tool by its file name when it is `btrfs`, `findmnt` or
    /// `snapper`.
    fn capture(&self, argv: &[String]) -> Result<Captured, ProbeError>;
}

/// How a captured tool exited and what it printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Its exit code, or `None` when a signal killed it, as
    /// [`ExitStatus::code`] gives it.
    pub status: Option<i32>,
    /// What it wrote to stdout.
    pub stdout: String,
    /// What it wrote to stderr, lossily decoded and not trimmed.
    pub stderr: String,
}

/// Why a lookup of the live system failed. Each variant names the tool.
#[derive(Debug)]
pub enum ProbeError {
    /// The tool could not be started, or its output could not be read.
    Spawn {
        /// The tool's name, e.g. `pacman`.
        tool: &'static str,
        /// The error from starting it or reading its output.
        source: io::Error,
    },
    /// A file the check reads, rather than a tool it runs, could not be read.
    Read {
        /// What was read, e.g. `the snapper config`.
        what: &'static str,
        /// The error from reading it.
        source: io::Error,
    },
    /// The tool ran and exited in a way its lookup does not accept.
    Failed {
        /// The tool's name, e.g. `btrfs`.
        tool: &'static str,
        /// Its exit code, or `None` when a signal killed it, as
        /// [`ExitStatus::code`] gives it.
        status: Option<i32>,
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
    /// The tool's output did not parse. Holds a message that starts with the
    /// tool's name and says what was wrong, e.g. `findmnt: the output is
    /// empty`.
    Unparseable(String),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn { tool, source } => write!(f, "could not run {tool}: {source}"),
            Self::Read { what, source } => write!(f, "could not read {what}: {source}"),
            Self::Failed {
                tool,
                status,
                stderr,
            } => {
                match status {
                    Some(code) => write!(f, "{tool} exited with status {code}")?,
                    None => write!(f, "{tool} was killed by a signal")?,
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
            Self::Unparseable(message) => write!(f, "could not read the output of {message}"),
        }
    }
}

impl std::error::Error for ProbeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } | Self::Read { source, .. } => Some(source),
            Self::Failed { .. }
            | Self::TimedOut { .. }
            | Self::NotUtf8 { .. }
            | Self::Unparseable(_) => None,
        }
    }
}

/// The effective uid in `proc_status`, the text of `/proc/<pid>/status`.
///
/// It is the second of the four fields of the `Uid:` line, which are the
/// real, effective, saved and filesystem uids. `None` when the line is
/// missing, or its second field is missing or not a decimal number.
pub fn effective_uid(proc_status: &str) -> Option<u32> {
    let field = proc_status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .nth(1)?;
    // `parse` alone would also take a leading `+`.
    if !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    field.parse().ok()
}

/// Judges how `pacman -Qdtq` exited, and returns its stdout as the orphan
/// list.
///
/// `code` is the exit code, or `None` when a signal killed pacman. Exit 0
/// gives `stdout`. pacman exits 1 when the query matches nothing, so exit 1
/// with a blank stdout gives `""`: there is no orphan.
///
/// # Errors
///
/// [`ProbeError::Failed`] for anything else, including exit 1 with names on
/// stdout, so the re-check fails closed. Its `stderr` is empty: this function
/// never sees pacman's.
pub fn orphan_output(code: Option<i32>, stdout: &str) -> Result<String, ProbeError> {
    match code {
        Some(0) => Ok(stdout.to_string()),
        Some(1) if stdout.trim().is_empty() => Ok(String::new()),
        status => Err(ProbeError::Failed {
            tool: "pacman",
            status,
            stderr: String::new(),
        }),
    }
}

/// The [`System`] of the machine the helper runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealSystem;

impl System for RealSystem {
    fn euid(&self) -> Option<u32> {
        effective_uid(&fs::read_to_string(PROC_STATUS).ok()?)
    }

    fn pkexec_uid(&self) -> Option<OsString> {
        env::var_os("PKEXEC_UID")
    }

    fn orphans(&self) -> Result<String, ProbeError> {
        let output = probe("pacman", PACMAN, &PACMAN_ARGS, PROBE_TIMEOUT)?;
        // `orphan_output` judges the exit, since 1 can mean "no orphan". Its
        // error is the one `failed` builds, but without pacman's stderr.
        orphan_output(output.status.code(), output.stdout()?).map_err(|_| output.failed())
    }

    fn root_fsroot(&self) -> Result<String, ProbeError> {
        probe("findmnt", FINDMNT, &FINDMNT_ARGS, PROBE_TIMEOUT)?.success()
    }

    fn default_subvolume(&self) -> Result<String, ProbeError> {
        probe("btrfs", BTRFS, &BTRFS_ARGS, PROBE_TIMEOUT)?.success()
    }

    fn snapper_config_exists(&self, config: &str) -> Result<bool, ProbeError> {
        config_file_exists(Path::new(SNAPPER_CONFIGS), config)
    }

    fn snapper_installed(&self) -> bool {
        is_regular_file(Path::new(SNAPPER))
    }

    fn snapper_configs(&self) -> Result<Vec<String>, ProbeError> {
        config_names(Path::new(SNAPPER_CONFIGS))
    }

    fn snapper_config(&self, config: &str) -> Option<String> {
        config_text(Path::new(SNAPPER_CONFIGS), config)
    }

    fn capture(&self, argv: &[String]) -> Result<Captured, ProbeError> {
        let Some((program, args)) = argv.split_first() else {
            return Err(ProbeError::Spawn {
                tool: OTHER_TOOL,
                source: io::Error::new(io::ErrorKind::InvalidInput, "the argv is empty"),
            });
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        probe(capture_tool(program), program, &args, QUERY_TIMEOUT)?.captured()
    }
}

/// The name a capture's errors give `program`: its file name when that is
/// one of [`QUERY_TOOLS`], and [`OTHER_TOOL`] otherwise.
pub(crate) fn capture_tool(program: &str) -> &'static str {
    let name = Path::new(program).file_name().and_then(OsStr::to_str);
    QUERY_TOOLS
        .into_iter()
        .find(|tool| name == Some(*tool))
        .unwrap_or(OTHER_TOOL)
}

/// Whether `path` is a regular file, read without following a symlink.
fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

/// The sorted names in `configs` of regular files, by
/// [`fs::DirEntry::file_type`], which does not follow a symlink, that are
/// UTF-8 and pass [`is_valid_config_name`]. A missing `configs` gives none.
fn config_names(configs: &Path) -> Result<Vec<String>, ProbeError> {
    let unreadable = |source| ProbeError::Read {
        what: SNAPPER_CONFIG_LIST,
        source,
    };
    let entries = match fs::read_dir(configs) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(unreadable(source)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        if !entry.file_type().map_err(unreadable)?.is_file() {
            continue;
        }
        if let Ok(name) = entry.file_name().into_string() {
            if is_valid_config_name(&name) {
                names.push(name);
            }
        }
    }
    names.sort_unstable();
    Ok(names)
}

/// Whether `configs/<config>` is a regular file, read without following a
/// symlink. A missing file, a symlink and any other kind of file are `false`.
/// So is a `config` that is not one plain file name, so that a name can never
/// reach outside `configs`.
fn config_file_exists(configs: &Path, config: &str) -> Result<bool, ProbeError> {
    if config.contains('/') || matches!(config, "" | "." | "..") {
        return Ok(false);
    }
    match fs::symlink_metadata(configs.join(config)) {
        Ok(metadata) => Ok(metadata.file_type().is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(ProbeError::Read {
            what: SNAPPER_CONFIG_CHECK,
            source,
        }),
    }
}

/// The text of `configs/<config>`, as [`System::snapper_config`] reads it.
///
/// The file is looked at without following a symlink, then opened, and read
/// only when what was opened is that same regular file, by device and inode,
/// so a symlink swapped in between is never read through.
fn config_text(configs: &Path, config: &str) -> Option<String> {
    if !is_valid_config_name(config) {
        return None;
    }
    let path = configs.join(config);
    let looked = fs::symlink_metadata(&path).ok()?;
    if !looked.file_type().is_file() {
        return None;
    }
    let file = fs::File::open(&path).ok()?;
    let opened = file.metadata().ok()?;
    if !opened.is_file() || (opened.dev(), opened.ino()) != (looked.dev(), looked.ino()) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(SNAPPER_CONFIG_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > SNAPPER_CONFIG_MAX_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// How a probe tool exited and what it printed.
#[derive(Debug)]
struct ProbeOutput {
    /// The tool's name, for errors.
    tool: &'static str,
    /// How it exited.
    status: ExitStatus,
    /// What it wrote to stdout.
    stdout: Vec<u8>,
    /// What it wrote to stderr.
    stderr: Vec<u8>,
}

impl ProbeOutput {
    /// The stdout as text, whatever the exit.
    fn stdout(&self) -> Result<&str, ProbeError> {
        std::str::from_utf8(&self.stdout).map_err(|_| ProbeError::NotUtf8 { tool: self.tool })
    }

    /// The stdout as text when the tool exited 0, and the
    /// [`ProbeError::Failed`] from [`failed`](Self::failed) otherwise.
    fn success(self) -> Result<String, ProbeError> {
        if !self.status.success() {
            return Err(self.failed());
        }
        String::from_utf8(self.stdout).map_err(|_| ProbeError::NotUtf8 { tool: self.tool })
    }

    /// The exit code and both outputs, whatever the exit: the stdout must be
    /// UTF-8, and the stderr is decoded lossily.
    fn captured(self) -> Result<Captured, ProbeError> {
        Ok(Captured {
            status: self.status.code(),
            stderr: String::from_utf8_lossy(&self.stderr).into_owned(),
            stdout: String::from_utf8(self.stdout)
                .map_err(|_| ProbeError::NotUtf8 { tool: self.tool })?,
        })
    }

    /// The error for an exit the lookup does not accept.
    fn failed(&self) -> ProbeError {
        ProbeError::Failed {
            tool: self.tool,
            status: self.status.code(),
            stderr: String::from_utf8_lossy(&self.stderr).trim().to_string(),
        }
    }
}

/// Runs `program` with `args` and returns how it exited and what it printed,
/// whatever its exit code, giving up after `timeout`.
///
/// The child gets an empty environment but for `PATH` and `LC_ALL=C`, a null
/// stdin and `/` as its working directory. Each pipe is drained on its own
/// thread, so a large output cannot stall the tool on a full pipe buffer. A
/// tool that misses the deadline is killed and reaped only if it has already
/// died: a process stuck in uninterruptible sleep may never exit, so nothing
/// here blocks on it or on its readers.
///
/// Copied from `src-tauri`'s `adapters/volumes.rs`, not shared: the helper
/// never depends on `src-tauri`.
fn probe(
    tool: &'static str,
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<ProbeOutput, ProbeError> {
    let deadline = Instant::now() + timeout;
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", CHILD_PATH)
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| ProbeError::Spawn { tool, source })?;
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
            Ok(None) => ProbeError::TimedOut {
                tool,
                after: timeout,
            },
            Err(source) => ProbeError::Spawn { tool, source },
        };
        // Best effort: the error that matters is the one returned below.
        let _ = child.kill();
        let _ = child.try_wait();
        return Err(error);
    };
    Ok(ProbeOutput {
        tool,
        status,
        stdout: collect(tool, &stdout, deadline, timeout)?,
        stderr: collect(tool, &stderr, deadline, timeout)?,
    })
}

/// Reads `pipe` to its end on a new thread and sends back what it read. If the
/// thread cannot be created, sends back that error instead: `thread::spawn`
/// would panic, and a panic ends the run without its audit line.
fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = mpsc::channel();
    match pipe {
        Some(mut pipe) => {
            let reader = sender.clone();
            let spawned = thread::Builder::new().spawn(move || {
                let mut bytes = Vec::new();
                // The receiver is gone only if `probe` already gave up.
                let _ = reader.send(pipe.read_to_end(&mut bytes).map(|_| bytes));
            });
            if let Err(e) = spawned {
                let _ = sender.send(Err(e));
            }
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
) -> Result<Vec<u8>, ProbeError> {
    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(read) => read.map_err(|source| ProbeError::Spawn { tool, source }),
        Err(RecvTimeoutError::Timeout) => Err(ProbeError::TimedOut {
            tool,
            after: timeout,
        }),
        Err(RecvTimeoutError::Disconnected) => Err(ProbeError::Spawn {
            tool,
            source: io::Error::other("its output could not be read"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::test_support::fixture_dir;

    /// A `/proc/<pid>/status` as the kernel writes it, with `uid_line` in
    /// place of its `Uid:` line, or with no such line when it is empty.
    fn proc_status(uid_line: &str) -> String {
        let mut status = String::from(
            "Name:\tleteo-helper\nUmask:\t0022\nState:\tR (running)\nTgid:\t4242\n\
             Ngid:\t0\nPid:\t4242\nPPid:\t4200\nTracerPid:\t0\n",
        );
        if !uid_line.is_empty() {
            status.push_str(uid_line);
            status.push('\n');
        }
        status.push_str(
            "Gid:\t1000\t1000\t1000\t1000\nFDSize:\t64\nGroups:\t998 1000 \nVmPeak:\t   12345 kB\n",
        );
        status
    }

    /// Runs `program` as a probe with a deadline no test should reach.
    fn probe_quickly(program: &str, args: &[&str]) -> ProbeOutput {
        probe("test", program, args, Duration::from_secs(5)).unwrap()
    }

    #[test]
    fn reads_the_effective_uid_from_proc_status() {
        let cases = [
            ("Uid:\t1000\t0\t0\t0", Some(0)),
            ("Uid:\t0\t0\t0\t0", Some(0)),
            ("Uid:\t0\t1000\t0\t0", Some(1000)),
            ("Uid:\t1000\t1000\t1000\t1000", Some(1000)),
            ("", None),
            ("Uid:\t1000\troot\t0\t0", None),
            ("Uid:\t1000\t+0\t0\t0", None),
            ("Uid:\t1000\t-1\t0\t0", None),
            ("Uid:\t1000\t4294967296\t0\t0", None),
            ("Uid:\t1000", None),
            ("Uid:", None),
        ];
        for (line, expected) in cases {
            assert_eq!(effective_uid(&proc_status(line)), expected, "{line:?}");
        }
    }

    #[test]
    fn effective_uid_is_none_for_empty_status() {
        assert_eq!(effective_uid(""), None);
    }

    #[test]
    fn orphan_probe_treats_exit_1_with_empty_output_as_no_orphans() {
        for stdout in ["", "\n", "  \n\t\n"] {
            assert_eq!(orphan_output(Some(1), stdout).unwrap(), "", "{stdout:?}");
        }
    }

    #[test]
    fn orphan_probe_returns_pacman_s_text_on_exit_0() {
        for stdout in ["libfoo\npython-bar\n", ""] {
            assert_eq!(
                orphan_output(Some(0), stdout).unwrap(),
                stdout,
                "{stdout:?}"
            );
        }
    }

    #[test]
    fn orphan_probe_fails_closed_on_any_other_exit() {
        let cases = [
            (Some(1), "libfoo\n"),
            (Some(2), ""),
            (Some(2), "libfoo\n"),
            (Some(126), ""),
            (None, ""),
            (None, "libfoo\n"),
        ];
        for (code, stdout) in cases {
            let result = orphan_output(code, stdout);
            assert!(
                matches!(
                    &result,
                    Err(ProbeError::Failed { tool: "pacman", status, .. }) if *status == code
                ),
                "{code:?} {stdout:?}: {result:?}"
            );
        }
    }

    #[test]
    fn spawn_error_names_the_tool() {
        let e = ProbeError::Spawn {
            tool: "pacman",
            source: io::Error::new(io::ErrorKind::NotFound, "no such file"),
        };
        assert_eq!(e.to_string(), "could not run pacman: no such file");
        assert!(std::error::Error::source(&e).is_some());
    }

    #[test]
    fn failed_error_names_the_tool_status_and_stderr() {
        let e = ProbeError::Failed {
            tool: "btrfs",
            status: Some(1),
            stderr: "ERROR: not a btrfs filesystem: /".to_string(),
        };
        assert_eq!(
            e.to_string(),
            "btrfs exited with status 1: ERROR: not a btrfs filesystem: /"
        );
        assert!(std::error::Error::source(&e).is_none());
    }

    #[test]
    fn failed_error_without_stderr_ends_at_the_status() {
        let e = ProbeError::Failed {
            tool: "pacman",
            status: Some(2),
            stderr: String::new(),
        };
        assert_eq!(e.to_string(), "pacman exited with status 2");
    }

    #[test]
    fn failed_error_by_signal_names_the_tool() {
        let e = ProbeError::Failed {
            tool: "findmnt",
            status: None,
            stderr: String::new(),
        };
        assert_eq!(e.to_string(), "findmnt was killed by a signal");
    }

    #[test]
    fn timed_out_error_names_the_tool_and_the_deadline() {
        let e = ProbeError::TimedOut {
            tool: "btrfs",
            after: PROBE_TIMEOUT,
        };
        assert_eq!(e.to_string(), "btrfs did not finish within 10 s");
        let e = ProbeError::TimedOut {
            tool: "pacman",
            after: Duration::from_millis(200),
        };
        assert_eq!(e.to_string(), "pacman did not finish within 200 ms");
    }

    #[test]
    fn not_utf8_error_names_the_tool() {
        let e = ProbeError::NotUtf8 { tool: "findmnt" };
        assert_eq!(e.to_string(), "findmnt printed output that is not UTF-8");
    }

    #[test]
    fn unparseable_error_carries_the_tool_and_the_reason() {
        let e = ProbeError::Unparseable("findmnt: the output is empty".to_string());
        assert_eq!(
            e.to_string(),
            "could not read the output of findmnt: the output is empty"
        );
        assert!(std::error::Error::source(&e).is_none());
    }

    #[test]
    fn probes_run_fixed_argvs_by_absolute_path_within_10_s() {
        assert_eq!((PACMAN, PACMAN_ARGS), ("/usr/bin/pacman", ["-Qdtq"]));
        assert_eq!(
            (FINDMNT, FINDMNT_ARGS),
            ("/usr/bin/findmnt", ["-no", "FSROOT", "/"])
        );
        assert_eq!(
            (BTRFS, BTRFS_ARGS),
            ("/usr/bin/btrfs", ["subvolume", "get-default", "/"])
        );
        assert_eq!(PROBE_TIMEOUT, Duration::from_secs(10));
        assert_eq!(CHILD_PATH, "/usr/bin:/usr/sbin");
        assert_eq!(SNAPPER_CONFIGS, "/etc/snapper/configs");
    }

    #[test]
    fn a_snapper_config_is_a_regular_file_and_never_a_symlink() {
        let configs = fixture_dir();
        fs::write(configs.join("root"), "SUBVOLUME=\"/\"\n").unwrap();
        fs::create_dir(configs.join("home")).unwrap();
        symlink(configs.join("root"), configs.join("linked")).unwrap();
        symlink(configs.join("gone"), configs.join("dangling")).unwrap();
        let cases = [
            ("root", true),
            ("linked", false),
            ("dangling", false),
            ("home", false),
            ("missing", false),
        ];
        for (config, expected) in cases {
            assert_eq!(
                config_file_exists(&configs, config).unwrap(),
                expected,
                "{config:?}"
            );
        }
    }

    #[test]
    fn a_snapper_config_name_never_reaches_outside_the_configs_dir() {
        let configs = fixture_dir();
        fs::create_dir(configs.join("sub")).unwrap();
        fs::write(configs.join("sub/root"), "").unwrap();
        fs::write(configs.join("outside"), "").unwrap();
        let inner = configs.join("sub");
        let absolute = configs.join("outside");
        let absolute = absolute.to_str().unwrap();
        for config in ["", ".", "..", "../outside", "sub/root", absolute] {
            assert!(!config_file_exists(&inner, config).unwrap(), "{config:?}");
        }
    }

    #[test]
    fn an_unreadable_snapper_config_dir_is_a_probe_error() {
        let fixture = fixture_dir();
        let not_a_dir = fixture.join("configs");
        fs::write(&not_a_dir, "").unwrap();
        let result = config_file_exists(&not_a_dir, "root");
        assert!(
            matches!(
                result,
                Err(ProbeError::Read {
                    what: SNAPPER_CONFIG_CHECK,
                    ..
                })
            ),
            "{result:?}"
        );
    }

    #[test]
    fn snapper_is_found_only_as_a_regular_file() {
        assert_eq!(SNAPPER, "/usr/bin/snapper");
        let dir = fixture_dir();
        fs::write(dir.join("snapper"), "").unwrap();
        fs::create_dir(dir.join("directory")).unwrap();
        symlink(dir.join("snapper"), dir.join("linked")).unwrap();
        let cases = [
            ("snapper", true),
            ("directory", false),
            ("linked", false),
            ("missing", false),
        ];
        for (name, expected) in cases {
            assert_eq!(is_regular_file(&dir.join(name)), expected, "{name:?}");
        }
    }

    #[test]
    fn snapper_configs_are_sorted_valid_regular_files() {
        let configs = fixture_dir();
        for name in ["root", "home", "-x", "with.dot"] {
            fs::write(configs.join(name), "SUBVOLUME=\"/\"\n").unwrap();
        }
        fs::create_dir(configs.join("directory")).unwrap();
        symlink(configs.join("root"), configs.join("linked")).unwrap();
        symlink(configs.join("gone"), configs.join("dangling")).unwrap();
        assert_eq!(config_names(&configs).unwrap(), ["home", "root"]);
    }

    #[test]
    fn a_snapper_config_is_read_only_from_a_bounded_regular_file() {
        let configs = fixture_dir().join("configs");
        fs::create_dir(&configs).unwrap();
        fs::write(configs.join("root"), "SUBVOLUME=\"/\"\n").unwrap();
        fs::write(configs.join("big"), "#".repeat(64 * 1024 + 1)).unwrap();
        fs::write(configs.join("full"), "#".repeat(64 * 1024)).unwrap();
        fs::write(configs.join("binary"), [0xff, 0xfe]).unwrap();
        fs::create_dir(configs.join("directory")).unwrap();
        fs::write(configs.join("../outside"), "SUBVOLUME=\"/\"\n").unwrap();
        symlink(configs.join("root"), configs.join("linked")).unwrap();
        symlink(configs.join("gone"), configs.join("dangling")).unwrap();
        assert_eq!(
            config_text(&configs, "root").as_deref(),
            Some("SUBVOLUME=\"/\"\n")
        );
        assert_eq!(
            config_text(&configs, "full").map(|t| t.len()),
            Some(64 * 1024)
        );
        for config in [
            "big",
            "binary",
            "directory",
            "linked",
            "dangling",
            "missing",
            "../outside",
            "-x",
            "",
        ] {
            assert_eq!(config_text(&configs, config), None, "{config:?}");
        }
    }

    #[test]
    fn a_missing_snapper_configs_dir_has_no_config() {
        let missing = fixture_dir().join("configs");
        assert_eq!(config_names(&missing).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn an_unreadable_snapper_configs_dir_is_a_read_error() {
        let not_a_dir = fixture_dir().join("configs");
        fs::write(&not_a_dir, "").unwrap();
        let result = config_names(&not_a_dir);
        assert!(
            matches!(
                result,
                Err(ProbeError::Read {
                    what: SNAPPER_CONFIG_LIST,
                    ..
                })
            ),
            "{result:?}"
        );
    }

    #[test]
    fn a_capture_runs_within_30_s_and_names_only_the_query_tools() {
        assert_eq!(QUERY_TIMEOUT, Duration::from_secs(30));
        let cases = [
            ("/usr/bin/btrfs", "btrfs"),
            ("/usr/bin/findmnt", "findmnt"),
            ("/usr/bin/snapper", "snapper"),
            ("/usr/bin/echo", OTHER_TOOL),
            ("/usr/bin/", OTHER_TOOL),
        ];
        for (program, tool) in cases {
            assert_eq!(capture_tool(program), tool, "{program:?}");
        }
    }

    #[test]
    fn a_capture_hands_back_the_status_and_both_outputs() {
        let argv = ["/usr/bin/echo", "leteo"].map(String::from);
        let captured = RealSystem.capture(&argv).unwrap();
        assert_eq!(
            captured,
            Captured {
                status: Some(0),
                stdout: "leteo\n".to_string(),
                stderr: String::new(),
            }
        );
        let missing = fixture_dir().join("missing");
        let argv = [
            "/usr/bin/ls".to_string(),
            missing.to_str().unwrap().to_string(),
        ];
        let captured = RealSystem.capture(&argv).unwrap();
        assert_eq!((captured.status, captured.stdout.as_str()), (Some(2), ""));
        assert!(captured.stderr.contains(missing.to_str().unwrap()));
    }

    #[test]
    fn a_capture_gets_only_path_and_lc_all() {
        let captured = RealSystem.capture(&["/usr/bin/env".to_string()]).unwrap();
        let mut vars: Vec<&str> = captured.stdout.lines().collect();
        vars.sort_unstable();
        assert_eq!(vars, ["LC_ALL=C", "PATH=/usr/bin:/usr/sbin"]);
    }

    #[test]
    fn a_capture_that_prints_non_utf8_fails() {
        let argv = ["/usr/bin/printf", "\\377"].map(String::from);
        let result = RealSystem.capture(&argv);
        assert!(
            matches!(result, Err(ProbeError::NotUtf8 { tool: OTHER_TOOL })),
            "{result:?}"
        );
    }

    #[test]
    fn a_capture_spawn_error_names_the_tool() {
        let missing = fixture_dir().join("snapper");
        let result = RealSystem.capture(&[missing.to_str().unwrap().to_string()]);
        let Err(e) = result else {
            panic!("{result:?}");
        };
        assert!(
            matches!(
                &e,
                ProbeError::Spawn { tool: "snapper", source }
                    if source.kind() == io::ErrorKind::NotFound
            ),
            "{e:?}"
        );
        assert!(e.to_string().starts_with("could not run snapper: "), "{e}");
    }

    #[test]
    fn an_empty_capture_argv_is_a_spawn_error() {
        let result = RealSystem.capture(&[]);
        assert!(
            matches!(
                &result,
                Err(ProbeError::Spawn { tool: OTHER_TOOL, source })
                    if source.kind() == io::ErrorKind::InvalidInput
            ),
            "{result:?}"
        );
    }

    #[test]
    fn a_probe_hands_back_a_non_zero_exit_with_its_output() {
        let missing = fixture_dir().join("missing");
        let missing = missing.to_str().unwrap();
        let output = probe_quickly("/usr/bin/ls", &[missing]);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(output.stdout().unwrap(), "");
        let e = output.failed();
        assert!(
            matches!(
                &e,
                ProbeError::Failed { tool: "test", status: Some(2), stderr }
                    if stderr.contains(missing)
            ),
            "{e:?}"
        );
        assert!(matches!(
            output.success(),
            Err(ProbeError::Failed {
                status: Some(2),
                ..
            })
        ));
    }

    #[test]
    fn a_probe_gets_only_path_and_lc_all() {
        let output = probe_quickly("/usr/bin/env", &[]).success().unwrap();
        let mut vars: Vec<&str> = output.lines().collect();
        vars.sort_unstable();
        assert_eq!(vars, ["LC_ALL=C", "PATH=/usr/bin:/usr/sbin"]);
    }

    #[test]
    fn a_probe_runs_in_the_root_directory() {
        let output = probe_quickly("/usr/bin/pwd", &[]).success().unwrap();
        assert_eq!(output, "/\n");
    }

    #[test]
    fn a_probe_reads_a_null_stdin() {
        // `cat` with no file reads stdin, and returns at once only if it is
        // empty.
        let output = probe_quickly("/usr/bin/cat", &[]).success().unwrap();
        assert_eq!(output, "");
    }

    #[test]
    fn a_quick_probe_returns_its_stdout() {
        let output = probe_quickly("/usr/bin/echo", &["leteo"])
            .success()
            .unwrap();
        assert_eq!(output, "leteo\n");
    }

    #[test]
    fn a_probe_that_prints_non_utf8_fails() {
        let output = probe_quickly("/usr/bin/printf", &["\\377"]);
        assert!(matches!(
            output.stdout(),
            Err(ProbeError::NotUtf8 { tool: "test" })
        ));
        assert!(matches!(
            output.success(),
            Err(ProbeError::NotUtf8 { tool: "test" })
        ));
    }

    #[test]
    fn a_large_probe_output_is_drained_without_deadlock() {
        let output = probe_quickly("/usr/bin/head", &["-c", "1000000", "/dev/zero"]);
        assert_eq!(output.stdout.len(), 1_000_000);
    }

    #[test]
    fn a_probe_that_outlives_its_deadline_times_out() {
        let started = Instant::now();
        let result = probe(
            "sleep",
            "/usr/bin/sleep",
            &["5"],
            Duration::from_millis(200),
        );
        let elapsed = started.elapsed();
        assert!(
            matches!(result, Err(ProbeError::TimedOut { tool: "sleep", .. })),
            "{result:?}"
        );
        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    }

    #[test]
    fn a_missing_probe_tool_is_a_spawn_error() {
        let missing = fixture_dir().join("missing");
        let result = probe(
            "missing",
            missing.to_str().unwrap(),
            &[],
            Duration::from_secs(5),
        );
        assert!(
            matches!(
                &result,
                Err(ProbeError::Spawn { tool: "missing", source })
                    if source.kind() == io::ErrorKind::NotFound
            ),
            "{result:?}"
        );
    }
}
