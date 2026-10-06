//! The parsers for `findmnt -no FSROOT /` and `btrfs subvolume get-default /`:
//! the snapper numbers of the snapshot mounted as `/` and of the btrfs default
//! subvolume.
//!
//! A snapper number is read from the subvolume's path, which ends in
//! `<N>/snapshot`, and never from the btrfs subvolume `ID`: the two are
//! different numbers. The component before `<N>` is not checked. Snapper's own
//! nested layout puts it in `.snapshots`, but Arch's usual layouts use a
//! top-level `@snapshots` or `@.snapshots` subvolume. These numbers protect a
//! snapshot from deletion, so a path read as a snapshot that is not one only
//! refuses too much, never too little.

use std::fmt;

/// Why the output of findmnt or btrfs could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotOutputError {
    /// The output has no non-empty line.
    Empty,
    /// The output is not in the expected shape; holds the line that is not.
    Unrecognised(String),
}

impl fmt::Display for SnapshotOutputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "the output is empty"),
            Self::Unrecognised(line) => write!(f, "unrecognised output {line:?}"),
        }
    }
}

impl std::error::Error for SnapshotOutputError {}

/// Parses the whole output of `findmnt -no FSROOT /` into the snapper numbers
/// of the snapshots mounted as `/`, in findmnt's order.
///
/// Each non-empty line whose path ends in `<N>/snapshot` gives `N`.
/// Any other line gives nothing, so a plain subvolume such as `/@`, or `/`,
/// gives an empty list. Output with no non-empty line is
/// [`SnapshotOutputError::Empty`].
pub fn running_snapshots(fsroot: &str) -> Result<Vec<u32>, SnapshotOutputError> {
    let mut lines = fsroot
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();
    if lines.peek().is_none() {
        return Err(SnapshotOutputError::Empty);
    }
    Ok(lines.filter_map(snapper_number).collect())
}

/// Parses the whole output of `btrfs subvolume get-default /` into the snapper
/// number of the default subvolume, or `None` when it is not a snapper
/// snapshot.
///
/// Only the first non-empty line is read, and it must start with `ID `.
/// `ID 5 (FS_TREE)` gives `None`. Otherwise the path after ` path ` gives `N`
/// when it ends in `<N>/snapshot`, and `None` when it does not, as
/// for `@`. Output with no non-empty line is [`SnapshotOutputError::Empty`];
/// a first line without `ID `, or with neither `(FS_TREE)` nor ` path `, is
/// [`SnapshotOutputError::Unrecognised`].
pub fn default_snapshot(get_default: &str) -> Result<Option<u32>, SnapshotOutputError> {
    let line = get_default
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or(SnapshotOutputError::Empty)?;
    if !line.starts_with("ID ") {
        return Err(SnapshotOutputError::Unrecognised(line.to_string()));
    }
    if line == "ID 5 (FS_TREE)" {
        return Ok(None);
    }
    match line.split_once(" path ") {
        Some((_, path)) => Ok(snapper_number(path.trim())),
        None => Err(SnapshotOutputError::Unrecognised(line.to_string())),
    }
}

/// `N` when `path` ends in the components `<N>/snapshot`, whatever comes
/// before them.
fn snapper_number(path: &str) -> Option<u32> {
    let mut components = path.rsplit('/');
    if components.next() != Some("snapshot") {
        return None;
    }
    let number = components.next()?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unrecognised(line: &str) -> SnapshotOutputError {
        SnapshotOutputError::Unrecognised(line.to_string())
    }

    #[test]
    fn default_snapshot_reads_the_snapper_number_not_the_subvolume_id() {
        let cases = [
            (
                "ID 270 gen 1234 top level 258 path @/.snapshots/7/snapshot",
                7,
            ),
            (
                "ID 270 gen 1234 top level 258 path @/.snapshots/7/snapshot\n",
                7,
            ),
            (
                "\nID 270 gen 1234 top level 258 path @/.snapshots/7/snapshot",
                7,
            ),
            (
                "ID 7 gen 1234 top level 258 path @/.snapshots/270/snapshot",
                270,
            ),
            ("ID 300 gen 12 top level 5 path .snapshots/12/snapshot", 12),
            (
                "ID 301 gen 12 top level 5 path root/.snapshots/1/snapshot",
                1,
            ),
            ("ID 302 gen 12 top level 5 path @snapshots/7/snapshot", 7),
            ("ID 303 gen 12 top level 5 path @.snapshots/7/snapshot", 7),
            ("ID 304 gen 12 top level 5 path 7/snapshot", 7),
        ];
        for (case, expected) in cases {
            assert_eq!(default_snapshot(case), Ok(Some(expected)), "{case:?}");
        }
    }

    #[test]
    fn default_snapshot_is_none_for_fs_tree_or_a_plain_subvolume() {
        let cases = [
            "ID 5 (FS_TREE)",
            "ID 5 (FS_TREE)\n",
            "ID 256 gen 10 top level 5 path @",
            "ID 257 gen 10 top level 5 path @home",
            "ID 258 gen 10 top level 256 path @/.snapshots",
            "ID 259 gen 10 top level 258 path @/.snapshots/7",
            "ID 260 gen 10 top level 258 path @/.snapshots/x/snapshot",
        ];
        for case in cases {
            assert_eq!(default_snapshot(case), Ok(None), "{case:?}");
        }
    }

    #[test]
    fn default_snapshot_rejects_unrecognised_output() {
        let cases = [
            (
                "ERROR: not a btrfs filesystem",
                unrecognised("ERROR: not a btrfs filesystem"),
            ),
            ("", SnapshotOutputError::Empty),
            ("\n  \n\t\n", SnapshotOutputError::Empty),
            ("ID 270 gen 9", unrecognised("ID 270 gen 9")),
            ("ID 270 gen 9\n", unrecognised("ID 270 gen 9")),
            (
                "path @/.snapshots/7/snapshot",
                unrecognised("path @/.snapshots/7/snapshot"),
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(default_snapshot(case), Err(expected), "{case:?}");
        }
    }

    #[test]
    fn running_snapshots_reads_a_booted_snapshot() {
        let cases = [
            ("/@/.snapshots/42/snapshot", vec![42]),
            ("/@/.snapshots/42/snapshot\n", vec![42]),
            ("/.snapshots/3/snapshot", vec![3]),
            (
                "/@/.snapshots/42/snapshot\n/@/.snapshots/43/snapshot\n",
                vec![42, 43],
            ),
            ("/@\n/@/.snapshots/5/snapshot\n", vec![5]),
            // Arch: a top-level `@snapshots` (the Arch Wiki's layout) or
            // `@.snapshots` (archinstall's) subvolume mounted at /.snapshots.
            ("/@snapshots/42/snapshot", vec![42]),
            ("/@.snapshots/42/snapshot", vec![42]),
            // Any other parent is read as a snapshot too: over-refusing is
            // the safe direction.
            ("/@/snapshots/42/snapshot", vec![42]),
            ("/42/snapshot", vec![42]),
        ];
        for (case, expected) in cases {
            assert_eq!(running_snapshots(case), Ok(expected), "{case:?}");
        }
    }

    #[test]
    fn running_snapshots_is_empty_for_a_plain_subvolume() {
        let cases = [
            "/@",
            "/",
            "/@\n",
            "/@home",
            "/@/.snapshots",
            "/@/.snapshots/42",
            "/@/.snapshots/x/snapshot",
            "/@/.snapshots/+42/snapshot",
            "/@/.snapshots//snapshot",
            "/@snapshots/42",
            "/@/.snapshots/42/snapshot/usr",
        ];
        for case in cases {
            assert_eq!(running_snapshots(case), Ok(vec![]), "{case:?}");
        }
    }

    #[test]
    fn running_snapshots_rejects_empty_output() {
        for case in ["", "\n", "  \n\t\n"] {
            assert_eq!(
                running_snapshots(case),
                Err(SnapshotOutputError::Empty),
                "{case:?}"
            );
        }
    }
}
