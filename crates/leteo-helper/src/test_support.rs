//! Helpers shared by this crate's unit tests. Compiled under `#[cfg(test)]`
//! only, so none of it is in the built binary.
//!
//! Fixtures are left under `temp_dir()` with the `leteo-helper-` prefix: tests
//! never delete (AGENTS.md §6), and `/tmp` is a tmpfs cleared at boot on Arch.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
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
use crate::system::{
    capture_tool, Captured, ProbeError, System, QUERY_TIMEOUT, SNAPPER_CONFIG_LIST,
};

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
    /// Every argv the system captured, in order.
    pub captured: Vec<Vec<String>>,
    /// What it wrote to stdout.
    pub stdout: String,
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
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = crate::run(
        &[],
        &mut stdin,
        &mut stdout,
        &mut stderr,
        system,
        &mut runner,
        loc,
    );
    Ran {
        exit,
        reads: stdin.reads,
        probes: system.calls(),
        argvs: runner.calls,
        captured: system.captured(),
        stdout: String::from_utf8(stdout).unwrap(),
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

/// How a scripted capture fails: as the real one does when its tool cannot be
/// started, misses its deadline or prints non-UTF-8.
#[derive(Debug, Clone, Copy)]
pub enum CaptureFailure {
    /// A [`ProbeError::Spawn`] of that kind.
    Spawn(io::ErrorKind),
    /// A [`ProbeError::TimedOut`] after the query deadline.
    TimedOut,
    /// A [`ProbeError::NotUtf8`].
    NotUtf8,
}

/// A [`System`] that looks at nothing and runs nothing. Each lookup gives its
/// scripted answer, and each probe call is logged by its method's name, so a
/// test can tell which probes ran and in what order. A scripted error is that
/// kind of [`ProbeError::Spawn`], except for `snapper_configs`', which is a
/// [`ProbeError::Read`] as the real one's is. Each capture is recorded by its
/// argv, in order, and answered from `captures`.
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
    /// The snapper configs that exist, or the error the check and the
    /// listing fail with. The listing gives them sorted.
    pub configs: Result<Vec<&'static str>, io::ErrorKind>,
    /// The text of each config file `snapper_config` can read, by config.
    pub config_files: HashMap<&'static str, &'static str>,
    /// What `snapper_installed` gives.
    pub snapper_installed: bool,
    /// What the capture of each argv gives. Capturing an argv that is not
    /// here panics, so a test never passes on a capture it did not expect.
    pub captures: HashMap<Vec<String>, Result<Captured, CaptureFailure>>,
    /// The probe methods called, in order.
    calls: RefCell<Vec<&'static str>>,
    /// Every argv captured, in order.
    captured: RefCell<Vec<Vec<String>>>,
}

impl FakeSystem {
    /// A system that protects no snapshot but 0: root, asked by uid 1000,
    /// with `/` mounted from the plain subvolume `/@`, the top level as the
    /// default subvolume, snapper installed and the snapper configs `root`
    /// and `home`. It has no orphan, and no capture is scripted.
    pub fn safe() -> Self {
        Self {
            euid: Some(0),
            pkexec_uid: Some(OsString::from("1000")),
            orphans: Ok(""),
            fsroot: Ok("/@\n"),
            default_subvolume: Ok("ID 5 (FS_TREE)\n"),
            configs: Ok(vec!["root", "home"]),
            config_files: HashMap::new(),
            snapper_installed: true,
            captures: HashMap::new(),
            calls: RefCell::default(),
            captured: RefCell::default(),
        }
    }

    /// The probe methods called so far, in order.
    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.borrow().clone()
    }

    /// Every argv captured so far, in order.
    pub fn captured(&self) -> Vec<Vec<String>> {
        self.captured.borrow().clone()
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

    fn snapper_installed(&self) -> bool {
        self.calls.borrow_mut().push("snapper_installed");
        self.snapper_installed
    }

    fn snapper_configs(&self) -> Result<Vec<String>, ProbeError> {
        self.calls.borrow_mut().push("snapper_configs");
        let mut configs: Vec<String> = self
            .configs
            .clone()
            .map_err(|kind| ProbeError::Read {
                what: SNAPPER_CONFIG_LIST,
                source: kind.into(),
            })?
            .into_iter()
            .map(str::to_string)
            .collect();
        configs.sort_unstable();
        Ok(configs)
    }

    fn snapper_config(&self, config: &str) -> Option<String> {
        self.calls.borrow_mut().push("snapper_config");
        self.config_files.get(config).map(|text| text.to_string())
    }

    fn capture(&self, argv: &[String]) -> Result<Captured, ProbeError> {
        self.captured.borrow_mut().push(argv.to_vec());
        let Some(answer) = self.captures.get(argv) else {
            panic!("FakeSystem: no capture is scripted for {argv:?}");
        };
        let tool = capture_tool(argv.first().map_or("", String::as_str));
        answer.clone().map_err(|failure| match failure {
            CaptureFailure::Spawn(kind) => ProbeError::Spawn {
                tool,
                source: kind.into(),
            },
            CaptureFailure::TimedOut => ProbeError::TimedOut {
                tool,
                after: QUERY_TIMEOUT,
            },
            CaptureFailure::NotUtf8 => ProbeError::NotUtf8 { tool },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn a_fake_capture_answers_by_argv_and_records_each_in_order() {
        let listed = Captured {
            status: Some(0),
            stdout: "listed\n".to_string(),
            stderr: String::new(),
        };
        let mut system = FakeSystem::safe();
        system
            .captures
            .insert(argv(&["/usr/bin/btrfs", "a"]), Ok(listed.clone()));
        system.captures.insert(
            argv(&["/usr/bin/snapper", "b"]),
            Err(CaptureFailure::Spawn(io::ErrorKind::NotFound)),
        );
        system.captures.insert(
            argv(&["/usr/bin/btrfs", "c"]),
            Err(CaptureFailure::TimedOut),
        );
        system
            .captures
            .insert(argv(&["/usr/bin/findmnt"]), Err(CaptureFailure::NotUtf8));

        assert_eq!(
            system.capture(&argv(&["/usr/bin/btrfs", "a"])).unwrap(),
            listed
        );
        let spawn = system.capture(&argv(&["/usr/bin/snapper", "b"]));
        assert!(
            matches!(&spawn, Err(ProbeError::Spawn { tool: "snapper", source })
                if source.kind() == io::ErrorKind::NotFound),
            "{spawn:?}"
        );
        let timed_out = system.capture(&argv(&["/usr/bin/btrfs", "c"]));
        assert!(
            matches!(timed_out, Err(ProbeError::TimedOut { tool: "btrfs", after })
                if after == QUERY_TIMEOUT),
            "{timed_out:?}"
        );
        let not_utf8 = system.capture(&argv(&["/usr/bin/findmnt"]));
        assert!(
            matches!(not_utf8, Err(ProbeError::NotUtf8 { tool: "findmnt" })),
            "{not_utf8:?}"
        );
        assert_eq!(
            system.captured(),
            [
                argv(&["/usr/bin/btrfs", "a"]),
                argv(&["/usr/bin/snapper", "b"]),
                argv(&["/usr/bin/btrfs", "c"]),
                argv(&["/usr/bin/findmnt"]),
            ]
        );
        assert!(system.calls().is_empty());
    }

    #[test]
    #[should_panic(expected = "no capture is scripted")]
    fn a_fake_capture_of_an_unscripted_argv_panics() {
        let _ = FakeSystem::safe().capture(&argv(&["/usr/bin/btrfs"]));
    }

    #[test]
    fn a_fake_snapper_lookup_gives_its_script() {
        let system = FakeSystem::safe();
        assert!(system.snapper_installed());
        assert_eq!(system.snapper_configs().unwrap(), ["home", "root"]);
        assert_eq!(system.calls(), ["snapper_installed", "snapper_configs"]);

        let system = FakeSystem {
            snapper_installed: false,
            configs: Err(io::ErrorKind::PermissionDenied),
            ..FakeSystem::safe()
        };
        assert!(!system.snapper_installed());
        let result = system.snapper_configs();
        assert!(
            matches!(&result, Err(ProbeError::Read { what: SNAPPER_CONFIG_LIST, source })
                if source.kind() == io::ErrorKind::PermissionDenied),
            "{result:?}"
        );
    }
}
