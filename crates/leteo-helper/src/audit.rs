//! The root-owned audit log: one JSON line per op the helper handles, in
//! `/var/log/leteo/audit.jsonl`.
//!
//! The log is prepared before the op and written after it. Preparing it
//! creates or checks the directory, rotates the file once it has reached
//! [`AUDIT_MAX_BYTES`] and opens it for appending. If any of that fails, the op
//! does not run. The line, written once the op has ended, goes out in a single
//! write. Rotating and appending happen under an exclusive `flock` on the
//! directory, so two helpers never rotate the same file twice or interleave
//! their lines.
//!
//! The directory must be a real directory owned by root and writable by no one
//! else, and the file a regular file owned by root with one link. Anything else
//! is refused, never repaired: otherwise whoever could plant a symlink there
//! could make root append to any file. The directory is fixed at
//! [`AUDIT_DIR`]. No environment variable, argument or cargo feature moves it;
//! only this crate's unit tests point an [`AuditLocation`] elsewhere.

use std::fmt;
use std::fs::{self, DirBuilder, File, FileType, Metadata, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use leteo_core::domain::PrivilegedOp;
use serde_json::{json, Value};

use crate::exit::Exit;
use crate::runner::Execution;
use crate::Refusal;

/// The directory holding the audit log. Root-owned, mode 0755.
pub const AUDIT_DIR: &str = "/var/log/leteo";
/// The audit log's file name in [`AUDIT_DIR`]. Mode 0644, so History reads it
/// without root.
pub const AUDIT_FILE: &str = "audit.jsonl";
/// The file name [`AUDIT_FILE`] is renamed to when it rotates, replacing the
/// copy kept there before.
pub const AUDIT_ROTATED: &str = "audit.jsonl.1";
/// The size, in bytes, at which [`AUDIT_FILE`] rotates before the next line:
/// 5 MiB.
pub const AUDIT_MAX_BYTES: u64 = 5 * 1024 * 1024;
/// The most a line's `reason`, or a refusal's `args` once serialised, may
/// hold, in bytes, before it is cut to fit and ends in [`TRUNCATED`]. Both can
/// echo text the caller sent, and without a bound a few dozen refused runs
/// would rotate every earlier line out of the log.
pub const AUDIT_FIELD_MAX_BYTES: usize = 1024;
/// What a field cut to [`AUDIT_FIELD_MAX_BYTES`] ends in.
pub const TRUNCATED: &str = "…(truncated)";

/// The mode of the audit directory, set when it is created.
const DIR_MODE: u32 = 0o755;
/// The mode of the audit file, set every time it is opened.
const FILE_MODE: u32 = 0o644;
/// The mode bits that let a group or others write.
const GROUP_OR_OTHER_WRITE: u32 = 0o022;

/// Where the audit log lives, and who must own it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditLocation {
    /// The directory holding [`AUDIT_FILE`] and [`AUDIT_ROTATED`].
    dir: PathBuf,
    /// The uid that must own the directory and the file.
    owner: u32,
}

impl AuditLocation {
    /// The real audit log: [`AUDIT_DIR`], owned by root.
    pub fn production() -> Self {
        Self {
            dir: PathBuf::from(AUDIT_DIR),
            owner: 0,
        }
    }

    /// A fixture audit log in `dir`, owned by `owner`, the user running the
    /// tests. The only override of [`AuditLocation::production`], and it is
    /// not in the built binary.
    #[cfg(test)]
    pub(crate) fn at(dir: impl Into<PathBuf>, owner: u32) -> Self {
        Self {
            dir: dir.into(),
            owner,
        }
    }

    /// The directory, for a test to read the log in.
    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Why the audit log could not be prepared or written. Each message names the
/// path and the cause.
#[derive(Debug)]
pub enum AuditError {
    /// The directory could not be created, or its metadata read.
    Dir(io::Error),
    /// The directory is not safe to write in: a symlink or not a directory,
    /// owned by another uid, or writable by a group or others. It is left as
    /// it is.
    DirNotSafe(String),
    /// The audit file is not safe to append to: a symlink or not a regular
    /// file, owned by another uid, or hard-linked.
    FileNotSafe(String),
    /// The audit file's metadata could not be read, or it could not be
    /// renamed to [`AUDIT_ROTATED`].
    Rotate(io::Error),
    /// The audit file could not be opened, or its metadata read or its mode
    /// set once it was.
    Open(io::Error),
    /// The directory could not be opened, locked or unlocked.
    Lock(io::Error),
    /// The line could not be written.
    Write(io::Error),
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the audit log could not be written: ")?;
        match self {
            Self::Dir(e) => write!(f, "could not create or read the directory {e}"),
            Self::DirNotSafe(why) | Self::FileNotSafe(why) => f.write_str(why),
            Self::Rotate(e) => write!(f, "could not rotate {e}"),
            Self::Open(e) => write!(f, "could not open {e}"),
            Self::Lock(e) => write!(f, "could not lock the directory {e}"),
            Self::Write(e) => write!(f, "could not append to {e}"),
        }
    }
}

impl std::error::Error for AuditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Dir(e) | Self::Rotate(e) | Self::Open(e) | Self::Lock(e) | Self::Write(e) => {
                Some(e)
            }
            Self::DirNotSafe(_) | Self::FileNotSafe(_) => None,
        }
    }
}

/// The open audit log, ready for the line written after the op.
#[derive(Debug)]
pub(crate) struct AuditSink {
    /// The directory, held open for its lock.
    dir: File,
    /// The audit file, opened for appending.
    file: File,
    /// The directory's path, for error messages.
    dir_path: PathBuf,
}

/// Prepares the audit log at `loc` before the op runs.
///
/// 1. Creates the directory, mode 0755 whatever the umask, if it is absent.
///    It must then be a real directory owned by `loc`'s owner and writable by
///    no group or others. An existing directory that is not is refused, and
///    never chmod-ed.
/// 2. Locks the directory.
/// 3. Checks that the audit file is absent or a regular file, and renames it
///    over [`AUDIT_ROTATED`] once it holds [`AUDIT_MAX_BYTES`] or more.
/// 4. Opens the audit file for appending, creating it if need be. The open
///    file must be the file the path names, not one a symlink swapped in
///    leads to, a regular file owned by `loc`'s owner with one link; its mode
///    is then set to 0644, whatever the umask.
/// 5. Unlocks the directory.
///
/// On an error the directory is closed, which drops its lock.
///
/// # Errors
///
/// An [`AuditError`] for the first step that fails. The op must not run.
pub(crate) fn prepare(loc: &AuditLocation) -> Result<AuditSink, AuditError> {
    let dir_path = &loc.dir;
    let meta = match fs::symlink_metadata(dir_path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            create_dir(dir_path)?;
            fs::symlink_metadata(dir_path).map_err(|e| AuditError::Dir(naming(dir_path, e)))?
        }
        Err(e) => return Err(AuditError::Dir(naming(dir_path, e))),
    };
    check_dir(dir_path, &meta, loc.owner)?;

    let dir = File::open(dir_path).map_err(|e| AuditError::Lock(naming(dir_path, e)))?;
    let opened = dir
        .metadata()
        .map_err(|e| AuditError::Lock(naming(dir_path, e)))?;
    if !same_file(&meta, &opened) {
        return Err(AuditError::DirNotSafe(format!(
            "{} changed while it was being opened",
            dir_path.display()
        )));
    }
    dir.lock()
        .map_err(|e| AuditError::Lock(naming(dir_path, e)))?;
    let path = dir_path.join(AUDIT_FILE);
    rotate(&path, &dir_path.join(AUDIT_ROTATED))?;
    let file = open(&path, loc.owner)?;
    dir.unlock()
        .map_err(|e| AuditError::Lock(naming(dir_path, e)))?;

    Ok(AuditSink {
        dir,
        file,
        dir_path: dir_path.clone(),
    })
}

impl AuditSink {
    /// Appends `line` and a `\n` to the audit file, under the directory's
    /// lock, in one write.
    ///
    /// A write that fails part way, as on a full disk, is cut back to the
    /// length the file had before it, so no fragment without its `\n` is left
    /// for the next line to be glued onto.
    ///
    /// # Errors
    ///
    /// [`AuditError::Lock`] when the directory cannot be locked, in which case
    /// nothing is written, or unlocked; [`AuditError::Write`] when the write
    /// fails.
    pub(crate) fn append(&mut self, line: &str) -> Result<(), AuditError> {
        let mut buffer = Vec::with_capacity(line.len() + 1);
        buffer.extend_from_slice(line.as_bytes());
        buffer.push(b'\n');

        self.dir
            .lock()
            .map_err(|e| AuditError::Lock(naming(&self.dir_path, e)))?;
        let written = write_whole(&mut self.file, &buffer)
            .map_err(|e| AuditError::Write(naming(&self.dir_path.join(AUDIT_FILE), e)));
        let unlocked = self
            .dir
            .unlock()
            .map_err(|e| AuditError::Lock(naming(&self.dir_path, e)));
        written.and(unlocked)
    }
}

/// Appends `buffer` to `file`, which is opened for appending and is under the
/// directory's lock. If the write fails, `file` is cut back to its length
/// before it, so that a partial write leaves nothing behind. The write's error
/// is returned either way.
fn write_whole(file: &mut (impl Write + FileLength), buffer: &[u8]) -> io::Result<()> {
    let before = file.len()?;
    let written = file.write_all(buffer);
    if written.is_err() {
        let _ = file.set_len(before);
    }
    written
}

/// The length of a file, and cutting it back: what [`write_whole`] needs
/// besides [`Write`], so that a test can make a write fail part way.
trait FileLength {
    /// The file's length, in bytes.
    fn len(&self) -> io::Result<u64>;
    /// Cuts the file to `len` bytes.
    fn set_len(&self, len: u64) -> io::Result<()>;
}

impl FileLength for File {
    fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        File::set_len(self, len)
    }
}

/// Creates the audit directory, mode 0755. The mode is set again once it
/// exists, because the umask applies to the first and pkexec does not reset
/// it.
fn create_dir(path: &Path) -> Result<(), AuditError> {
    DirBuilder::new()
        .mode(DIR_MODE)
        .create(path)
        .and_then(|()| fs::set_permissions(path, Permissions::from_mode(DIR_MODE)))
        .map_err(|e| AuditError::Dir(naming(path, e)))
}

/// Refuses a directory that is a symlink or not a directory, is not owned by
/// `owner`, or is writable by a group or others.
fn check_dir(path: &Path, meta: &Metadata, owner: u32) -> Result<(), AuditError> {
    let path = path.display();
    let file_type = meta.file_type();
    if !file_type.is_dir() {
        return Err(AuditError::DirNotSafe(format!(
            "{path} is {}, not a directory",
            what(file_type)
        )));
    }
    if meta.uid() != owner {
        return Err(AuditError::DirNotSafe(format!(
            "{path} is owned by uid {}, not {owner}",
            meta.uid()
        )));
    }
    if meta.mode() & GROUP_OR_OTHER_WRITE != 0 {
        return Err(AuditError::DirNotSafe(format!(
            "{path} is writable by its group or others (mode {:o})",
            meta.mode() & 0o7777
        )));
    }
    Ok(())
}

/// Renames the audit file at `path` over `rotated` once it holds
/// [`AUDIT_MAX_BYTES`] or more, which keeps one old copy. An absent file is
/// left absent; anything but a regular file is refused.
fn rotate(path: &Path, rotated: &Path) -> Result<(), AuditError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(AuditError::Rotate(naming(path, e))),
    };
    if !meta.file_type().is_file() {
        return Err(AuditError::FileNotSafe(format!(
            "{} is {}, not a regular file",
            path.display(),
            what(meta.file_type())
        )));
    }
    if meta.len() >= AUDIT_MAX_BYTES {
        fs::rename(path, rotated).map_err(|e| AuditError::Rotate(naming(path, e)))?;
    }
    Ok(())
}

/// Opens the audit file at `path` for appending, creating it mode 0644. The
/// open file must be a regular file owned by `owner` with one link, and its
/// mode is set to 0644, whatever the umask.
///
/// Without `O_NOFOLLOW`, which needs `libc`, the open itself would follow a
/// symlink. So an absent file is created with `O_CREAT | O_EXCL`, which never
/// follows one and fails if anything appeared at `path` since it was found
/// absent. An existing file is opened without `O_CREAT`, and the open file
/// must be the very file `path` named when it was read without following a
/// symlink, by device and inode. A symlink swapped in between the two is
/// refused before the mode is touched.
fn open(path: &Path, owner: u32) -> Result<File, AuditError> {
    let before = match fs::symlink_metadata(path) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(AuditError::Open(naming(path, e))),
    };
    let shown = path.display();
    if let Some(meta) = &before {
        if !meta.file_type().is_file() {
            return Err(AuditError::FileNotSafe(format!(
                "{shown} is {}, not a regular file",
                what(meta.file_type())
            )));
        }
    }
    let file = OpenOptions::new()
        .append(true)
        .create_new(before.is_none())
        .mode(FILE_MODE)
        .open(path)
        .map_err(|e| AuditError::Open(naming(path, e)))?;
    let meta = file
        .metadata()
        .map_err(|e| AuditError::Open(naming(path, e)))?;
    if before
        .as_ref()
        .is_some_and(|before| !same_file(before, &meta))
    {
        return Err(AuditError::FileNotSafe(format!(
            "{shown} changed while it was being opened"
        )));
    }
    if !meta.file_type().is_file() {
        return Err(AuditError::FileNotSafe(format!(
            "{shown} is {}, not a regular file",
            what(meta.file_type())
        )));
    }
    if meta.uid() != owner {
        return Err(AuditError::FileNotSafe(format!(
            "{shown} is owned by uid {}, not {owner}",
            meta.uid()
        )));
    }
    if meta.nlink() != 1 {
        return Err(AuditError::FileNotSafe(format!(
            "{shown} has {} hard links, not 1",
            meta.nlink()
        )));
    }
    file.set_permissions(Permissions::from_mode(FILE_MODE))
        .map_err(|e| AuditError::Open(naming(path, e)))?;
    Ok(file)
}

/// Whether `a` and `b` describe the same file: the same device and inode.
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// What kind of file `file_type` is, with its article.
fn what(file_type: FileType) -> &'static str {
    if file_type.is_symlink() {
        "a symlink"
    } else if file_type.is_dir() {
        "a directory"
    } else if file_type.is_file() {
        "a regular file"
    } else {
        "a special file"
    }
}

/// `e`, with `path` before its message, so that it names the path it is
/// about. Its kind is kept.
fn naming(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

/// How a run ended, as its audit line records it.
#[derive(Debug)]
pub(crate) enum Outcome<'a> {
    /// The op was refused before any of its commands was built.
    Refused {
        /// The op, or `None` when stdin did not hold a valid one.
        op: Option<&'a PrivilegedOp>,
        /// Why it was refused.
        refusal: &'a Refusal,
    },
    /// The op's commands were built and run, until the first that failed.
    Ran {
        /// The op.
        op: &'a PrivilegedOp,
        /// Its `commands()`, as they were run.
        argvs: &'a [Vec<String>],
        /// How they ran.
        execution: &'a Execution,
    },
}

impl Outcome<'_> {
    /// The exit the run ends with, before its audit line is written.
    pub(crate) fn exit(&self) -> Exit {
        match self {
            Self::Refused { refusal, .. } => refusal.exit(),
            Self::Ran { execution, .. } => execution.exit,
        }
    }

    /// `None` for a run that ended `Ok`, otherwise why the op was refused or
    /// failed.
    pub(crate) fn reason(&self) -> Option<String> {
        match self {
            Self::Refused { refusal, .. } => Some(refusal.to_string()),
            Self::Ran { execution, .. } => execution.reason.clone(),
        }
    }
}

/// The audit line for a run, without its `\n`: one compact JSON object.
///
/// The run started at `timestamp`, in Unix seconds, was asked for by
/// `pkexec_uid`, ended as `outcome` and took `duration`. The keys are exactly
/// those in the crate docs' audit-log table. A refusal has a `null` `argv` and
/// no `statuses`; an input that did not parse has a `null` `op` and `args`.
///
/// `reason` is cut to [`AUDIT_FIELD_MAX_BYTES`]. So are a refusal's `args`:
/// when their JSON is longer, `args` becomes a string, the start of that JSON
/// followed by [`TRUNCATED`]. The `args` of an op that ran are kept whole: the
/// re-check has matched them against the system.
pub(crate) fn line(
    timestamp: i64,
    pkexec_uid: u32,
    outcome: &Outcome<'_>,
    duration: Duration,
) -> String {
    let (op, argv, statuses) = match outcome {
        Outcome::Refused { op, .. } => (*op, None, &[][..]),
        Outcome::Ran {
            op,
            argvs,
            execution,
        } => (Some(*op), Some(*argvs), &execution.statuses[..]),
    };
    let exit = outcome.exit();
    let (op, mut args) = name_and_args(op);
    if matches!(outcome, Outcome::Refused { .. }) {
        args = bounded_args(args);
    }
    json!({
        "timestamp": timestamp,
        "pkexecUid": pkexec_uid,
        "op": op,
        "args": args,
        "argv": argv,
        "statuses": statuses,
        "result": exit.result(),
        "exit": exit.code(),
        "durationMs": u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        "reason": outcome.reason().map(|reason| bounded(&reason)),
    })
    .to_string()
}

/// `text`, or when it is longer than [`AUDIT_FIELD_MAX_BYTES`], its start up to
/// a character boundary followed by [`TRUNCATED`], all within the bound.
pub(crate) fn bounded(text: &str) -> String {
    if text.len() <= AUDIT_FIELD_MAX_BYTES {
        return text.to_owned();
    }
    let mut end = AUDIT_FIELD_MAX_BYTES - TRUNCATED.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{TRUNCATED}", &text[..end])
}

/// A refusal's `args`, or when their JSON is longer than
/// [`AUDIT_FIELD_MAX_BYTES`], that JSON cut by [`bounded`], as a string.
fn bounded_args(args: Value) -> Value {
    let text = args.to_string();
    if text.len() <= AUDIT_FIELD_MAX_BYTES {
        return args;
    }
    Value::String(bounded(&text))
}

/// `op`'s kebab-case name and its fields, as `leteo-core` serialises it: the
/// value of its `op` key, and the object without that key. Both are `null`
/// when there is no op.
fn name_and_args(op: Option<&PrivilegedOp>) -> (Value, Value) {
    match op.map(serde_json::to_value) {
        Some(Ok(Value::Object(mut fields))) => {
            let name = fields.remove("op").unwrap_or(Value::Null);
            (name, Value::Object(fields))
        }
        // An internally tagged enum always serialises to an object, so only
        // a missing op ends up here.
        _ => (Value::Null, Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::error::Error;
    use std::ffi::OsString;
    use std::fs::TryLockError;
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::test_support::{
        audit_location, run_with, FakeRunner, FakeSystem, Ran, AUDIT_KEYS as KEYS,
    };

    /// Creates `dir` as a safe audit directory: mode 0755, whatever the umask.
    fn make_dir(dir: &Path) {
        fs::create_dir(dir).unwrap();
        fs::set_permissions(dir, Permissions::from_mode(0o755)).unwrap();
    }

    /// The permission bits of `path`, not following a symlink.
    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    /// Creates `path` as a sparse file of `len` bytes.
    fn sized_file(path: &Path, len: u64) {
        File::create(path).unwrap().set_len(len).unwrap();
    }

    /// The names of the entries in `dir`.
    fn names(dir: &Path) -> BTreeSet<OsString> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect()
    }

    /// The line `line` builds, parsed back.
    fn parsed(outcome: &Outcome<'_>) -> Value {
        let text = line(1_791_300_000, 1000, outcome, Duration::from_millis(1834));
        assert!(!text.contains('\n'), "{text}");
        serde_json::from_str(&text).unwrap()
    }

    /// The key set of the object `value`.
    fn keys(value: &Value) -> BTreeSet<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn the_constants_are_the_documented_ones() {
        assert_eq!(AUDIT_DIR, "/var/log/leteo");
        assert_eq!(AUDIT_FILE, "audit.jsonl");
        assert_eq!(AUDIT_ROTATED, "audit.jsonl.1");
        assert_eq!(AUDIT_MAX_BYTES, 5 * 1024 * 1024);
        assert_eq!(AuditLocation::production(), AuditLocation::at(AUDIT_DIR, 0));
    }

    #[test]
    fn prepare_creates_a_missing_dir_0755_and_the_file_0644() {
        let (dir, loc) = audit_location();
        assert!(!dir.exists());
        prepare(&loc).unwrap();
        assert_eq!(mode(&dir), 0o755);
        assert_eq!(mode(&dir.join(AUDIT_FILE)), 0o644);
        assert_eq!(fs::metadata(dir.join(AUDIT_FILE)).unwrap().len(), 0);
    }

    #[test]
    fn prepare_sets_an_existing_file_to_0644() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        let file = dir.join(AUDIT_FILE);
        fs::write(&file, "kept\n").unwrap();
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        prepare(&loc).unwrap();
        assert_eq!(mode(&file), 0o644);
        assert_eq!(fs::read_to_string(&file).unwrap(), "kept\n");
    }

    #[test]
    fn prepare_rotates_at_5_mib_and_keeps_one_copy() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        sized_file(&dir.join(AUDIT_FILE), AUDIT_MAX_BYTES);
        fs::write(dir.join(AUDIT_ROTATED), "old\n").unwrap();

        let mut sink = prepare(&loc).unwrap();
        sink.append(r#"{"n":1}"#).unwrap();

        let rotated = fs::metadata(dir.join(AUDIT_ROTATED)).unwrap();
        assert_eq!(rotated.len(), AUDIT_MAX_BYTES);
        assert_eq!(
            fs::read_to_string(dir.join(AUDIT_FILE)).unwrap(),
            "{\"n\":1}\n"
        );
        assert_eq!(
            names(&dir),
            BTreeSet::from([AUDIT_FILE.into(), AUDIT_ROTATED.into()])
        );
    }

    #[test]
    fn prepare_does_not_rotate_below_5_mib() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        sized_file(&dir.join(AUDIT_FILE), AUDIT_MAX_BYTES - 1);

        let mut sink = prepare(&loc).unwrap();
        sink.append(r#"{"n":1}"#).unwrap();

        assert!(!dir.join(AUDIT_ROTATED).exists());
        let len = fs::metadata(dir.join(AUDIT_FILE)).unwrap().len();
        assert_eq!(len, AUDIT_MAX_BYTES - 1 + 8);
    }

    #[test]
    fn prepare_refuses_a_dir_path_that_is_a_regular_file() {
        let (dir, loc) = audit_location();
        fs::write(&dir, "not a dir\n").unwrap();
        let result = prepare(&loc);
        assert!(
            matches!(result, Err(AuditError::DirNotSafe(_))),
            "{result:?}"
        );
        assert_eq!(fs::read_to_string(&dir).unwrap(), "not a dir\n");
    }

    #[test]
    fn prepare_refuses_an_audit_file_that_is_a_directory() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        fs::create_dir(dir.join(AUDIT_FILE)).unwrap();
        let result = prepare(&loc);
        assert!(
            matches!(result, Err(AuditError::FileNotSafe(_))),
            "{result:?}"
        );
    }

    #[test]
    fn prepare_refuses_a_dir_that_is_a_symlink() {
        let (dir, loc) = audit_location();
        let target = dir.with_file_name("target");
        make_dir(&target);
        symlink(&target, &dir).unwrap();
        let result = prepare(&loc);
        assert!(
            matches!(result, Err(AuditError::DirNotSafe(_))),
            "{result:?}"
        );
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }

    #[test]
    fn prepare_refuses_and_leaves_a_dir_writable_by_group_or_others() {
        for writable_mode in [0o775, 0o757, 0o777] {
            let (dir, loc) = audit_location();
            fs::create_dir(&dir).unwrap();
            fs::set_permissions(&dir, Permissions::from_mode(writable_mode)).unwrap();
            let result = prepare(&loc);
            assert!(
                matches!(result, Err(AuditError::DirNotSafe(_))),
                "{writable_mode:o}: {result:?}"
            );
            assert_eq!(mode(&dir), writable_mode, "{writable_mode:o}");
            assert!(!dir.join(AUDIT_FILE).exists(), "{writable_mode:o}");
        }
    }

    #[test]
    fn prepare_refuses_a_dir_with_another_owner() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        let result = prepare(&AuditLocation::at(&dir, loc.owner + 1));
        assert!(
            matches!(result, Err(AuditError::DirNotSafe(_))),
            "{result:?}"
        );
        assert!(!dir.join(AUDIT_FILE).exists());
    }

    #[test]
    fn prepare_refuses_an_audit_file_that_is_a_symlink_and_leaves_its_target() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        let target = dir.with_file_name("passwd");
        fs::write(&target, "root:x:0:0::/root:/bin/bash\n").unwrap();
        symlink(&target, dir.join(AUDIT_FILE)).unwrap();
        let result = prepare(&loc);
        assert!(
            matches!(result, Err(AuditError::FileNotSafe(_))),
            "{result:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"root:x:0:0::/root:/bin/bash\n");
        assert!(!dir.join(AUDIT_ROTATED).exists());
    }

    #[test]
    fn prepare_refuses_a_hard_linked_audit_file_and_leaves_the_other_name() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        let other = dir.with_file_name("other");
        fs::write(&other, "kept\n").unwrap();
        fs::set_permissions(&other, Permissions::from_mode(0o600)).unwrap();
        fs::hard_link(&other, dir.join(AUDIT_FILE)).unwrap();
        let result = prepare(&loc);
        assert!(
            matches!(result, Err(AuditError::FileNotSafe(_))),
            "{result:?}"
        );
        assert_eq!(fs::read_to_string(&other).unwrap(), "kept\n");
        assert_eq!(mode(&other), 0o600);
    }

    #[test]
    fn an_audit_error_names_the_path_and_the_cause() {
        let (dir, loc) = audit_location();
        fs::write(&dir, "").unwrap();
        let e = prepare(&loc).unwrap_err();
        assert_eq!(
            e.to_string(),
            format!(
                "the audit log could not be written: {} is a regular file, not a directory",
                dir.display()
            )
        );
        assert!(e.source().is_none());

        let missing_parent = dir.with_file_name("missing").join("leteo");
        let e = prepare(&AuditLocation::at(&missing_parent, loc.owner)).unwrap_err();
        assert!(matches!(&e, AuditError::Dir(source) if source.kind() == io::ErrorKind::NotFound));
        let message = e.to_string();
        assert!(
            message.starts_with(&format!(
                "the audit log could not be written: could not create or read the directory {}: ",
                missing_parent.display()
            )),
            "{message}"
        );
        assert!(e.source().is_some());
    }

    #[test]
    fn append_writes_each_line_with_its_newline() {
        let (dir, loc) = audit_location();
        let mut sink = prepare(&loc).unwrap();
        sink.append(r#"{"n":1}"#).unwrap();
        sink.append(r#"{"n":2}"#).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(AUDIT_FILE)).unwrap(),
            "{\"n\":1}\n{\"n\":2}\n"
        );
    }

    #[test]
    fn the_dir_is_unlocked_between_prepare_and_append_and_after_it() {
        let (dir, loc) = audit_location();
        let mut sink = prepare(&loc).unwrap();
        let other = File::open(&dir).unwrap();
        assert!(other.try_lock().is_ok());
        other.unlock().unwrap();
        sink.append("{}").unwrap();
        assert!(other.try_lock().is_ok());
    }

    #[test]
    fn the_dir_lock_shuts_out_another_helper() {
        let (dir, loc) = audit_location();
        let sink = prepare(&loc).unwrap();
        // flock is per open of the directory, so a second open stands in for
        // a second helper.
        sink.dir.lock().unwrap();
        let other = File::open(&dir).unwrap();
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        sink.dir.unlock().unwrap();
        assert!(other.try_lock().is_ok());
    }

    #[test]
    fn line_has_exactly_the_documented_keys_for_a_run() {
        let op = PrivilegedOp::PaccacheTrim {
            keep: 1,
            keep_uninstalled: 0,
        };
        let argvs = op.commands();
        let execution = Execution {
            exit: Exit::Ok,
            statuses: vec![Some(0), Some(0)],
            reason: None,
        };
        let value = parsed(&Outcome::Ran {
            op: &op,
            argvs: &argvs,
            execution: &execution,
        });
        assert_eq!(keys(&value), BTreeSet::from(KEYS));
        assert_eq!(
            value,
            json!({
                "timestamp": 1_791_300_000,
                "pkexecUid": 1000,
                "op": "paccache-trim",
                "args": {"keep": 1, "keepUninstalled": 0},
                "argv": [
                    ["/usr/bin/paccache", "-r", "-k", "1"],
                    ["/usr/bin/paccache", "-r", "-u", "-k", "0"],
                ],
                "statuses": [0, 0],
                "result": "ok",
                "exit": 0,
                "durationMs": 1834,
                "reason": null,
            })
        );
        assert_eq!(value["argv"], json!(argvs));
    }

    #[test]
    fn line_records_a_failed_run_with_its_statuses_and_reason() {
        let op = PrivilegedOp::CoredumpClean;
        let argvs = op.commands();
        let execution = Execution {
            exit: Exit::OpFailed,
            statuses: vec![None],
            reason: Some("/usr/bin/x was killed by signal 9".to_owned()),
        };
        let value = parsed(&Outcome::Ran {
            op: &op,
            argvs: &argvs,
            execution: &execution,
        });
        assert_eq!(keys(&value), BTreeSet::from(KEYS));
        assert_eq!(value["op"], "coredump-clean");
        assert_eq!(value["args"], json!({}));
        assert_eq!(value["argv"], json!(argvs));
        assert_eq!(value["statuses"], json!([null]));
        assert_eq!(value["result"], "failed");
        assert_eq!(value["exit"], 1);
        assert_eq!(value["reason"], "/usr/bin/x was killed by signal 9");
    }

    #[test]
    fn line_records_a_refusal_with_no_argv_and_no_statuses() {
        let unparsed = Refusal::Invalid("expected value at line 1 column 1".to_owned());
        let snapper = PrivilegedOp::SnapperDelete {
            config: "root".to_owned(),
            ids: vec![42],
        };
        let protected = Refusal::ProtectedSnapshot {
            id: 42,
            why: crate::Protected::Running,
        };
        let cases = [
            (
                None,
                &unparsed,
                Value::Null,
                Value::Null,
                2,
                "stdin is not a valid op: expected value at line 1 column 1",
            ),
            (
                Some(&snapper),
                &protected,
                json!("snapper-delete"),
                json!({"config": "root", "ids": [42]}),
                5,
                "snapshot 42 is the one mounted as /",
            ),
        ];
        for (op, refusal, name, args, exit, reason) in cases {
            let value = parsed(&Outcome::Refused { op, refusal });
            assert_eq!(keys(&value), BTreeSet::from(KEYS), "{refusal:?}");
            assert_eq!(value["op"], name, "{refusal:?}");
            assert_eq!(value["args"], args, "{refusal:?}");
            assert_eq!(value["argv"], Value::Null, "{refusal:?}");
            assert_eq!(value["statuses"], json!([]), "{refusal:?}");
            assert_eq!(value["result"], "refused", "{refusal:?}");
            assert_eq!(value["exit"], exit, "{refusal:?}");
            assert_eq!(value["reason"], reason, "{refusal:?}");
            assert_eq!(value["pkexecUid"], 1000, "{refusal:?}");
        }
    }

    #[test]
    fn bounded_keeps_short_text_and_cuts_long_text_on_a_char_boundary() {
        let short = "x".repeat(AUDIT_FIELD_MAX_BYTES);
        assert_eq!(bounded(&short), short);

        for long in [
            "x".repeat(4096),
            "é".repeat(2048),
            "x".to_owned() + &"é".repeat(2048),
        ] {
            let cut = bounded(&long);
            assert!(cut.len() <= AUDIT_FIELD_MAX_BYTES, "{}", cut.len());
            assert!(cut.len() > AUDIT_FIELD_MAX_BYTES - TRUNCATED.len() - 4);
            assert!(cut.ends_with(TRUNCATED), "{cut}");
            assert!(long.starts_with(cut.strip_suffix(TRUNCATED).unwrap()));
        }
    }

    #[test]
    fn line_bounds_a_refusals_reason_and_args() {
        let name = "a".repeat(60 * 1024);
        let refusal = Refusal::Invalid(format!("unknown field `{name}`"));
        let value = parsed(&Outcome::Refused {
            op: None,
            refusal: &refusal,
        });
        let reason = value["reason"].as_str().unwrap();
        assert!(reason.len() <= AUDIT_FIELD_MAX_BYTES);
        assert!(reason.starts_with("stdin is not a valid op: unknown field `aaa"));
        assert!(reason.ends_with(TRUNCATED));
        assert_eq!(value["args"], Value::Null);

        let op = PrivilegedOp::RemoveOrphans {
            packages: (0..2000).map(|n| format!("lib{n}")).collect(),
        };
        let refusal = Refusal::NotAnOrphan("lib0".to_owned());
        let value = parsed(&Outcome::Refused {
            op: Some(&op),
            refusal: &refusal,
        });
        let args = value["args"].as_str().unwrap();
        assert!(args.len() <= AUDIT_FIELD_MAX_BYTES);
        assert!(args.starts_with(r#"{"packages":["lib0","lib1","#), "{args}");
        assert!(args.ends_with(TRUNCATED));
        assert_eq!(value["reason"], r#"package "lib0" is not an orphan"#);
    }

    #[test]
    fn line_keeps_the_args_of_an_op_that_ran_whole() {
        let packages: Vec<String> = (0..2000).map(|n| format!("lib{n}")).collect();
        let op = PrivilegedOp::RemoveOrphans {
            packages: packages.clone(),
        };
        let argvs = op.commands();
        let execution = Execution {
            exit: Exit::Ok,
            statuses: vec![Some(0)],
            reason: None,
        };
        let value = parsed(&Outcome::Ran {
            op: &op,
            argvs: &argvs,
            execution: &execution,
        });
        assert_eq!(value["args"], json!({ "packages": packages }));
    }

    /// A file that takes `room` bytes and then fails, as a full disk does,
    /// and records the length it is cut back to.
    struct FullDisk {
        bytes: Vec<u8>,
        room: usize,
        cut: std::cell::Cell<Option<u64>>,
    }

    impl Write for FullDisk {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let n = buf.len().min(self.room - self.bytes.len());
            if n == 0 {
                return Err(io::Error::from_raw_os_error(28));
            }
            self.bytes.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl FileLength for FullDisk {
        fn len(&self) -> io::Result<u64> {
            Ok(u64::try_from(self.bytes.len()).unwrap())
        }

        fn set_len(&self, len: u64) -> io::Result<()> {
            self.cut.set(Some(len));
            Ok(())
        }
    }

    #[test]
    fn a_partial_write_is_cut_back_to_the_length_before_it() {
        let mut file = FullDisk {
            bytes: b"{}\n{}".to_vec(),
            room: 9,
            cut: None.into(),
        };
        let e = write_whole(&mut file, b"{\"n\":1}\n").unwrap_err();
        assert_eq!(e.raw_os_error(), Some(28));
        assert_eq!(file.bytes.len(), 9, "the write was partial");
        assert_eq!(file.cut.get(), Some(5));
    }

    #[test]
    fn a_whole_write_is_not_cut_back() {
        let mut file = FullDisk {
            bytes: Vec::new(),
            room: 64,
            cut: None.into(),
        };
        write_whole(&mut file, b"{\"n\":1}\n").unwrap();
        assert_eq!(file.bytes, b"{\"n\":1}\n");
        assert_eq!(file.cut.get(), None);
    }

    #[test]
    fn prepare_refuses_to_rotate_over_a_rotated_copy_that_is_a_directory() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        sized_file(&dir.join(AUDIT_FILE), AUDIT_MAX_BYTES);
        fs::create_dir(dir.join(AUDIT_ROTATED)).unwrap();
        let result = prepare(&loc);
        assert!(matches!(result, Err(AuditError::Rotate(_))), "{result:?}");
        assert_eq!(
            fs::metadata(dir.join(AUDIT_FILE)).unwrap().len(),
            AUDIT_MAX_BYTES
        );
        assert!(dir.join(AUDIT_ROTATED).is_dir());
    }

    // The audit log through `run`, as root asked by uid 1000 (AC5).

    /// A valid op that is looked up before it runs, so a run that probed
    /// nothing stopped before the re-check.
    const REMOVE_LIBFOO: &str = r#"{"op":"remove-orphans","packages":["libfoo"]}"#;

    /// How the stderr line of a run the audit preparation stopped starts.
    const AUDIT_FAILED: &str = "leteo-helper: the audit log could not be written: ";

    /// Runs the helper with no arguments over [`REMOVE_LIBFOO`], on a system
    /// where `libfoo` is an orphan, with a runner that runs nothing and the
    /// audit log at `loc`.
    fn run_at(loc: &AuditLocation) -> Ran {
        let mut system = FakeSystem::safe();
        system.orphans = Ok("libfoo\n");
        run_with(REMOVE_LIBFOO, &system, FakeRunner::default(), loc)
    }

    /// Asserts that `ran` got past the audit preparation: it read its op,
    /// looked it up, ran its commands and ended `Ok`.
    fn assert_ran(ran: &Ran) {
        let op = PrivilegedOp::RemoveOrphans {
            packages: vec!["libfoo".to_owned()],
        };
        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        assert!(ran.reads > 0);
        assert_eq!(ran.probes, ["orphans"]);
        assert_eq!(ran.argvs, op.commands());
    }

    /// Asserts that a run with its audit log at `loc` was stopped by the
    /// audit preparation, as `AuditFailed`: stdin was never read, nothing was
    /// probed or run, and stderr holds the one line saying why.
    fn assert_audit_failed(loc: &AuditLocation, case: &str) {
        let ran = run_at(loc);
        assert_eq!(ran.exit, Exit::AuditFailed, "{case}: {}", ran.stderr);
        assert_eq!(ran.reads, 0, "{case}");
        assert_eq!(ran.probes, Vec::<&str>::new(), "{case}");
        assert_eq!(ran.argvs, Vec::<Vec<String>>::new(), "{case}");
        assert_eq!(ran.stderr.lines().count(), 1, "{case}: {:?}", ran.stderr);
        assert!(
            ran.stderr.starts_with(AUDIT_FAILED),
            "{case}: {:?}",
            ran.stderr
        );
    }

    /// The one audit line `text` holds, parsed. Asserts it is whole and
    /// alone: a single `\n`-terminated line.
    fn one_line(text: &str) -> Value {
        assert!(text.ends_with('\n'), "{text:?}");
        assert_eq!(text.lines().count(), 1, "{text:?}");
        let line: Value = serde_json::from_str(text).unwrap();
        assert_eq!(line["op"], "remove-orphans", "{line}");
        assert_eq!(line["result"], "ok", "{line}");
        line
    }

    /// What `path` holds from byte `from` on, as text.
    fn text_from(path: &Path, from: u64) -> String {
        let mut file = File::open(path).unwrap();
        file.seek(SeekFrom::Start(from)).unwrap();
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn creates_the_audit_dir_0755_and_the_file_0644() {
        let (dir, loc) = audit_location();
        assert!(!dir.exists());

        assert_ran(&run_at(&loc));

        assert_eq!(mode(&dir), 0o755);
        assert_eq!(mode(&dir.join(AUDIT_FILE)), 0o644);
        one_line(&fs::read_to_string(dir.join(AUDIT_FILE)).unwrap());
    }

    #[test]
    fn rotates_at_5_mib() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        sized_file(&dir.join(AUDIT_FILE), AUDIT_MAX_BYTES);
        fs::write(dir.join(AUDIT_ROTATED), "old\n").unwrap();

        assert_ran(&run_at(&loc));

        let rotated = fs::metadata(dir.join(AUDIT_ROTATED)).unwrap();
        assert_eq!(rotated.len(), AUDIT_MAX_BYTES);
        one_line(&fs::read_to_string(dir.join(AUDIT_FILE)).unwrap());
        assert_eq!(
            names(&dir),
            BTreeSet::from([AUDIT_FILE.into(), AUDIT_ROTATED.into()])
        );
    }

    #[test]
    fn does_not_rotate_below_5_mib() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        let file = dir.join(AUDIT_FILE);
        sized_file(&file, AUDIT_MAX_BYTES - 1);

        assert_ran(&run_at(&loc));

        assert_eq!(names(&dir), BTreeSet::from([AUDIT_FILE.into()]));
        let appended = text_from(&file, AUDIT_MAX_BYTES - 1);
        one_line(&appended);
        let grown = u64::try_from(appended.len()).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().len(),
            AUDIT_MAX_BYTES - 1 + grown
        );
    }

    #[test]
    fn an_audit_failure_prevents_the_op_from_running() {
        let (dir, loc) = audit_location();
        fs::write(&dir, "not a dir\n").unwrap();
        assert_audit_failed(&loc, "the audit dir is a regular file");
        assert_eq!(fs::read_to_string(&dir).unwrap(), "not a dir\n");

        let (dir, loc) = audit_location();
        make_dir(&dir);
        fs::create_dir(dir.join(AUDIT_FILE)).unwrap();
        assert_audit_failed(&loc, "audit.jsonl is a directory");
        assert_eq!(names(&dir), BTreeSet::from([AUDIT_FILE.into()]));
        assert_eq!(fs::read_dir(dir.join(AUDIT_FILE)).unwrap().count(), 0);
    }

    #[test]
    fn refuses_an_audit_dir_that_is_a_symlink_or_group_writable() {
        let (dir, loc) = audit_location();
        let target = dir.with_file_name("target");
        make_dir(&target);
        symlink(&target, &dir).unwrap();
        assert_audit_failed(&loc, "the audit dir is a symlink");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);

        let (dir, loc) = audit_location();
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(0o775)).unwrap();
        assert_audit_failed(&loc, "the audit dir is group-writable");
        assert_eq!(mode(&dir), 0o775);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn refuses_an_audit_file_that_is_a_symlink() {
        let (dir, loc) = audit_location();
        make_dir(&dir);
        let target = dir.with_file_name("passwd");
        let bytes = b"root:x:0:0::/root:/bin/bash\n";
        fs::write(&target, bytes).unwrap();
        fs::set_permissions(&target, Permissions::from_mode(0o600)).unwrap();
        symlink(&target, dir.join(AUDIT_FILE)).unwrap();

        assert_audit_failed(&loc, "audit.jsonl is a symlink");

        assert_eq!(fs::read(&target).unwrap(), bytes);
        assert_eq!(mode(&target), 0o600);
        assert!(fs::symlink_metadata(dir.join(AUDIT_FILE))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(names(&dir), BTreeSet::from([AUDIT_FILE.into()]));
    }

    #[test]
    fn the_audit_paths_match_the_ones_history_reads() {
        let dir = Path::new(AUDIT_DIR);
        assert_eq!(
            dir.join(AUDIT_FILE),
            Path::new(leteo_core::domain::AUDIT_LOG)
        );
        assert_eq!(
            dir.join(AUDIT_ROTATED),
            Path::new(leteo_core::domain::AUDIT_LOG_ROTATED)
        );
    }
}
