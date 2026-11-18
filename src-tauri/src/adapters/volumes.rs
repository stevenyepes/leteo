//! Detects the machine's Volumes by running `findmnt` and `lsblk`.
//!
//! Both tools run read-only through [`process::run`], by absolute path, with
//! a fixed argv and no shell. Their text goes to `leteo_core` unparsed: all splitting, filtering
//! and grouping happen there.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use leteo_core::adapters::pairs::ParseError;
use leteo_core::adapters::volumes::volumes;
use leteo_core::domain::Volume;

use super::process::{self, ToolError};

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

/// Why the Volumes of the machine could not be detected.
#[derive(Debug)]
pub enum VolumeDetectError {
    /// `findmnt` or `lsblk` could not be run, failed, missed its deadline or
    /// printed non-UTF-8.
    Tool(ToolError),
    /// The tool's output did not parse.
    Parse(ParseError),
}

impl fmt::Display for VolumeDetectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tool(e) => e.fmt(f),
            Self::Parse(e) => write!(f, "could not read the output of {e}"),
        }
    }
}

impl std::error::Error for VolumeDetectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // The tool error is shown as this error, so its source is this
            // error's source.
            Self::Tool(e) => e.source(),
            Self::Parse(e) => Some(e),
        }
    }
}

impl From<ToolError> for VolumeDetectError {
    fn from(e: ToolError) -> Self {
        Self::Tool(e)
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
    let findmnt = process::run("findmnt", FINDMNT, &FINDMNT_ARGS, TOOL_TIMEOUT, None)?;
    let lsblk = process::run("lsblk", LSBLK, &LSBLK_ARGS, TOOL_TIMEOUT, None)?;
    let home = home_path(std::env::var_os("HOME"));
    Ok(volumes(&findmnt, &lsblk, home.as_deref())?)
}

/// Resolves `raw`, the value of `$HOME`, to its canonical path, so a home
/// reached through a symlink (e.g. `/home` → `/var/home`) is matched to the
/// mount that really holds it.
///
/// When the path cannot be resolved — it does not exist, or a component is
/// unreadable — `raw` is kept verbatim, as the best guess there is.
pub(crate) fn home_path(raw: Option<OsString>) -> Option<PathBuf> {
    raw.map(PathBuf::from)
        .map(|home| std::fs::canonicalize(&home).unwrap_or(home))
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    #[test]
    fn a_tool_error_reads_as_it_did_before_the_wrap() {
        let e = VolumeDetectError::from(ToolError::Spawn {
            tool: "findmnt",
            source: io::Error::new(io::ErrorKind::NotFound, "no such file"),
        });
        assert_eq!(e.to_string(), "could not run findmnt: no such file");
        let source = std::error::Error::source(&e).map(ToString::to_string);
        assert_eq!(source.as_deref(), Some("no such file"));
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
}
