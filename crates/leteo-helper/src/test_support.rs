//! Helpers shared by this crate's unit tests. Compiled under `#[cfg(test)]`
//! only, so none of it is in the built binary.
//!
//! Fixtures are left under `temp_dir()` with the `leteo-helper-` prefix: tests
//! never delete (AGENTS.md §6), and `/tmp` is a tmpfs cleared at boot on Arch.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Cursor, Read};
use std::os::unix::fs::MetadataExt;
use std::os::unix::prelude::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::audit::{AuditLocation, AUDIT_FILE};
use crate::exit::Exit;
use crate::runner::Runner;
use crate::system::{ProbeError, System};

/// Tells apart the fixtures one test process creates within a nanosecond.
static N: AtomicU32 = AtomicU32::new(0);

/// Creates a new, empty directory under `temp_dir()` and returns its path.
pub fn fixture_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("leteo-helper-{}-{nanos}-{n}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

/// An audit directory that does not exist yet, in a new fixture, and the
/// [`AuditLocation`] for it. Its owner is the fixture's: the user running the
/// tests.
pub fn audit_location() -> (PathBuf, AuditLocation) {
    let fixture = fixture_dir();
    let owner = fs::metadata(&fixture).unwrap().uid();
    let dir = fixture.join("leteo");
    (dir.clone(), AuditLocation::at(dir, owner))
}

/// The keys every audit line has, and no others: the crate docs' audit-log
/// table.
pub const AUDIT_KEYS: [&str; 10] = [
    "timestamp",
    "pkexecUid",
    "op",
    "args",
    "argv",
    "statuses",
    "result",
    "exit",
    "durationMs",
    "reason",
];

/// The audit lines in `dir`, each parsed, or none when there is no audit
/// file. Asserts that a file ends with a `\n`, so every line is whole.
pub fn audit_lines(dir: &Path) -> Vec<Value> {
    let Ok(text) = fs::read_to_string(dir.join(AUDIT_FILE)) else {
        return Vec::new();
    };
    assert!(text.is_empty() || text.ends_with('\n'), "{text:?}");
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// What one run of the helper did.
#[derive(Debug)]
pub struct Ran {
    /// The exit it returned.
    pub exit: Exit,
    /// How many times it read stdin.
    pub reads: usize,
    /// The probe methods it called, in order.
    pub probes: Vec<&'static str>,
    /// Every argv the runner was asked to run, in order.
    pub argvs: Vec<Vec<String>>,
    /// What it wrote to stderr.
    pub stderr: String,
    /// Its audit directory.
    pub dir: PathBuf,
}

impl Ran {
    /// The audit lines in its audit directory now, each parsed.
    pub fn lines(&self) -> Vec<Value> {
        audit_lines(&self.dir)
    }
}

/// Runs the helper with no arguments over `json` as stdin, on `system`, with
/// `runner` and the audit log at `loc`.
pub fn run_with(
    json: &str,
    system: &FakeSystem,
    mut runner: FakeRunner,
    loc: &AuditLocation,
) -> Ran {
    let mut stdin = CountingReader::new(json);
    let mut stderr = Vec::new();
    let exit = crate::run(&[], &mut stdin, &mut stderr, system, &mut runner, loc);
    Ran {
        exit,
        reads: stdin.reads,
        probes: system.calls(),
        argvs: runner.calls,
        stderr: String::from_utf8(stderr).unwrap(),
        dir: loc.dir().to_path_buf(),
    }
}

/// The status of a child that exited with `code`.
pub fn exited(code: i32) -> ExitStatus {
    ExitStatus::from_raw(code << 8)
}

/// The status of a child that `signal` killed.
pub fn killed(signal: i32) -> ExitStatus {
    ExitStatus::from_raw(signal)
}

/// A stdin that counts its reads, so a test can tell it was never read.
#[derive(Debug)]
pub struct CountingReader {
    /// How many times `read` was called.
    pub reads: usize,
    /// What it holds, and how far it was read.
    text: Cursor<Vec<u8>>,
}

impl CountingReader {
    /// A stdin holding `text`.
    pub fn new(text: &str) -> Self {
        Self {
            reads: 0,
            text: Cursor::new(text.as_bytes().to_vec()),
        }
    }

    /// How many bytes were read from it.
    pub fn consumed(&self) -> u64 {
        self.text.position()
    }
}

impl Read for CountingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        self.text.read(buf)
    }
}

/// A [`Runner`] that runs nothing. It records every argv it is asked to run,
/// and answers each from its script in order, then with success once the
/// script runs out.
#[derive(Debug, Default)]
pub struct FakeRunner {
    /// Every argv it was asked to run, in order.
    pub calls: Vec<Vec<String>>,
    /// The answers still to give: a status, or an error as from a spawn.
    script: VecDeque<io::Result<ExitStatus>>,
}

impl FakeRunner {
    /// A runner that gives `script`'s answers, in order, before succeeding.
    pub fn scripted(script: impl IntoIterator<Item = io::Result<ExitStatus>>) -> Self {
        Self {
            calls: Vec::new(),
            script: script.into_iter().collect(),
        }
    }
}

impl Runner for FakeRunner {
    fn run(&mut self, argv: &[String]) -> io::Result<ExitStatus> {
        self.calls.push(argv.to_vec());
        self.script.pop_front().unwrap_or(Ok(exited(0)))
    }
}

/// A [`System`] that looks at nothing. Each lookup gives its scripted answer,
/// and each probe call is logged by its method's name, so a test can tell
/// which probes ran and in what order. A scripted error is that kind of
/// [`ProbeError::Spawn`].
#[derive(Debug)]
pub struct FakeSystem {
    /// What `euid` gives.
    pub euid: Option<u32>,
    /// What `pkexec_uid` gives.
    pub pkexec_uid: Option<OsString>,
    /// What `pacman -Qdtq` prints, or the error its probe fails with.
    pub orphans: Result<&'static str, io::ErrorKind>,
    /// What `findmnt -no FSROOT /` prints, or the error its probe fails with.
    pub fsroot: Result<&'static str, io::ErrorKind>,
    /// What `btrfs subvolume get-default /` prints, or the error its probe
    /// fails with.
    pub default_subvolume: Result<&'static str, io::ErrorKind>,
    /// The snapper configs that exist, or the error the check fails with.
    pub configs: Result<Vec<&'static str>, io::ErrorKind>,
    /// The probe methods called, in order.
    calls: RefCell<Vec<&'static str>>,
}

impl FakeSystem {
    /// A system that protects no snapshot but 0: root, asked by uid 1000,
    /// with `/` mounted from the plain subvolume `/@`, the top level as the
    /// default subvolume, and the snapper configs `root` and `home`. It has
    /// no orphan.
    pub fn safe() -> Self {
        Self {
            euid: Some(0),
            pkexec_uid: Some(OsString::from("1000")),
            orphans: Ok(""),
            fsroot: Ok("/@\n"),
            default_subvolume: Ok("ID 5 (FS_TREE)\n"),
            configs: Ok(vec!["root", "home"]),
            calls: RefCell::default(),
        }
    }

    /// The probe methods called so far, in order.
    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.borrow().clone()
    }

    /// Logs a call to `method` and gives `answer`, with a scripted error as
    /// `tool` failing to start.
    fn answer<T: Clone>(
        &self,
        method: &'static str,
        tool: &'static str,
        answer: &Result<T, io::ErrorKind>,
    ) -> Result<T, ProbeError> {
        self.calls.borrow_mut().push(method);
        answer.clone().map_err(|kind| ProbeError::Spawn {
            tool,
            source: kind.into(),
        })
    }
}

impl System for FakeSystem {
    fn euid(&self) -> Option<u32> {
        self.euid
    }

    fn pkexec_uid(&self) -> Option<OsString> {
        self.pkexec_uid.clone()
    }

    fn orphans(&self) -> Result<String, ProbeError> {
        self.answer("orphans", "pacman", &self.orphans)
            .map(str::to_string)
    }

    fn root_fsroot(&self) -> Result<String, ProbeError> {
        self.answer("root_fsroot", "findmnt", &self.fsroot)
            .map(str::to_string)
    }

    fn default_subvolume(&self) -> Result<String, ProbeError> {
        self.answer("default_subvolume", "btrfs", &self.default_subvolume)
            .map(str::to_string)
    }

    fn snapper_config_exists(&self, config: &str) -> Result<bool, ProbeError> {
        self.answer(
            "snapper_config_exists",
            "the snapper config check",
            &self.configs,
        )
        .map(|configs| configs.contains(&config))
    }
}
