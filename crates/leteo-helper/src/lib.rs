//! Leteo's polkit root helper: runs one privileged op, from a closed set, as
//! root.
//!
//! The app never runs a privileged command itself. It hands one
//! [`PrivilegedOp`](leteo_core::domain::PrivilegedOp) to this helper through
//! pkexec. The helper checks the op again as root, builds the argvs from
//! `leteo-core`'s [`commands()`](leteo_core::domain::PrivilegedOp::commands),
//! runs them and records the run in its audit log. A read-only query op
//! instead has its argvs built after discovery as root, captures them and
//! hands its result back on stdout. The caller sends intent only: never a
//! path, an argv or a tool name.
//!
//! [`run`] does all of it, in a fixed order its docs give. The binary's `main`
//! holds no logic: it hands `run` the process's arguments, stdin, stdout and
//! stderr, [`RealSystem`](system::RealSystem), [`OpRunner`](runner::OpRunner)
//! and [`AuditLocation::production`](audit::AuditLocation::production), and
//! exits with the [`Exit`] it returns. Each of those is a port or a value, so the
//! unit tests run the same `run` with fakes and a fixture audit directory.
//!
//! # Process contract
//!
//! - **Invocation.** `pkexec /usr/lib/leteo/leteo-helper`, with no arguments.
//!   Any argument is refused as `BadInput`.
//! - **stdin.** One `PrivilegedOp` as JSON, in `leteo-core`'s shape: `tag =
//!   "op"`, kebab-case op names and camelCase fields. It is at most
//!   [`STDIN_MAX_BYTES`], 64 KiB, with nothing after it. The helper reads to
//!   the end of stdin with no deadline, so **the caller must close stdin once
//!   it has written the op**. The helper may exit without reading stdin at all
//!   (`NotRoot`, `NoCaller`, `AuditFailed`), so **the caller must tolerate
//!   `EPIPE`** when writing it.
//! - **Environment.** `PKEXEC_UID` is the only variable read. Nothing else from
//!   the caller's environment reaches a child: each one starts from an empty
//!   environment.
//! - **stdout.** For an action op, the op children's stdout, relayed live
//!   through a pipe the helper owns; the helper writes nothing of its own.
//!   For a query op that ends `Ok`, exactly one compact JSON document and a
//!   `\n`, in one write, after every capture. A query op that ends any other
//!   way writes nothing to stdout.
//! - **stderr.** The op children's stderr, relayed the same way, plus the
//!   helper's own lines, each prefixed `leteo-helper: `. A caller that stops
//!   reading either one loses the rest of it, but never kills the op: the
//!   helper keeps reading the child's pipes and drops what it reads. Before
//!   each argv runs or is captured it writes
//!   `leteo-helper: $ <argv joined by spaces>`, and on any exit but `Ok` one
//!   line giving the reason.
//! - **Exit code.** One of the table below, never a child's own code.
//! - **Audit log.** One line appended to `/var/log/leteo/audit.jsonl` for every
//!   run that gets past the privilege checks and the audit preparation.
//!
//! `PKEXEC_UID` is **attribution, not authentication**. pkexec sets it to the
//! uid that asked, and the audit line records it, but anyone already root can
//! run the helper directly with any value. polkit is the gate, not this
//! variable.
//!
//! # Exit codes
//!
//! Each code is an [`Exit`] variant.
//!
//! | Code | Variant | Meaning | Audited as |
//! |---|---|---|---|
//! | 0 | `Ok` | Every argv of an action op's `op.commands()` exited 0, or a query op wrote its document | `ok` |
//! | 1 | `OpFailed` | An op command exited non-zero or was killed by a signal; later argvs did not run | `failed` |
//! | 2 | `BadInput` | Arguments were given, or stdin was unreadable, over the cap, not JSON, an unknown op or field, or failed `validate()` | `refused` |
//! | 3 | `NotRoot` | The effective uid is not 0, or could not be read. Checked first, before stdin is read | not audited |
//! | 4 | `NoCaller` | `PKEXEC_UID` is unset or is not a decimal `u32` | not audited |
//! | 5 | `Rejected` | A root-side re-check refused: not an orphan, an unknown snapper config, or a protected snapshot (0, running or default) | `refused` |
//! | 6 | `ProbeFailed` | A lookup tool could not run, exited unexpectedly, timed out or printed output that does not parse, or a query op's discovery could not be read, or its findmnt exited non-zero or printed output that does not parse | `refused` |
//! | 7 | `ToolMissing` | An op's tool could not be started: missing or not executable, or its process, pipes or relay threads could not be created. Argvs before it may have run. For a query op, a capture's tool could not be started | `failed` |
//! | 8 | `AuditFailed` | The audit log could not be prepared (directory, rotation or open). **Nothing was read, probed or run** | not audited |
//! | 9 | `AuditIncomplete` | The op ran, whatever its result, but its audit line could not be written. Stderr says what the op did | line missing |
//!
//! Reserved, so the helper never returns them on purpose:
//!
//! - **126:** pkexec, the authentication dialog was dismissed.
//! - **127:** pkexec, not authorised, or an error.
//! - **101:** a Rust panic.
//! - **128 and above:** death by a signal.
//!
//! # Audit log
//!
//! `/var/log/leteo/audit.jsonl` ([`AUDIT_FILE`](audit::AUDIT_FILE) in
//! [`AUDIT_DIR`](audit::AUDIT_DIR)), one compact JSON object per line. The
//! directory is root-owned at mode 0755 and the file is mode 0644, so History
//! reads it without root. The log is prepared before the op: if that fails,
//! the exit is `AuditFailed` and nothing runs. The one line is written after
//! the op, with a single write. Preparation is the only gate: on a full disk
//! where the file already exists, it succeeds, the op runs, and the line's
//! write fails as `AuditIncomplete`, so stderr alone says what the op did. When the file has reached 5 MiB
//! ([`AUDIT_MAX_BYTES`](audit::AUDIT_MAX_BYTES)) it is renamed to
//! [`AUDIT_ROTATED`](audit::AUDIT_ROTATED), replacing the copy kept there, so
//! one old copy is kept.
//!
//! | Key | Type | Value |
//! |---|---|---|
//! | `timestamp` | integer | Unix seconds, taken when the run starts |
//! | `pkexecUid` | integer | The parsed `PKEXEC_UID` |
//! | `op` | string or null | The kebab-case op name, or `null` when the input did not parse |
//! | `args` | object, string or null | The op's JSON without its `op` key (`{}` for an op without fields), or `null`. For a refusal whose args' JSON is over 1 KiB ([`AUDIT_FIELD_MAX_BYTES`](audit::AUDIT_FIELD_MAX_BYTES)), a string: the start of that JSON, ending in `…(truncated)` |
//! | `argv` | array of arrays of strings, or null | `op.commands()` once built, or for a query op the argvs it captured or tried, in order; `null` for a refusal |
//! | `statuses` | array of (integer or null) | One entry per argv that was started: its exit code, or `null` if a signal killed it. Empty for a refusal |
//! | `result` | `"ok"`, `"failed"` or `"refused"` | The exit's audited outcome, from the table above |
//! | `exit` | integer | The helper's exit code for this run |
//! | `durationMs` | integer | Milliseconds from the start of the run to just before the line is serialised |
//! | `reason` | string or null | `null` for `ok`, otherwise why the op was refused or failed, cut to 1 KiB the same way |
//!
//! `NotRoot`, `NoCaller` and `AuditFailed` write no line. A helper killed while
//! its op runs writes none either.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod audit;
pub mod exit;
pub mod input;
mod query;
pub mod recheck;
pub mod runner;
pub mod system;

#[cfg(test)]
mod test_support;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Read, Write};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::audit::{AuditError, AuditLocation, AuditSink, Outcome};
use crate::exit::Exit;
use crate::input::STDIN_MAX_BYTES;
use crate::runner::Runner;
use crate::system::{ProbeError, System};

/// Why a snapshot may not be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protected {
    /// Snapshot 0, which is the live system, not a snapshot.
    Zero,
    /// The snapshot mounted as `/`: the system is running from it.
    Running,
    /// The snapshot that is the btrfs default subvolume, which the next boot
    /// mounts as `/`.
    Default,
}

/// Why the helper refused an op before running any of it.
///
/// Each variant ends the run with one [`Exit`], given by [`Refusal::exit`].
/// Its message is the reason the helper writes to stderr and the audit line.
#[derive(Debug)]
pub enum Refusal {
    /// Command-line arguments were given. The helper takes none. Ends as
    /// [`Exit::BadInput`].
    Arguments,
    /// stdin holds more than [`STDIN_MAX_BYTES`]. Ends as [`Exit::BadInput`].
    TooLarge,
    /// stdin could not be read. Ends as [`Exit::BadInput`].
    Unreadable(io::Error),
    /// stdin is not one valid op: not JSON, an unknown op or field, data after
    /// the op, or an op that fails `validate()`. Holds the serde_json or
    /// [`OpError`](leteo_core::domain::OpError) message. Ends as
    /// [`Exit::BadInput`].
    Invalid(String),
    /// A package to remove is not an orphan, as `pacman -Qdtq` lists them.
    /// Holds its name. Ends as [`Exit::Rejected`].
    NotAnOrphan(String),
    /// No snapper config has this name. Holds the name. Ends as
    /// [`Exit::Rejected`].
    UnknownConfig(String),
    /// A snapshot to delete is protected. Ends as [`Exit::Rejected`].
    ProtectedSnapshot {
        /// The snapshot's snapper number.
        id: u32,
        /// Why it may not be deleted.
        why: Protected,
    },
    /// A lookup the re-check needs failed, so the op is refused rather than
    /// run unchecked. Ends as [`Exit::ProbeFailed`].
    Probe(ProbeError),
}

impl Refusal {
    /// The exit this refusal ends the run with: [`Exit::BadInput`],
    /// [`Exit::Rejected`] or [`Exit::ProbeFailed`].
    pub fn exit(&self) -> Exit {
        match self {
            Self::Arguments | Self::TooLarge | Self::Unreadable(_) | Self::Invalid(_) => {
                Exit::BadInput
            }
            Self::NotAnOrphan(_) | Self::UnknownConfig(_) | Self::ProtectedSnapshot { .. } => {
                Exit::Rejected
            }
            Self::Probe(_) => Exit::ProbeFailed,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arguments => write!(f, "the helper takes no arguments"),
            Self::TooLarge => write!(f, "stdin is larger than {STDIN_MAX_BYTES} bytes"),
            Self::Unreadable(e) => write!(f, "could not read stdin: {e}"),
            Self::Invalid(message) => write!(f, "stdin is not a valid op: {message}"),
            Self::NotAnOrphan(package) => write!(f, "package {package:?} is not an orphan"),
            Self::UnknownConfig(config) => write!(f, "there is no snapper config {config:?}"),
            Self::ProtectedSnapshot { id, why } => match why {
                Protected::Zero => write!(f, "snapshot {id} is the live system"),
                Protected::Running => write!(f, "snapshot {id} is the one mounted as /"),
                Protected::Default => write!(
                    f,
                    "snapshot {id} is the default subvolume, which the next boot mounts as /"
                ),
            },
            Self::Probe(e) => write!(f, "could not re-check the op: {e}"),
        }
    }
}

impl std::error::Error for Refusal {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable(e) => Some(e),
            Self::Probe(e) => Some(e),
            Self::Arguments
            | Self::TooLarge
            | Self::Invalid(_)
            | Self::NotAnOrphan(_)
            | Self::UnknownConfig(_)
            | Self::ProtectedSnapshot { .. } => None,
        }
    }
}

/// Runs the helper once: checks who is asking, reads one op from `stdin`,
/// checks it again as root, runs its commands through `runner`, or for a query
/// op captures them through `system`, and records the run in the audit log at
/// `audit`. Returns the [`Exit`] the process ends with.
///
/// It works in this fixed order. A step that refuses ends the run, and no
/// later step starts:
///
/// 1. **Privilege.** The effective uid must be 0, or the exit is
///    [`Exit::NotRoot`]. `PKEXEC_UID` must then be a decimal `u32` of ASCII
///    digits only, or the exit is [`Exit::NoCaller`]. Neither is audited, and
///    stdin is not read.
/// 2. **Audit preparation.** The audit log is created or checked, rotated and
///    opened. If that fails the exit is [`Exit::AuditFailed`]: nothing is
///    read, probed or run, and no line is written.
/// 3. **Arguments.** `args` must be empty, or the exit is
///    [`Exit::BadInput`].
/// 4. **Input.** `stdin` must hold one valid op, under the
///    [`STDIN_MAX_BYTES`] cap, or the exit is [`Exit::BadInput`].
/// 5. **Re-check.** [`recheck`](recheck::recheck) checks the op against the
///    live system through `system`. A refusal ends as [`Exit::Rejected`] or
///    [`Exit::ProbeFailed`].
/// 6. **Build.** For an action op, its
///    [`commands()`](leteo_core::domain::PrivilegedOp::commands) are built
///    here and nowhere else. Its one-line `command()` is never run. A query
///    op skips steps 6 and 7: it discovers its targets through `system`,
///    builds each argv with `leteo-core`'s snapshot-query builders and
///    captures it through `system`, never through `runner`. A target whose
///    capture exits non-zero is `failed` in the document; a discovery that
///    cannot be read ends as [`Exit::ProbeFailed`], a capture that cannot
///    start as [`Exit::ToolMissing`], and one that times out or prints
///    non-UTF-8 as [`Exit::OpFailed`].
/// 7. **Run.** Each argv runs through `runner` in turn, until the first that
///    cannot start ([`Exit::ToolMissing`]) or does not exit 0
///    ([`Exit::OpFailed`]). The argvs after it never run.
/// 8. **Record.** One line is appended to the audit log, for an op that ran
///    and for a refusal from steps 3 to 5. If an op ran but its line could not
///    be written, the exit becomes [`Exit::AuditIncomplete`]. A refusal keeps
///    its own exit.
/// 9. **Answer.** A query op that ends [`Exit::Ok`] writes its document to
///    `stdout`: one compact JSON object and a `\n`, in one write.
///
/// Before each argv runs or is captured, it writes
/// `leteo-helper: $ <argv joined by spaces>` to `stderr`. On any exit but
/// [`Exit::Ok`] it then writes one `leteo-helper: <reason>` line. Errors
/// writing to `stderr` or `stdout` are ignored. An action op writes nothing of
/// its own to `stdout`, and a query op that ends any other way than
/// [`Exit::Ok`] writes nothing to it.
pub fn run(
    args: &[OsString],
    stdin: &mut dyn Read,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
    system: &dyn System,
    runner: &mut dyn Runner,
    audit: &AuditLocation,
) -> Exit {
    let timestamp = unix_seconds(SystemTime::now());
    let started = Instant::now();

    // 1. Privilege: before anything is audited or read.
    let pkexec_uid = match caller(system) {
        Ok(uid) => uid,
        Err((exit, reason)) => return end(stderr, exit, &reason),
    };

    // 2. Audit preparation: without a log, nothing is read, probed or run.
    let mut sink = match audit::prepare(audit) {
        Ok(sink) => sink,
        Err(e) => return end(stderr, Exit::AuditFailed, &e.to_string()),
    };

    // 3–4. Arguments and input.
    let op = match input::read_op(args, stdin) {
        Ok(op) => op,
        Err(refusal) => {
            let outcome = Outcome::Refused {
                op: None,
                refusal: &refusal,
            };
            return record(&mut sink, stderr, timestamp, pkexec_uid, started, &outcome);
        }
    };

    // 5. Re-check.
    if let Err(refusal) = recheck::recheck(&op, system) {
        let outcome = Outcome::Refused {
            op: Some(&op),
            refusal: &refusal,
        };
        return record(&mut sink, stderr, timestamp, pkexec_uid, started, &outcome);
    }

    // 6–7 for a query op: capture, then 8–9: record and answer.
    if op.is_query() {
        let query = query::run(&op, system, stderr);
        let outcome = Outcome::Ran {
            op: &op,
            argvs: &query.argvs,
            execution: &query.execution,
        };
        let exit = record(&mut sink, stderr, timestamp, pkexec_uid, started, &outcome);
        if exit == Exit::Ok {
            let _ = stdout
                .write_all(query.document.as_bytes())
                .and_then(|()| stdout.flush());
        }
        return exit;
    }

    // 6. Build: the one `commands()` call in the crate (C3).
    let argvs = op.commands();

    // 7. Run.
    let execution = runner::execute(&argvs, runner, stderr);

    // 8. Record.
    let outcome = Outcome::Ran {
        op: &op,
        argvs: &argvs,
        execution: &execution,
    };
    record(&mut sink, stderr, timestamp, pkexec_uid, started, &outcome)
}

/// Step 1: the uid that asked pkexec for this run, once the helper is known
/// to run as root. Otherwise the exit, [`Exit::NotRoot`] or
/// [`Exit::NoCaller`], and why.
fn caller(system: &dyn System) -> Result<u32, (Exit, String)> {
    match system.euid() {
        Some(0) => {}
        Some(euid) => {
            return Err((
                Exit::NotRoot,
                format!("the helper must run as root, through pkexec, not as uid {euid}"),
            ));
        }
        None => {
            return Err((
                Exit::NotRoot,
                "could not read the helper's effective uid".to_owned(),
            ));
        }
    }
    match system.pkexec_uid() {
        Some(raw) => caller_uid(&raw)
            .ok_or_else(|| (Exit::NoCaller, format!("PKEXEC_UID {raw:?} is not a uid"))),
        None => Err((
            Exit::NoCaller,
            "PKEXEC_UID is not set: the helper runs only through pkexec".to_owned(),
        )),
    }
}

/// `PKEXEC_UID` as a uid: a decimal `u32` written in ASCII digits only, so no
/// sign, space or other text, and valid UTF-8.
fn caller_uid(raw: &OsStr) -> Option<u32> {
    let text = raw.to_str()?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Step 8: appends the audit line for `outcome` to `sink`, and ends the run as
/// [`recorded`] decides. The line's duration runs from `started` to just
/// before it is serialised.
fn record(
    sink: &mut AuditSink,
    stderr: &mut dyn Write,
    timestamp: i64,
    pkexec_uid: u32,
    started: Instant,
    outcome: &Outcome<'_>,
) -> Exit {
    let line = audit::line(timestamp, pkexec_uid, outcome, started.elapsed());
    let written = sink.append(&line);
    let exit = recorded(outcome.exit(), &written);
    if exit == Exit::Ok {
        return exit;
    }
    // The line may be missing, so stderr says what the op did either way.
    let what = outcome
        .reason()
        .unwrap_or_else(|| "the op succeeded".to_owned());
    match written {
        Ok(()) => end(stderr, exit, &what),
        Err(e) => end(stderr, exit, &format!("{what}, but {e}")),
    }
}

/// The exit a run ends with, from the exit its op or refusal gave and whether
/// its audit line was `written`.
///
/// An op that ran, whatever its result, ends as [`Exit::AuditIncomplete`] when
/// its line could not be written, so the caller knows the log is missing it.
/// A refusal keeps its own exit: nothing ran, and that is what the caller
/// most needs to know.
fn recorded(exit: Exit, written: &Result<(), AuditError>) -> Exit {
    if written.is_ok() {
        return exit;
    }
    match exit {
        Exit::Ok | Exit::OpFailed | Exit::ToolMissing => Exit::AuditIncomplete,
        Exit::BadInput
        | Exit::NotRoot
        | Exit::NoCaller
        | Exit::Rejected
        | Exit::ProbeFailed
        | Exit::AuditFailed
        | Exit::AuditIncomplete => exit,
    }
}

/// Writes `reason` to `stderr` as the helper's one line on why the run ended
/// as `exit`, and returns `exit`. A write error is ignored.
fn end(stderr: &mut dyn Write, exit: Exit, reason: &str) -> Exit {
    let _ = writeln!(stderr, "leteo-helper: {reason}");
    exit
}

/// `now` as Unix seconds (D30), negative before 1970.
fn unix_seconds(now: SystemTime) -> i64 {
    match now.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |secs| -secs),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::error::Error;
    use std::os::unix::ffi::OsStringExt;
    use std::time::Duration;

    use leteo_core::domain::PrivilegedOp;
    use serde_json::{json, Value};

    use super::*;
    use crate::test_support::{
        audit_lines, audit_location, exited, run_with, CountingReader, FakeRunner, FakeSystem,
        AUDIT_KEYS,
    };

    /// A valid op that needs no lookup: a run that refuses it refused for
    /// another reason.
    const COREDUMP_CLEAN: &str = r#"{"op":"coredump-clean"}"#;

    /// `paccache-trim` keeping one installed and no uninstalled version: two
    /// argvs.
    const PACCACHE_TRIM: &str = r#"{"op":"paccache-trim","keep":1,"keepUninstalled":0}"#;

    /// Runs the helper with no arguments over `stdin`, with fakes, and returns
    /// its exit and what it wrote to stderr. Every caller sends an action op
    /// or input that is refused, so it asserts that nothing was written to
    /// stdout.
    fn run_faked(
        stdin: &mut CountingReader,
        system: &FakeSystem,
        runner: &mut FakeRunner,
        audit: &AuditLocation,
    ) -> (Exit, String) {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let exit = run(&[], stdin, &mut stdout, &mut stderr, system, runner, audit);
        assert_eq!(stdout, b"", "{exit:?}");
        (exit, String::from_utf8(stderr).unwrap())
    }

    /// Asserts that a run on `system` ends as `expected` before touching
    /// anything: stdin is never read, nothing is probed or run, the audit
    /// directory is not created, and stderr holds the one line saying why.
    fn assert_refused_before_anything(system: &FakeSystem, expected: Exit) {
        let case = format!("euid {:?}, PKEXEC_UID {:?}", system.euid, system.pkexec_uid);
        let (dir, audit) = audit_location();
        let mut stdin = CountingReader::new(COREDUMP_CLEAN);
        let mut runner = FakeRunner::default();
        let (exit, stderr) = run_faked(&mut stdin, system, &mut runner, &audit);
        assert_eq!(exit, expected, "{case}");
        assert_eq!(stdin.reads, 0, "{case}");
        assert_eq!(system.calls(), Vec::<&str>::new(), "{case}");
        assert_eq!(runner.calls, Vec::<Vec<String>>::new(), "{case}");
        assert!(!dir.exists(), "{case}");
        assert_eq!(stderr.lines().count(), 1, "{case}: {stderr:?}");
        assert!(stderr.starts_with("leteo-helper: "), "{case}: {stderr:?}");
    }

    #[test]
    fn refuses_when_euid_is_not_zero() {
        for euid in [Some(1000), None] {
            let mut system = FakeSystem::safe();
            system.euid = euid;
            assert_refused_before_anything(&system, Exit::NotRoot);
        }
    }

    #[test]
    fn refuses_when_pkexec_uid_is_missing_or_not_a_uid() {
        let cases = [
            None,
            Some(OsString::from("")),
            Some(OsString::from("abc")),
            Some(OsString::from("-1")),
            Some(OsString::from(" 1000")),
            Some(OsString::from("4294967296")),
            Some(OsString::from("+1000")),
            Some(OsString::from("1000\n")),
            Some(OsString::from_vec(b"10\xff00".to_vec())),
        ];
        for pkexec_uid in cases {
            let mut system = FakeSystem::safe();
            system.pkexec_uid = pkexec_uid;
            assert_refused_before_anything(&system, Exit::NoCaller);
        }
    }

    #[test]
    fn reads_pkexec_uid_as_a_decimal_u32() {
        let cases = [
            ("0", 0),
            ("1000", 1000),
            ("01000", 1000),
            ("4294967295", u32::MAX),
        ];
        for (raw, uid) in cases {
            assert_eq!(caller_uid(OsStr::new(raw)), Some(uid), "{raw:?}");
        }
    }

    /// How the reason of a [`Refusal::Invalid`] starts.
    const INVALID: &str = "stdin is not a valid op: ";

    /// Asserts that a run given `args` and `stdin` ends as `BadInput` before any
    /// command is built: nothing is probed or run, the exit is not one of
    /// pkexec's, and exactly one audit line is appended, a refusal with no op
    /// and no argv. Returns the line's reason, which stderr also gives.
    fn assert_bad_input(args: &[OsString], stdin: &str) -> String {
        let case = (args, stdin);
        let system = FakeSystem::safe();
        let (dir, audit) = audit_location();
        let mut runner = FakeRunner::default();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let exit = run(
            args,
            &mut CountingReader::new(stdin),
            &mut stdout,
            &mut stderr,
            &system,
            &mut runner,
            &audit,
        );

        assert_eq!(exit, Exit::BadInput, "{case:?}");
        assert_eq!(stdout, b"", "{case:?}");
        assert!(!matches!(exit.code(), 126 | 127), "{case:?}");
        assert_eq!(runner.calls, Vec::<Vec<String>>::new(), "{case:?}");
        assert_eq!(system.calls(), Vec::<&str>::new(), "{case:?}");

        let lines = audit_lines(&dir);
        assert_eq!(lines.len(), 1, "{case:?}: {lines:?}");
        let line = &lines[0];
        assert_eq!(line["result"], "refused", "{case:?}");
        assert_eq!(line["argv"], Value::Null, "{case:?}");
        assert_eq!(line["exit"], 2, "{case:?}");
        assert_eq!(line["statuses"], json!([]), "{case:?}");
        assert_eq!(line["op"], Value::Null, "{case:?}");
        assert_eq!(line["args"], Value::Null, "{case:?}");

        let reason = line["reason"].as_str().unwrap().to_owned();
        let stderr = String::from_utf8(stderr).unwrap();
        assert_eq!(stderr, format!("leteo-helper: {reason}\n"), "{case:?}");
        reason
    }

    /// Asserts that each of `cases`, sent on stdin with no arguments, ends as
    /// `BadInput` before any command is built because it is not a valid op.
    fn assert_invalid_before_building(cases: &[&str]) {
        for case in cases {
            let reason = assert_bad_input(&[], case);
            assert!(reason.starts_with(INVALID), "{case:?}: {reason}");
        }
    }

    #[test]
    fn rejects_non_json_stdin_before_building_a_command() {
        assert_invalid_before_building(&["not json", "", r#"{"op":"#]);
    }

    #[test]
    fn rejects_an_unknown_op_before_building_a_command() {
        assert_invalid_before_building(&[r#"{"op":"rm-rf"}"#, r#"{"op":"quota-enable"}"#]);
    }

    #[test]
    fn rejects_a_path_like_field_before_building_a_command() {
        assert_invalid_before_building(&[
            r#"{"op":"coredump-clean","path":"/"}"#,
            r#"{"op":"docker-prune","all":true,"path":"/var/lib/docker"}"#,
            r#"{"op":"snapper-delete","config":"../root","ids":[1]}"#,
            r#"{"op":"remove-orphans","packages":["/etc/passwd"]}"#,
        ]);
    }

    #[test]
    fn rejects_a_package_name_starting_with_a_dash_before_building_a_command() {
        assert_invalid_before_building(&[
            r#"{"op":"remove-orphans","packages":["libfoo","-Rdd"]}"#,
        ]);
    }

    #[test]
    fn rejects_command_line_arguments() {
        let cases = [
            vec![OsString::from("--help")],
            vec![OsString::from("")],
            vec![OsString::from("/etc/passwd")],
            vec![OsString::from("-")],
            vec![OsString::from(COREDUMP_CLEAN)],
            vec![OsString::from("--"), OsString::from("x")],
            vec![OsString::from_vec(b"\xff".to_vec())],
        ];
        for args in cases {
            let reason = assert_bad_input(&args, COREDUMP_CLEAN);
            assert_eq!(reason, Refusal::Arguments.to_string(), "{args:?}");
        }
    }

    #[test]
    fn rejects_stdin_over_the_size_cap() {
        // A valid op padded with spaces, so only its size can refuse it.
        let len = usize::try_from(STDIN_MAX_BYTES + 1).unwrap();
        let stdin = COREDUMP_CLEAN.to_owned() + &" ".repeat(len - COREDUMP_CLEAN.len());
        assert_eq!(stdin.len(), len);
        let reason = assert_bad_input(&[], &stdin);
        assert_eq!(reason, Refusal::TooLarge.to_string());
    }

    #[test]
    fn rejects_trailing_data_after_the_op() {
        assert_invalid_before_building(&[r#"{"op":"coredump-clean"}{"op":"coredump-clean"}"#]);
    }

    #[test]
    fn runs_exactly_the_commands_of_every_op() {
        let cases = [
            (
                PACCACHE_TRIM,
                PrivilegedOp::PaccacheTrim {
                    keep: 1,
                    keep_uninstalled: 0,
                },
            ),
            (
                r#"{"op":"journal-vacuum","maxSizeBytes":524288000}"#,
                PrivilegedOp::JournalVacuum {
                    max_size_bytes: 524_288_000,
                },
            ),
            (
                r#"{"op":"remove-orphans","packages":["libfoo","python-bar"]}"#,
                PrivilegedOp::RemoveOrphans {
                    packages: vec!["libfoo".to_owned(), "python-bar".to_owned()],
                },
            ),
            (
                r#"{"op":"flatpak-uninstall-unused"}"#,
                PrivilegedOp::FlatpakUninstallUnused,
            ),
            (COREDUMP_CLEAN, PrivilegedOp::CoredumpClean),
            (
                r#"{"op":"snapper-delete","config":"root","ids":[12,13]}"#,
                PrivilegedOp::SnapperDelete {
                    config: "root".to_owned(),
                    ids: vec![12, 13],
                },
            ),
            (
                r#"{"op":"docker-prune","all":false}"#,
                PrivilegedOp::DockerPrune { all: false },
            ),
            (
                r#"{"op":"docker-prune","all":true}"#,
                PrivilegedOp::DockerPrune { all: true },
            ),
        ];
        // Action ops only: a query op renders no argv, and the helper builds
        // its argvs after discovery as root.
        assert!(cases.iter().all(|(_, op)| !op.is_query()), "{cases:?}");
        let names: BTreeSet<String> = cases
            .iter()
            .map(|(_, op)| serde_json::to_value(op).unwrap()["op"].to_string())
            .collect();
        assert_eq!(names.len(), 7, "one case of each action op: {names:?}");

        for (json, op) in cases {
            // Every package is an orphan, the config exists, and `/` is the
            // plain subvolume `/@` with the top level as the default, so no
            // snapshot is protected.
            let mut system = FakeSystem::safe();
            system.orphans = Ok("libfoo\npython-bar\n");
            let (_, audit) = audit_location();
            let mut runner = FakeRunner::default();
            // An action op writes nothing of its own to stdout: `run_faked`
            // asserts it.
            let (exit, stderr) =
                run_faked(&mut CountingReader::new(json), &system, &mut runner, &audit);

            assert_eq!(exit, Exit::Ok, "{json}: {stderr}");
            assert_eq!(system.captured(), Vec::<Vec<String>>::new(), "{json}");
            assert_eq!(runner.calls, op.commands(), "{json}");
            assert_eq!(runner.calls.first(), Some(&op.command()), "{json}");
            for argv in &runner.calls {
                assert!(argv[0].starts_with("/usr/bin/"), "{json}: {argv:?}");
            }
            if matches!(op, PrivilegedOp::PaccacheTrim { .. }) {
                assert_eq!(runner.calls.len(), 2, "{json}");
            }
            // An `Ok` run writes its command lines and no reason.
            assert_eq!(stderr.lines().count(), runner.calls.len(), "{stderr}");
            assert!(
                stderr
                    .lines()
                    .all(|l| l.starts_with("leteo-helper: $ /usr/bin/")),
                "{stderr}"
            );
        }
    }

    #[test]
    fn appends_one_json_line_with_every_field() {
        let op = PrivilegedOp::PaccacheTrim {
            keep: 1,
            keep_uninstalled: 0,
        };
        let system = FakeSystem::safe();
        assert_eq!(system.pkexec_uid, Some(OsString::from("1000")));
        let (dir, audit) = audit_location();
        let run_once = || {
            let mut stdin = CountingReader::new(PACCACHE_TRIM);
            run_faked(&mut stdin, &system, &mut FakeRunner::default(), &audit).0
        };

        assert_eq!(run_once(), Exit::Ok);
        let lines = audit_lines(&dir);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        let keys: BTreeSet<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(AUDIT_KEYS));
        assert_eq!(line["op"], "paccache-trim");
        assert_eq!(line["args"], json!({"keep": 1, "keepUninstalled": 0}));
        assert_eq!(line["argv"], json!(op.commands()));
        assert_eq!(line["statuses"], json!([0, 0]));
        assert_eq!(line["result"], "ok");
        assert_eq!(line["exit"], 0);
        assert_eq!(line["pkexecUid"], 1000);
        assert_eq!(line["reason"], Value::Null);
        assert!(line["timestamp"].as_i64().is_some_and(|t| t > 0), "{line}");
        assert!(line["durationMs"].as_u64().is_some(), "{line}");

        assert_eq!(run_once(), Exit::Ok);
        let lines = audit_lines(&dir);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1]["op"], "paccache-trim");
    }

    #[test]
    fn a_failed_op_says_why_on_stderr_and_in_its_audit_line() {
        let (dir, audit) = audit_location();
        let mut runner = FakeRunner::scripted([Ok(exited(1))]);
        let (exit, stderr) = run_faked(
            &mut CountingReader::new(PACCACHE_TRIM),
            &FakeSystem::safe(),
            &mut runner,
            &audit,
        );
        assert_eq!(exit, Exit::OpFailed);
        assert_eq!(runner.calls.len(), 1);
        assert_eq!(
            stderr,
            "leteo-helper: $ /usr/bin/paccache -r -k 1\n\
             leteo-helper: /usr/bin/paccache exited with status 1\n"
        );
        let lines = audit_lines(&dir);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["result"], "failed");
        assert_eq!(lines[0]["exit"], 1);
        assert_eq!(lines[0]["statuses"], json!([1]));
        assert_eq!(lines[0]["reason"], "/usr/bin/paccache exited with status 1");
    }

    #[test]
    fn a_recheck_refusal_is_audited_with_its_op_and_no_argv() {
        let (dir, audit) = audit_location();
        let mut runner = FakeRunner::default();
        let (exit, stderr) = run_faked(
            &mut CountingReader::new(r#"{"op":"remove-orphans","packages":["firefox"]}"#),
            &FakeSystem::safe(),
            &mut runner,
            &audit,
        );
        assert_eq!(exit, Exit::Rejected);
        assert_eq!(runner.calls, Vec::<Vec<String>>::new());
        assert_eq!(
            stderr,
            "leteo-helper: package \"firefox\" is not an orphan\n"
        );
        let lines = audit_lines(&dir);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["op"], "remove-orphans");
        assert_eq!(lines[0]["args"], json!({"packages": ["firefox"]}));
        assert_eq!(lines[0]["argv"], Value::Null);
        assert_eq!(lines[0]["statuses"], json!([]));
        assert_eq!(lines[0]["result"], "refused");
        assert_eq!(lines[0]["exit"], 5);
    }

    #[test]
    fn a_tool_that_cannot_start_is_audited_as_failed_with_the_statuses_before_it() {
        let (dir, audit) = audit_location();
        let runner = FakeRunner::scripted([Ok(exited(0)), Err(io::ErrorKind::NotFound.into())]);
        let ran = run_with(PACCACHE_TRIM, &FakeSystem::safe(), runner, &audit);
        assert_eq!(ran.exit, Exit::ToolMissing);
        assert_eq!(ran.argvs.len(), 2);
        let lines = audit_lines(&dir);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["result"], "failed");
        assert_eq!(lines[0]["exit"], 7);
        assert_eq!(lines[0]["statuses"], json!([0]));
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(
            reason.starts_with("could not run /usr/bin/paccache: "),
            "{reason}"
        );
        assert!(ran.stderr.ends_with(&format!("leteo-helper: {reason}\n")));
    }

    /// The result of a line write that failed, as on a full disk.
    fn write_failed() -> Result<(), AuditError> {
        Err(AuditError::Write(io::ErrorKind::StorageFull.into()))
    }

    #[test]
    fn an_audit_write_failure_after_the_op_ran_exits_audit_incomplete() {
        for exit in [Exit::Ok, Exit::OpFailed, Exit::ToolMissing] {
            assert_eq!(
                recorded(exit, &write_failed()),
                Exit::AuditIncomplete,
                "{exit:?}"
            );
            assert_eq!(recorded(exit, &Ok(())), exit, "{exit:?}");
        }
    }

    #[test]
    fn an_audit_write_failure_after_a_refusal_keeps_its_exit() {
        for exit in [Exit::BadInput, Exit::Rejected, Exit::ProbeFailed] {
            assert_eq!(recorded(exit, &write_failed()), exit, "{exit:?}");
            assert_eq!(recorded(exit, &Ok(())), exit, "{exit:?}");
        }
    }

    #[test]
    fn unix_seconds_counts_from_the_epoch_either_way() {
        let cases = [
            (
                UNIX_EPOCH + Duration::from_secs(1_791_300_000),
                1_791_300_000,
            ),
            (UNIX_EPOCH + Duration::from_millis(1_999), 1),
            (UNIX_EPOCH, 0),
            (UNIX_EPOCH - Duration::from_secs(5), -5),
        ];
        for (now, seconds) in cases {
            assert_eq!(unix_seconds(now), seconds, "{now:?}");
        }
    }

    /// This crate's manifest, as built.
    const MANIFEST: &str = include_str!("../Cargo.toml");

    /// The only tables the manifest may hold. `[[bin]]` is the binary target.
    const ALLOWED_TABLES: [&str; 4] = ["[package]", "[lints]", "[dependencies]", "[[bin]]"];

    #[test]
    fn depends_only_on_leteo_core_and_serde_json() {
        // There is no toml crate to parse with, and adding one is a Gate, so
        // the manifest is read line by line. A line this reader does not
        // understand fails the test instead of being skipped.
        let mut table = None;
        let mut dependencies = BTreeMap::new();
        for line in MANIFEST.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                assert!(ALLOWED_TABLES.contains(&line), "unexpected table {line}");
                table = Some(line);
                continue;
            }
            // A top-level key such as `dependencies.x = …` would declare a
            // dependency outside `[dependencies]`.
            let Some(table) = table else {
                panic!("key outside any table: {line}");
            };
            if table == "[dependencies]" {
                let (key, value) = line.split_once('=').unwrap_or((line, ""));
                dependencies.insert(key.trim().trim_matches('"'), value.trim());
            }
        }

        // The values are pinned too: a feature can pull in another crate.
        let expected = BTreeMap::from([
            ("leteo-core", r#"{ path = "../leteo-core" }"#),
            ("serde_json", r#""1""#),
        ]);
        assert_eq!(dependencies, expected);
        assert!(
            !MANIFEST.to_ascii_lowercase().contains("tauri"),
            "the helper must not mention tauri"
        );
    }

    /// One refusal of every variant, and of every [`Protected`] reason, with
    /// the exit it must end the run with and its message.
    fn every_refusal() -> Vec<(Refusal, Exit, &'static str)> {
        vec![
            (
                Refusal::Arguments,
                Exit::BadInput,
                "the helper takes no arguments",
            ),
            (
                Refusal::TooLarge,
                Exit::BadInput,
                "stdin is larger than 65536 bytes",
            ),
            (
                Refusal::Unreadable(io::Error::other("the pipe broke")),
                Exit::BadInput,
                "could not read stdin: the pipe broke",
            ),
            (
                Refusal::Invalid("unknown variant `rm-rf`".to_owned()),
                Exit::BadInput,
                "stdin is not a valid op: unknown variant `rm-rf`",
            ),
            (
                Refusal::NotAnOrphan("firefox".to_owned()),
                Exit::Rejected,
                r#"package "firefox" is not an orphan"#,
            ),
            (
                Refusal::UnknownConfig("home".to_owned()),
                Exit::Rejected,
                r#"there is no snapper config "home""#,
            ),
            (
                Refusal::ProtectedSnapshot {
                    id: 0,
                    why: Protected::Zero,
                },
                Exit::Rejected,
                "snapshot 0 is the live system",
            ),
            (
                Refusal::ProtectedSnapshot {
                    id: 42,
                    why: Protected::Running,
                },
                Exit::Rejected,
                "snapshot 42 is the one mounted as /",
            ),
            (
                Refusal::ProtectedSnapshot {
                    id: 7,
                    why: Protected::Default,
                },
                Exit::Rejected,
                "snapshot 7 is the default subvolume, which the next boot mounts as /",
            ),
            (
                Refusal::Probe(ProbeError::TimedOut {
                    tool: "pacman",
                    after: Duration::from_secs(10),
                }),
                Exit::ProbeFailed,
                "could not re-check the op: pacman did not finish within 10 s",
            ),
        ]
    }

    #[test]
    fn every_refusal_ends_as_its_documented_exit() {
        for (refusal, exit, _) in every_refusal() {
            assert_eq!(refusal.exit(), exit, "{refusal:?}");
        }
    }

    #[test]
    fn every_refusal_says_why() {
        for (refusal, _, message) in every_refusal() {
            assert_eq!(refusal.to_string(), message, "{refusal:?}");
        }
    }

    #[test]
    fn a_refusal_keeps_the_error_it_wraps_as_its_source() {
        for (refusal, _, _) in every_refusal() {
            let wraps = matches!(refusal, Refusal::Unreadable(_) | Refusal::Probe(_));
            assert_eq!(refusal.source().is_some(), wraps, "{refusal:?}");
        }
    }
}
