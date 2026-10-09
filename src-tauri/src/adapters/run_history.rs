//! Keeps the history of finished Runs on disk, one JSON line per Run.
//!
//! The file is `<dir>/history/runs.jsonl`: the directory is created with
//! mode 0700 and the file with mode 0600. The directory's mode applies only
//! when it is created; one that already exists is left as it is. A file wider
//! than 0600 is tightened to 0600 through its open handle, never by path. A
//! Run is recorded by appending one line and syncing it, never by replacing
//! the file, so a crash costs at most the line being written. A path at the
//! history file that is not a regular file — a symlink included — is refused,
//! and nothing is written. So is a path swapped between its check and its
//! open: a missing file is created only if it is still missing, and an
//! existing one must still be the same regular file once open. A file that
//! appeared at a missing path is checked once more the same way, then kept.
//!
//! Two swaps are not covered. `history/` itself can be swapped for a symlink
//! between its check and the open. When the file was missing, `O_EXCL` guards
//! only the last component, so the record can be created, 0600, inside the
//! other directory. A history path swapped to a symlink is still opened before
//! the check on the open file refuses it. Nothing is written through it, but
//! opening a device read-write can have side effects. Both need someone
//! already writing as the user, so these checks are defence in depth. Closing
//! them needs `openat` on a directory handle or `O_NOFOLLOW`, which std does
//! not expose portably without `libc`, a dependency that needs approval.
//!
//! A line that cannot be read back — torn, not JSON, another version — is
//! skipped, never an error, and never logged with its content.

use std::cmp::Reverse;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use leteo_core::domain::{RunRecord, RUN_HISTORY_SCHEMA_VERSION};

/// The directory under the data dir that holds the history file.
const HISTORY_DIR: &str = "history";

/// The history file, one [`RunRecord`] per line.
const HISTORY_FILE: &str = "runs.jsonl";

/// Numbers the Run ids of this process, so each Run gets its own.
static RUN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Where the history file lives under `data_dir`.
pub fn history_path(data_dir: &Path) -> PathBuf {
    data_dir.join(HISTORY_DIR).join(HISTORY_FILE)
}

/// A Run id unique to this process: `{started_at}-{pid}-{n}`.
pub fn run_id(started_at: i64) -> String {
    let n = RUN_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{started_at}-{}-{n}", std::process::id())
}

/// Appends `record` as one line of the history under `data_dir`, then syncs
/// the file. Creates `history/` (0700) and the file (0600) when missing, and
/// tightens an existing file wider than 0600 to 0600.
///
/// # Errors
///
/// `InvalidInput` when `history/` is not a directory or the history path is
/// not a regular file — a symlink included — or was swapped while it was
/// being opened, and nothing is written; `AlreadyExists` when a missing file
/// appeared before it could be created and was gone again before it could be
/// checked; otherwise any error creating, opening, writing or syncing. After a
/// failed write or sync the file is cut back to its old length, best effort.
pub fn append(data_dir: &Path, record: &RunRecord) -> io::Result<()> {
    let dir = data_dir.join(HISTORY_DIR);
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    if !fs::symlink_metadata(&dir)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the run history directory is not a directory",
        ));
    }
    let path = dir.join(HISTORY_FILE);
    let before = stat_history(&path)?;
    let mut line = serde_json::to_vec(record)?;
    line.push(b'\n');
    let mut file = open_history(&path, before.as_ref())?;
    let len_before = file.metadata()?.len();
    if len_before > 0 && !ends_with_newline(&mut file)? {
        // A torn last line: start a line of our own, so the record stays whole.
        line.insert(0, b'\n');
    }
    write_line(&mut file, &line, len_before, &mut |f| f.sync_all())
}

/// The metadata of the history file at `path`, without following a symlink,
/// or `None` when it is missing.
///
/// # Errors
///
/// `InvalidInput` when the path is not a regular file — a symlink included —
/// or any error reading its metadata other than its being missing.
fn stat_history(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the run history path is not a regular file",
        )),
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Opens the history file at `path` for appending, as `before` saw it.
///
/// With no `before` the file was missing, so it is created only if it still
/// is (`O_EXCL`, which never follows a symlink). If a file appeared there
/// instead, it is checked once more, as `append` checks it, and opened as if
/// `before` had seen it. With `before` the open file must be a regular file
/// with the same device and inode, so a path swapped to a symlink, a FIFO or
/// another file is refused before anything is written. A file wider than 0600
/// is then tightened through the handle.
///
/// # Errors
///
/// `InvalidInput` when what appeared at a missing path is not a regular file
/// or the open file is not the one `before` saw; `AlreadyExists` when a file
/// appeared at a missing path and was gone again before it could be checked;
/// or any error opening it, reading its metadata or setting its mode.
fn open_history(path: &Path, before: Option<&fs::Metadata>) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).append(true).mode(0o600);
    let appeared;
    let before = match before {
        Some(before) => before,
        None => match options.clone().create_new(true).open(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => match stat_history(path)? {
                // Once only: a file that comes and goes again is not chased.
                Some(meta) => {
                    appeared = meta;
                    &appeared
                }
                None => return Err(e),
            },
            created => return created,
        },
    };
    let file = options.open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.dev() != before.dev() || opened.ino() != before.ino() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the run history path changed while it was being opened",
        ));
    }
    if opened.permissions().mode() & 0o077 != 0 {
        file.set_permissions(Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// Appends `line` to `file` and syncs it with `sync`. If either fails, the
/// file is cut back to `len_before`, best effort, and the error is returned.
fn write_line(
    file: &mut File,
    line: &[u8],
    len_before: u64,
    sync: &mut dyn FnMut(&File) -> io::Result<()>,
) -> io::Result<()> {
    let written = file.write_all(line).and_then(|()| sync(file));
    if written.is_err() {
        let _ = file.set_len(len_before);
    }
    written
}

/// True when the last byte of the non-empty `file` is a newline.
fn ends_with_newline(file: &mut File) -> io::Result<bool> {
    let mut last = [0u8];
    file.seek(SeekFrom::End(-1))?;
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

/// Every Run in the history under `data_dir`, newest first. A missing file
/// is an empty history and nothing is created; a line that cannot be read
/// back is skipped.
///
/// # Errors
///
/// Any error opening or reading the file other than its being missing.
pub fn list(data_dir: &Path) -> io::Result<Vec<RunRecord>> {
    let path = history_path(data_dir);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut reader = BufReader::new(file);
    let mut records = Vec::new();
    let mut skipped = 0usize;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<RunRecord>(&line) {
            Ok(record) if record.schema_version == RUN_HISTORY_SCHEMA_VERSION => {
                records.push(record);
            }
            _ => skipped += 1,
        }
    }
    if skipped > 0 {
        eprintln!(
            "[leteo] run history {}: {skipped} unreadable line(s) skipped",
            path.display()
        );
    }
    // Newest appended first, so a stable sort keeps it first on an equal start.
    records.reverse();
    records.sort_by_key(|record| Reverse(record.started_at));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;
    use std::time::{SystemTime, UNIX_EPOCH};

    use leteo_core::domain::{
        PreflightResult, Protected, RunEvent, RunReport, StepId, StepOutcome, StepResult,
    };
    use serde_json::{json, Value};

    use super::*;

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "leteo-run-history-{}-{nanos}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A Run with no Steps, as the JSON of one history line.
    fn json_of(id: &str, started_at: i64) -> Value {
        json!({
            "schemaVersion": RUN_HISTORY_SCHEMA_VERSION,
            "id": id,
            "startedAt": started_at,
            "endedAt": started_at + 1,
            "volume": { "uuid": "3f1c", "fsType": "btrfs", "mountPoint": "/" },
            "fingerprint": "00000000000000ff",
            "plannedSteps": [],
            "steps": [],
            "reconciliation": {
                "deletedBytes": 0,
                "availBeforeBytes": 1000,
                "availAfterBytes": 1000,
                "gainedBytes": 0,
                "notYetReturnedBytes": 0,
                "measuredAt": started_at + 1,
                "mayStillBeSettling": false
            }
        })
    }

    fn record(id: &str, started_at: i64) -> RunRecord {
        serde_json::from_value(json_of(id, started_at)).unwrap()
    }

    fn line(value: &Value) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(value).unwrap();
        bytes.push(b'\n');
        bytes
    }

    fn ids(records: &[RunRecord]) -> Vec<&str> {
        records.iter().map(|r| r.id.as_str()).collect()
    }

    fn write_history(dir: &Path, bytes: &[u8]) {
        let path = history_path(dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn history_path_is_runs_jsonl_under_history() {
        assert_eq!(
            history_path(Path::new("/data")),
            PathBuf::from("/data/history/runs.jsonl")
        );
    }

    #[test]
    fn run_id_is_new_for_every_call() {
        let pid = std::process::id();
        let first = run_id(7);
        let second = run_id(7);
        assert!(first.starts_with(&format!("7-{pid}-")), "{first}");
        assert_ne!(first, second);
    }

    #[test]
    fn list_skips_corrupt_lines_and_returns_the_valid_ones() {
        let scratch = Scratch::new();
        let truncated = serde_json::to_string(&json_of("cut", 15)).unwrap();
        let mut future = json_of("future", 30);
        future["schemaVersion"] = json!(999);
        let mut no_fingerprint = json_of("no-fingerprint", 40);
        no_fingerprint
            .as_object_mut()
            .unwrap()
            .remove("fingerprint");

        let mut bytes = line(&json_of("ten", 10));
        bytes.extend_from_slice(b"\n");
        bytes.extend_from_slice(b"not json\n");
        bytes.extend_from_slice(&truncated.as_bytes()[..truncated.len() / 2]);
        bytes.extend_from_slice(b"\n");
        bytes.extend(line(&future));
        bytes.extend(line(&no_fingerprint));
        bytes.extend_from_slice(b"\xff\xfe{\"id\":\x80}\n");
        bytes.extend(line(&json_of("twenty", 20)));
        write_history(&scratch.0, &bytes);

        let records = list(&scratch.0).unwrap();

        assert_eq!(records, vec![record("twenty", 20), record("ten", 10)]);
    }

    #[test]
    fn list_of_a_missing_file_is_empty() {
        let scratch = Scratch::new();

        assert_eq!(list(&scratch.0).unwrap(), vec![]);

        assert!(fs::symlink_metadata(scratch.0.join(HISTORY_DIR)).is_err());
        assert!(fs::symlink_metadata(history_path(&scratch.0)).is_err());
    }

    #[test]
    fn append_twice_lists_newest_first() {
        let scratch = Scratch::new();

        append(&scratch.0, &record("first", 10)).unwrap();
        append(&scratch.0, &record("second", 20)).unwrap();

        assert_eq!(ids(&list(&scratch.0).unwrap()), ["second", "first"]);
    }

    #[test]
    fn list_puts_the_later_appended_first_on_equal_start() {
        let scratch = Scratch::new();

        append(&scratch.0, &record("older", 20)).unwrap();
        append(&scratch.0, &record("earlier", 10)).unwrap();
        append(&scratch.0, &record("newer", 20)).unwrap();

        assert_eq!(
            ids(&list(&scratch.0).unwrap()),
            ["newer", "older", "earlier"]
        );
    }

    #[test]
    fn append_after_a_torn_tail_keeps_the_new_record() {
        let scratch = Scratch::new();
        let torn = serde_json::to_string(&json_of("torn", 5)).unwrap();
        let mut bytes = line(&json_of("whole", 10));
        bytes.extend_from_slice(&torn.as_bytes()[..torn.len() / 2]);
        write_history(&scratch.0, &bytes);

        append(&scratch.0, &record("after", 20)).unwrap();

        assert_eq!(ids(&list(&scratch.0).unwrap()), ["after", "whole"]);
        let mut after = serde_json::to_vec(&record("after", 20)).unwrap();
        after.insert(0, b'\n');
        after.push(b'\n');
        let content = fs::read(history_path(&scratch.0)).unwrap();
        assert!(
            content.ends_with(&after),
            "the record starts a line of its own"
        );
    }

    #[test]
    fn append_refuses_a_symlink_at_the_history_path() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        let target = scratch.0.join("target");
        fs::write(&target, b"not the history").unwrap();
        let path = history_path(&scratch.0);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&target, &path).unwrap();

        assert!(append(&scratch.0, &record("r", 1)).is_err());

        assert_eq!(fs::read(&target).unwrap(), b"not the history");
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn append_refuses_a_directory_at_the_history_path() {
        let scratch = Scratch::new();
        let path = history_path(&scratch.0);
        fs::create_dir_all(&path).unwrap();

        assert!(append(&scratch.0, &record("r", 1)).is_err());

        assert!(fs::symlink_metadata(&path).unwrap().is_dir());
    }

    #[test]
    fn append_refuses_a_symlinked_history_directory() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        let elsewhere = scratch.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, scratch.0.join(HISTORY_DIR)).unwrap();

        assert!(append(&scratch.0, &record("r", 1)).is_err());

        assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    }

    #[test]
    fn append_creates_a_private_directory_and_file() {
        let scratch = Scratch::new();

        append(&scratch.0, &record("r", 1)).unwrap();

        let dir = fs::metadata(scratch.0.join(HISTORY_DIR)).unwrap();
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
        let path = history_path(&scratch.0);
        let file = fs::metadata(&path).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
        assert!(fs::read(&path).unwrap().ends_with(b"\n"));
    }

    #[test]
    fn open_history_refuses_a_path_swapped_to_another_file() {
        let scratch = Scratch::new();
        let other = scratch.0.join("other");
        fs::write(&other, b"other").unwrap();
        let path = scratch.0.join("runs.jsonl");
        fs::write(&path, b"kept\n").unwrap();
        let before = fs::symlink_metadata(&other).unwrap();

        let err = open_history(&path, Some(&before)).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(&path).unwrap(), b"kept\n");
    }

    #[test]
    fn open_history_refuses_a_path_swapped_to_a_fifo_without_hanging() {
        use std::os::unix::fs::FileTypeExt;

        let scratch = Scratch::new();
        let regular = scratch.0.join("regular");
        fs::write(&regular, b"").unwrap();
        let path = scratch.0.join("runs.jsonl");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        let before = fs::symlink_metadata(&regular).unwrap();

        let err = open_history(&path, Some(&before)).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
    }

    #[test]
    fn open_history_opens_a_file_that_appeared_at_a_missing_path() {
        let scratch = Scratch::new();
        let earlier = line(&json_of("earlier", 10));
        write_history(&scratch.0, &earlier);
        let path = history_path(&scratch.0);
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();

        let mut file = open_history(&path, None).unwrap();
        let later = line(&json_of("later", 20));
        write_line(&mut file, &later, earlier.len() as u64, &mut |f| {
            f.sync_all()
        })
        .unwrap();

        let mut both = earlier.clone();
        both.extend_from_slice(&later);
        assert_eq!(fs::read(&path).unwrap(), both);
        assert_eq!(ids(&list(&scratch.0).unwrap()), ["later", "earlier"]);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn open_history_refuses_a_symlink_that_appeared_at_a_missing_path() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        let target = scratch.0.join("target");
        fs::write(&target, b"not the history").unwrap();
        let path = history_path(&scratch.0);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&target, &path).unwrap();

        let err = open_history(&path, None).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(&target).unwrap(), b"not the history");
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn append_tightens_a_wider_history_file_to_0600() {
        let scratch = Scratch::new();
        let earlier = line(&json_of("earlier", 10));
        write_history(&scratch.0, &earlier);
        let path = history_path(&scratch.0);
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();

        append(&scratch.0, &record("later", 20)).unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(fs::read(&path).unwrap().starts_with(&earlier));
        assert_eq!(ids(&list(&scratch.0).unwrap()), ["later", "earlier"]);
    }

    #[test]
    fn write_line_cuts_the_file_back_when_the_sync_fails() {
        let scratch = Scratch::new();
        let path = scratch.0.join("runs.jsonl");
        fs::write(&path, b"kept\n").unwrap();
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        let mut failing = |_: &File| -> io::Result<()> { Err(io::Error::other("sync failed")) };

        let err = write_line(&mut file, b"dropped\n", 5, &mut failing).unwrap_err();

        assert_eq!(err.to_string(), "sync failed");
        assert_eq!(fs::metadata(&path).unwrap().len(), 5);
        assert_eq!(fs::read(&path).unwrap(), b"kept\n");
    }

    /// `/tmp/a`, a byte that is not UTF-8, then `name`.
    fn non_utf8_path(name: &str) -> PathBuf {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let mut bytes = b"/tmp/a\xff".to_vec();
        bytes.extend_from_slice(name.as_bytes());
        PathBuf::from(OsStr::from_bytes(&bytes))
    }

    /// A Step result whose outcome holds non-UTF-8 paths.
    fn non_utf8_steps() -> Vec<StepResult> {
        let step = |n: u32| -> StepId { serde_json::from_value(json!(n)).unwrap() };
        vec![
            StepResult {
                step: step(1),
                outcome: StepOutcome::InUse {
                    pid: 42,
                    comm: "bash".into(),
                    cwd: non_utf8_path("b"),
                },
                deleted_bytes: 0,
            },
            StepResult {
                step: step(2),
                outcome: StepOutcome::Skipped {
                    preflight: PreflightResult::Missing {
                        path: non_utf8_path("c"),
                    },
                },
                deleted_bytes: 0,
            },
        ]
    }

    #[test]
    fn append_records_a_run_whose_paths_are_not_utf8() {
        let scratch = Scratch::new();
        let mut run = record("non-utf8", 10);
        run.steps = non_utf8_steps();

        append(&scratch.0, &run).unwrap();

        let content = fs::read(history_path(&scratch.0)).unwrap();
        assert_eq!(content.iter().filter(|&&b| b == b'\n').count(), 1);
        let records = list(&scratch.0).unwrap();
        assert_eq!(ids(&records), ["non-utf8"]);
        assert_eq!(
            records[0].steps[0].outcome,
            StepOutcome::InUse {
                pid: 42,
                comm: "bash".into(),
                cwd: PathBuf::from("/tmp/a\u{FFFD}b"),
            }
        );
        assert_eq!(
            records[0].steps[1].outcome,
            StepOutcome::Skipped {
                preflight: PreflightResult::Missing {
                    path: PathBuf::from("/tmp/a\u{FFFD}c"),
                },
            }
        );
    }

    #[test]
    fn a_report_and_event_with_non_utf8_paths_serialise_for_ipc() {
        let steps = non_utf8_steps();
        let report = RunReport {
            steps: steps.clone(),
            reconciliation: record("r", 1).reconciliation,
        };
        let event = RunEvent::StepFinished {
            step: steps[0].step,
            outcome: steps[0].outcome.clone(),
            deleted_bytes: 0,
        };

        let report = serde_json::to_value(&report).unwrap();
        let event = serde_json::to_value(&event).unwrap();

        assert_eq!(report["steps"][0]["outcome"]["cwd"], "/tmp/a\u{FFFD}b");
        assert_eq!(
            report["steps"][1]["outcome"]["preflight"]["path"],
            "/tmp/a\u{FFFD}c"
        );
        assert_eq!(event["outcome"]["cwd"], "/tmp/a\u{FFFD}b");
    }

    #[test]
    fn a_floor_and_a_user_protection_with_non_utf8_paths_serialise_for_ipc() {
        let preflight = |name: &str, protected: Protected| PreflightResult::Protected {
            path: non_utf8_path(&format!("{name}-path")),
            resolved: non_utf8_path(&format!("{name}-resolved")),
            protected,
        };
        let floor = preflight(
            "f",
            Protected::Floor {
                floor: non_utf8_path("f-floor"),
            },
        );
        let user = preflight(
            "u",
            Protected::User {
                protected_path: non_utf8_path("u-entry"),
            },
        );

        let floor = serde_json::to_value(&floor).unwrap();
        let user = serde_json::to_value(&user).unwrap();

        assert_eq!(floor["path"], "/tmp/a\u{FFFD}f-path");
        assert_eq!(floor["resolved"], "/tmp/a\u{FFFD}f-resolved");
        assert_eq!(floor["protected"]["kind"], "floor");
        assert_eq!(floor["protected"]["floor"], "/tmp/a\u{FFFD}f-floor");
        assert_eq!(user["path"], "/tmp/a\u{FFFD}u-path");
        assert_eq!(user["resolved"], "/tmp/a\u{FFFD}u-resolved");
        assert_eq!(user["protected"]["kind"], "user");
        assert_eq!(user["protected"]["protectedPath"], "/tmp/a\u{FFFD}u-entry");
    }

    #[test]
    fn list_of_a_directory_at_the_history_path_is_an_error() {
        let scratch = Scratch::new();
        fs::create_dir_all(history_path(&scratch.0)).unwrap();

        assert!(list(&scratch.0).is_err());
    }
}
