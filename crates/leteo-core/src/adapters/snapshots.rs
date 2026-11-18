//! The parsers for `findmnt -no FSROOT /` and `btrfs subvolume get-default /`:
//! the snapper numbers of the snapshot mounted as `/` and of the btrfs default
//! subvolume. The parser for `btrfs subvolume list -s`: the snapshot
//! subvolumes of one btrfs filesystem. And the parser and classifier for
//! `btrfs qgroup show --raw -e`: the level-0 qgroup sizes, or that quotas are
//! off. And [`exclusive_by_snapshot`], which pairs the two by subvolume ID.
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

/// One snapshot subvolume as `btrfs subvolume list -s` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotSubvolume {
    /// The btrfs subvolume ID, which a level-0 qgroup `0/<id>` names; not
    /// the snapper number.
    pub id: u64,
    /// The generation of the subvolume's last change.
    pub gen: u64,
    /// The generation the subvolume was created in.
    pub cgen: u64,
    /// The ID of the subvolume it sits in.
    pub top_level: u64,
    /// The creation time as btrfs wrote it, not parsed.
    pub otime: String,
    /// The path relative to the filesystem's top level, exactly as written,
    /// spaces included.
    pub path: String,
}

/// Parses the whole output of `btrfs subvolume list -s <mount>` into its
/// snapshot subvolumes, in btrfs's order.
///
/// Each line reads `ID <id> gen <gen> cgen <cgen> top level <tl> otime <date>
/// <time> path <path>`. The path is everything after the first ` path `, so
/// it keeps its spaces. Blank lines are skipped, and output with no line
/// gives an empty list: a filesystem with no snapshot prints nothing. A line
/// in any other shape, or with a number that is not decimal, is
/// [`SnapshotOutputError::Unrecognised`].
pub fn parse_subvolume_list(text: &str) -> Result<Vec<SnapshotSubvolume>, SnapshotOutputError> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            subvolume(line).ok_or_else(|| SnapshotOutputError::Unrecognised(line.to_string()))
        })
        .collect()
}

/// One `btrfs subvolume list -s` line, or `None` when it is not in shape.
fn subvolume(line: &str) -> Option<SnapshotSubvolume> {
    let (fields, path) = line.split_once(" path ")?;
    if path.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = fields.split_ascii_whitespace().collect();
    let ["ID", id, "gen", gen, "cgen", cgen, "top", "level", top_level, "otime", otime @ ..] =
        tokens.as_slice()
    else {
        return None;
    };
    if otime.is_empty() {
        return None;
    }
    Some(SnapshotSubvolume {
        id: decimal(id)?,
        gen: decimal(gen)?,
        cgen: decimal(cgen)?,
        top_level: decimal(top_level)?,
        otime: otime.join(" "),
        path: path.to_string(),
    })
}

/// The exclusive and referenced bytes of one level-0 qgroup, as
/// `btrfs qgroup show --raw -e` reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Qgroup {
    /// The `<id>` of qgroup `0/<id>`: the btrfs ID of the subvolume it
    /// measures.
    pub subvolume_id: u64,
    /// The bytes the subvolume references, shared ones included.
    pub referenced: u64,
    /// The bytes only this subvolume references: what deleting it would free.
    pub exclusive: u64,
}

/// Parses the whole output of `btrfs qgroup show --raw -e <mount>` into its
/// level-0 qgroups, in btrfs's order.
///
/// The first non-empty line is the header, which starts either
/// `Qgroupid Referenced Exclusive` (btrfs-progs with a `Path` column) or
/// `qgroupid rfer excl` (the legacy one). The dash line under it is skipped.
/// Each row reads `<level>/<id> <referenced> <exclusive> <max exclusive>`,
/// then the path when the header has one; the max is a byte count or `none`.
/// Rows above level 0 are ignored. Output with no non-empty line is
/// [`SnapshotOutputError::Empty`]; another header, or a row in another shape
/// or with a byte count that is not decimal, is
/// [`SnapshotOutputError::Unrecognised`].
pub fn parse_qgroup_show(text: &str) -> Result<Vec<Qgroup>, SnapshotOutputError> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header = lines.next().ok_or(SnapshotOutputError::Empty)?;
    let columns: Vec<&str> = header.split_ascii_whitespace().take(3).collect();
    if !matches!(
        columns.as_slice(),
        ["Qgroupid", "Referenced", "Exclusive"] | ["qgroupid", "rfer", "excl"]
    ) {
        return Err(SnapshotOutputError::Unrecognised(header.to_string()));
    }
    let mut qgroups = Vec::new();
    for line in lines {
        if line
            .split_ascii_whitespace()
            .all(|token| token.bytes().all(|b| b == b'-'))
        {
            continue;
        }
        let (level, qgroup) =
            qgroup_row(line).ok_or_else(|| SnapshotOutputError::Unrecognised(line.to_string()))?;
        if level == 0 {
            qgroups.push(qgroup);
        }
    }
    Ok(qgroups)
}

/// The level and qgroup of one `btrfs qgroup show --raw -e` row, or `None`
/// when it is not in shape.
fn qgroup_row(line: &str) -> Option<(u64, Qgroup)> {
    let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
    let [qgroupid, referenced, exclusive, max_exclusive, ..] = tokens.as_slice() else {
        return None;
    };
    let (level, id) = qgroupid.split_once('/')?;
    if *max_exclusive != "none" {
        decimal(max_exclusive)?;
    }
    Some((
        decimal(level)?,
        Qgroup {
            subvolume_id: decimal(id)?,
            referenced: decimal(referenced)?,
            exclusive: decimal(exclusive)?,
        },
    ))
}

/// What one `btrfs qgroup show` run says about the filesystem's quotas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QgroupStatus {
    /// Quotas are not enabled, so no snapshot has an exclusive size. A
    /// result, not a failure: Leteo never enables them.
    QuotasOff,
    /// Quotas are on and stdout holds the qgroups.
    On {
        /// btrfs warned that the qgroup data is inconsistent, so the sizes
        /// may be stale until a rescan, which Leteo never starts.
        inconsistent: bool,
    },
    /// The run failed some other way, or was killed by a signal.
    Failed,
}

/// Judges one `btrfs qgroup show --raw -e <mount>` run, run under `LC_ALL=C`,
/// from its exit status and stderr.
///
/// Exit 0 is [`QgroupStatus::On`], inconsistent when stderr contains
/// `qgroup data inconsistent`. Exit 1 with stderr containing
/// `quotas not enabled` is [`QgroupStatus::QuotasOff`]. Anything else,
/// including exit 1 with other stderr and a signal (`None`), is
/// [`QgroupStatus::Failed`], never `QuotasOff`. Stdout is taken so the caller
/// hands over the whole capture, but the verdict does not read it:
/// [`parse_qgroup_show`] does.
pub fn classify_qgroup_show(status: Option<i32>, _stdout: &str, stderr: &str) -> QgroupStatus {
    match status {
        Some(0) => QgroupStatus::On {
            inconsistent: stderr.contains("qgroup data inconsistent"),
        },
        Some(1) if stderr.contains("quotas not enabled") => QgroupStatus::QuotasOff,
        _ => QgroupStatus::Failed,
    }
}

/// One snapshot subvolume with the bytes deleting it would free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotExclusive {
    /// The btrfs subvolume ID; not the snapper number.
    pub subvolume_id: u64,
    /// The path relative to the filesystem's top level, exactly as
    /// `btrfs subvolume list -s` wrote it.
    pub path: String,
    /// `N` when the path ends in `<N>/snapshot`, and `None` when it does not.
    pub snapper_number: Option<u32>,
    /// The exclusive bytes of qgroup `0/<subvolume_id>`, or `None` when
    /// there is no such qgroup: unknown, not zero.
    pub exclusive_bytes: Option<u64>,
}

/// Pairs each snapshot subvolume with the exclusive bytes of its level-0
/// qgroup, one entry per subvolume in `subvolumes`' order.
///
/// A qgroup whose ID names no subvolume in `subvolumes`, such as `0/5` or
/// the `0/256` of `@`, is dropped.
pub fn exclusive_by_snapshot(
    qgroups: &[Qgroup],
    subvolumes: &[SnapshotSubvolume],
) -> Vec<SnapshotExclusive> {
    subvolumes
        .iter()
        .map(|subvolume| SnapshotExclusive {
            subvolume_id: subvolume.id,
            path: subvolume.path.clone(),
            snapper_number: snapper_number(&subvolume.path),
            exclusive_bytes: qgroups
                .iter()
                .find(|qgroup| qgroup.subvolume_id == subvolume.id)
                .map(|qgroup| qgroup.exclusive),
        })
        .collect()
}

/// `token` as a `u64` when it is only ASCII digits, so `+1` is refused.
fn decimal(token: &str) -> Option<u64> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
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

    const SUBVOLUME_LIST: &str = include_str!("fixtures/btrfs-subvolume-list-s.txt");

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

    fn subvolume(
        id: u64,
        gen: u64,
        cgen: u64,
        top_level: u64,
        otime: &str,
        path: &str,
    ) -> SnapshotSubvolume {
        SnapshotSubvolume {
            id,
            gen,
            cgen,
            top_level,
            otime: otime.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    fn the_subvolume_list_is_read_exactly() {
        assert_eq!(
            parse_subvolume_list(SUBVOLUME_LIST),
            Ok(vec![
                subvolume(
                    259,
                    1310,
                    1204,
                    258,
                    "2026-10-01 09:12:44",
                    "@snapshots/1/snapshot"
                ),
                subvolume(
                    260,
                    1402,
                    1398,
                    258,
                    "2026-10-14 18:03:10",
                    "@snapshots/2/snapshot"
                ),
                subvolume(
                    261,
                    1405,
                    1403,
                    258,
                    "2026-10-14 18:05:52",
                    "@snapshots/3/snapshot"
                ),
                subvolume(
                    262,
                    1530,
                    1527,
                    258,
                    "2026-10-20 07:00:01",
                    "@snapshots/4/snapshot"
                ),
                subvolume(
                    263,
                    1611,
                    1609,
                    258,
                    "2026-10-22 21:40:17",
                    "@snapshots/5/snapshot"
                ),
                subvolume(
                    265,
                    1560,
                    1558,
                    264,
                    "2026-10-21 10:00:00",
                    "@home/.snapshots/1/snapshot"
                ),
                subvolume(
                    266,
                    1597,
                    1595,
                    264,
                    "2026-10-22 10:00:00",
                    "@home/.snapshots/2/snapshot"
                ),
                subvolume(
                    267,
                    1604,
                    1602,
                    264,
                    "2026-10-22 16:30:05",
                    "@home/.snapshots/3/snapshot"
                ),
                subvolume(
                    270,
                    1620,
                    1618,
                    5,
                    "2026-10-23 08:15:00",
                    "@backups/before kernel 6.17"
                ),
            ])
        );
    }

    #[test]
    fn the_subvolume_list_skips_blank_lines() {
        let line = "ID 259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 \
                    path @snapshots/1/snapshot";
        let expected = vec![subvolume(
            259,
            1310,
            1204,
            258,
            "2026-10-01 09:12:44",
            "@snapshots/1/snapshot",
        )];
        for case in [
            format!("\n{line}\n"),
            format!("{line}\n\n  \n"),
            format!("  \n{line}"),
        ] {
            assert_eq!(
                parse_subvolume_list(&case),
                Ok(expected.clone()),
                "{case:?}"
            );
        }
        for case in ["", "\n", "  \n\t\n"] {
            assert_eq!(parse_subvolume_list(case), Ok(vec![]), "{case:?}");
        }
    }

    #[test]
    fn the_subvolume_list_refuses_a_malformed_line() {
        let good = "ID 259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 \
                    path @snapshots/1/snapshot";
        let cases = [
            "ID 259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44",
            "ID 259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path ",
            "ID 259 gen 1310 top level 258 otime 2026-10-01 09:12:44 path @snapshots/1/snapshot",
            "ID 259 gen 1310 cgen 1204 top level 258 path @snapshots/1/snapshot",
            "ID 259 gen 1310 cgen 1204 level 258 otime 2026-10-01 09:12:44 path @snapshots/1/snapshot",
            "ERROR: not a btrfs filesystem",
        ];
        for case in cases {
            assert_eq!(
                parse_subvolume_list(case),
                Err(unrecognised(case)),
                "{case:?}"
            );
            let text = format!("{good}\n{case}\n");
            assert_eq!(
                parse_subvolume_list(&text),
                Err(unrecognised(case)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_subvolume_list_refuses_a_number_that_is_not_decimal() {
        let cases = [
            "ID x259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID +259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID -259 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID 0x103 gen 1310 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID 18446744073709551616 gen 1 cgen 1 top level 5 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID 259 gen 1e3 cgen 1204 top level 258 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID 259 gen 1310 cgen 12.4 top level 258 otime 2026-10-01 09:12:44 path a/1/snapshot",
            "ID 259 gen 1310 cgen 1204 top level five otime 2026-10-01 09:12:44 path a/1/snapshot",
        ];
        for case in cases {
            assert_eq!(
                parse_subvolume_list(case),
                Err(unrecognised(case)),
                "{case:?}"
            );
        }
    }

    const QGROUP_SHOW: &str = include_str!("fixtures/btrfs-qgroup-show-raw.txt");
    const QGROUP_SHOW_LEGACY: &str = include_str!("fixtures/btrfs-qgroup-show-raw-legacy.txt");
    const QUOTAS_OFF: &str = include_str!("fixtures/btrfs-qgroup-quotas-off.txt");

    fn qgroup(subvolume_id: u64, referenced: u64, exclusive: u64) -> Qgroup {
        Qgroup {
            subvolume_id,
            referenced,
            exclusive,
        }
    }

    #[test]
    fn the_qgroup_show_with_a_path_column_is_read_exactly() {
        assert_eq!(
            parse_qgroup_show(QGROUP_SHOW),
            Ok(vec![
                qgroup(5, 16384, 16384),
                qgroup(256, 9214820352, 412389376),
                qgroup(257, 48122183680, 31540232192),
                qgroup(258, 16384, 16384),
                qgroup(259, 8530116608, 604110848),
                qgroup(260, 8801423360, 46133248),
                qgroup(261, 8801488896, 180224),
                qgroup(262, 9020669952, 221405184),
                qgroup(263, 9198104576, 17907712),
                qgroup(264, 16384, 16384),
                qgroup(265, 45370638336, 2159497216),
                qgroup(266, 47912960000, 73334784),
                qgroup(268, 1073741824, 1073741824),
                qgroup(270, 9214836736, 327680),
            ])
        );
    }

    #[test]
    fn the_legacy_qgroup_show_is_read_exactly() {
        assert_eq!(
            parse_qgroup_show(QGROUP_SHOW_LEGACY),
            Ok(vec![
                qgroup(5, 16384, 16384),
                qgroup(256, 9214820352, 412389376),
                qgroup(259, 8530116608, 604110848),
                qgroup(260, 8801423360, 46133248),
                qgroup(261, 8801488896, 180224),
            ])
        );
    }

    #[test]
    fn the_qgroup_show_ignores_rows_above_level_0() {
        let header = "qgroupid rfer excl max_excl\n-------- ---- ---- --------\n";
        let text = format!("{header}1/100 4096 4096 none\n0/259 8192 4096 none\n2/7 1 1 none\n");
        assert_eq!(parse_qgroup_show(&text), Ok(vec![qgroup(259, 8192, 4096)]));
        assert!(QGROUP_SHOW.lines().any(|line| line.starts_with("1/")));
        let header_only = "Qgroupid Referenced Exclusive Max exclusive Path\n";
        assert_eq!(parse_qgroup_show(header_only), Ok(vec![]));
    }

    #[test]
    fn the_qgroup_show_refuses_a_byte_count_that_is_not_decimal() {
        let header = "Qgroupid Referenced Exclusive Max exclusive Path\n";
        let cases = [
            "0/259 8530116608 576.00MiB none @snapshots/1/snapshot",
            "0/259 8530116608 +604110848 none @snapshots/1/snapshot",
            "0/259 8530116608 -1 none @snapshots/1/snapshot",
            "0/259 8530116608 0x24000000 none @snapshots/1/snapshot",
            "0/259 8530116608 18446744073709551616 none @snapshots/1/snapshot",
            "0/259 7.94GiB 604110848 none @snapshots/1/snapshot",
            "0/259 8530116608 604110848 unlimited @snapshots/1/snapshot",
            "1/100 44356517888 1.01GiB none <5 member qgroups>",
        ];
        for case in cases {
            let text = format!("{header}{case}\n");
            assert_eq!(
                parse_qgroup_show(&text),
                Err(unrecognised(case)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_qgroup_show_refuses_an_unrecognised_shape() {
        let header = "qgroupid rfer excl max_excl\n";
        let rows = [
            "0/259 8530116608 604110848",
            "259 8530116608 604110848 none",
            "0/ 8530116608 604110848 none",
            "/259 8530116608 604110848 none",
            "0/x 8530116608 604110848 none",
            "0/259/1 8530116608 604110848 none",
        ];
        for row in rows {
            let text = format!("{header}{row}\n");
            assert_eq!(parse_qgroup_show(&text), Err(unrecognised(row)), "{text:?}");
        }
        assert_eq!(
            parse_qgroup_show(QUOTAS_OFF),
            Err(unrecognised(QUOTAS_OFF.trim_end()))
        );
        assert_eq!(
            parse_qgroup_show("subvolid rfer excl max_excl\n0/5 1 1 none\n"),
            Err(unrecognised("subvolid rfer excl max_excl"))
        );
        for case in ["", "\n", "  \n\t\n"] {
            assert_eq!(
                parse_qgroup_show(case),
                Err(SnapshotOutputError::Empty),
                "{case:?}"
            );
        }
    }

    fn exclusive(
        subvolume_id: u64,
        path: &str,
        snapper_number: Option<u32>,
        exclusive_bytes: Option<u64>,
    ) -> SnapshotExclusive {
        SnapshotExclusive {
            subvolume_id,
            path: path.to_string(),
            snapper_number,
            exclusive_bytes,
        }
    }

    #[test]
    fn exclusive_bytes_map_to_each_snapshot_by_subvolume_id() {
        let qgroups = parse_qgroup_show(QGROUP_SHOW).unwrap();
        let subvolumes = parse_subvolume_list(SUBVOLUME_LIST).unwrap();
        let mapped = exclusive_by_snapshot(&qgroups, &subvolumes);
        assert_eq!(
            mapped,
            vec![
                exclusive(259, "@snapshots/1/snapshot", Some(1), Some(604110848)),
                exclusive(260, "@snapshots/2/snapshot", Some(2), Some(46133248)),
                exclusive(261, "@snapshots/3/snapshot", Some(3), Some(180224)),
                exclusive(262, "@snapshots/4/snapshot", Some(4), Some(221405184)),
                exclusive(263, "@snapshots/5/snapshot", Some(5), Some(17907712)),
                exclusive(
                    265,
                    "@home/.snapshots/1/snapshot",
                    Some(1),
                    Some(2159497216)
                ),
                exclusive(266, "@home/.snapshots/2/snapshot", Some(2), Some(73334784)),
                // No `0/267` row: the size is unknown, not zero.
                exclusive(267, "@home/.snapshots/3/snapshot", Some(3), None),
                exclusive(270, "@backups/before kernel 6.17", None, Some(327680)),
            ]
        );
        for id in [5, 256, 257, 258, 264, 268] {
            assert!(qgroups.iter().any(|q| q.subvolume_id == id), "{id}");
            assert!(mapped.iter().all(|s| s.subvolume_id != id), "{id}");
        }
    }

    #[test]
    fn exclusive_by_snapshot_without_qgroups_or_snapshots() {
        let subvolumes = parse_subvolume_list(SUBVOLUME_LIST).unwrap();
        let mapped = exclusive_by_snapshot(&[], &subvolumes);
        assert_eq!(mapped.len(), subvolumes.len());
        assert!(mapped.iter().all(|s| s.exclusive_bytes.is_none()));
        let qgroups = parse_qgroup_show(QGROUP_SHOW).unwrap();
        assert_eq!(exclusive_by_snapshot(&qgroups, &[]), vec![]);
    }

    #[test]
    fn quotas_not_enabled_is_quotas_off() {
        assert_eq!(
            QUOTAS_OFF,
            "ERROR: can't list qgroups: quotas not enabled\n"
        );
        assert_eq!(
            classify_qgroup_show(Some(1), "", QUOTAS_OFF),
            QgroupStatus::QuotasOff
        );
    }

    #[test]
    fn exit_0_is_on_and_inconsistent_only_when_stderr_warns() {
        assert_eq!(
            classify_qgroup_show(Some(0), QGROUP_SHOW, ""),
            QgroupStatus::On {
                inconsistent: false
            }
        );
        assert_eq!(
            classify_qgroup_show(
                Some(0),
                QGROUP_SHOW,
                "WARNING: qgroup data inconsistent, rescan recommended\n"
            ),
            QgroupStatus::On { inconsistent: true }
        );
    }

    #[test]
    fn any_other_failure_is_failed_never_quotas_off() {
        let cases = [
            (Some(1), ""),
            (
                Some(1),
                "ERROR: cannot access '/': No such file or directory\n",
            ),
            (Some(1), "ERROR: not a btrfs filesystem: /\n"),
            (Some(2), QUOTAS_OFF),
            (Some(127), ""),
            (Some(-1), QUOTAS_OFF),
            (None, QUOTAS_OFF),
            (None, ""),
        ];
        for (status, stderr) in cases {
            assert_eq!(
                classify_qgroup_show(status, "", stderr),
                QgroupStatus::Failed,
                "{status:?} {stderr:?}"
            );
        }
    }
}
