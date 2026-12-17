//! Why a Run's Not yet returned has not come back: the gap between space
//! deleted and space freed, split cause by cause.
//!
//! Only two causes return on their own: btrfs still settling, and files the
//! Run deleted that a running process still holds open, which come back when
//! it closes them. Snapshots, compression and other writers do not, and a
//! cause whose size cannot be measured carries no number, never a guess.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::Reconciliation;

/// The suffix the kernel gives an fd link whose file was unlinked.
const DELETED_SUFFIX: &str = " (deleted)";

/// One open file descriptor of a process, as the `/proc` adapter read it:
/// the link of `/proc/<pid>/fd/<n>` and the metadata of the file behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFd {
    /// The process's id.
    pub pid: u32,
    /// The process's name, from `/proc/<pid>/comm`; empty when unread.
    pub process: String,
    /// The fd's link text, as `readlink` gives it.
    pub link: String,
    /// The file's device.
    pub dev: u64,
    /// The file's inode.
    pub ino: u64,
    /// The file's link count: 0 once every name of it is gone.
    pub links: u64,
    /// The file's allocated bytes, `st_blocks × 512`, as Deleted counts it.
    pub bytes: u64,
}

/// What one read of `/proc` found: every open fd it could read, and how
/// many processes it could not inspect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenFdScan {
    /// The open fds read, in `/proc` order.
    pub fds: Vec<OpenFd>,
    /// Processes whose `fd` directory could not be read, such as another
    /// user's or root's, or that the time budget left unread. Their bytes are
    /// never guessed.
    pub uninspected: u32,
}

/// One process holding open files a Run deleted.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldOpen {
    /// The process's id.
    pub pid: u32,
    /// The process's name; empty when unread.
    pub process: String,
    /// The allocated bytes of the distinct deleted files it holds: about
    /// what closing it frees, less any another process also holds.
    pub bytes: u64,
}

/// The deleted files a Run's paths left held open, from [`held_open`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenFiles {
    /// Each process holding one, most bytes first, then by pid.
    pub processes: Vec<HeldOpen>,
    /// The allocated bytes of the distinct files held, each counted once
    /// however many processes or fds hold it.
    pub held_bytes: u64,
    /// Copied from [`OpenFdScan::uninspected`].
    pub uninspected: u32,
}

/// The path a deleted file had, from its fd link: `link` without the
/// kernel's ` (deleted)` suffix, when it has the suffix and is absolute.
/// Anything else (a live file, a socket, `anon_inode:…`) is `None`.
pub fn deleted_target(link: &str) -> Option<&str> {
    link.strip_suffix(DELETED_SUFFIX)
        .filter(|path| path.starts_with('/'))
}

/// The files in `scan` that a Run deleted and that are still held open: an
/// fd whose file has no name left ([`OpenFd::links`] 0), whose link is a
/// [`deleted_target`], and whose path is one of `deleted` or inside one,
/// compared component by component. A file deleted before the Run, held
/// open since, is not the Run's and is left out. Files are told apart by
/// device and inode, so one file held by many fds counts once.
pub fn held_open(scan: &OpenFdScan, deleted: &[&Path]) -> OpenFiles {
    let ours = scan.fds.iter().filter(|fd| {
        fd.links == 0
            && deleted_target(&fd.link)
                .is_some_and(|path| deleted.iter().any(|tree| Path::new(path).starts_with(tree)))
    });
    let mut files: BTreeSet<(u64, u64)> = BTreeSet::new();
    let mut held_bytes = 0u64;
    let mut holders: BTreeMap<u32, Holder> = BTreeMap::new();
    for fd in ours {
        let file = (fd.dev, fd.ino);
        if files.insert(file) {
            held_bytes = held_bytes.saturating_add(fd.bytes);
        }
        let holder = holders.entry(fd.pid).or_insert_with(|| Holder {
            process: fd.process.clone(),
            files: BTreeSet::new(),
            bytes: 0,
        });
        if holder.files.insert(file) {
            holder.bytes = holder.bytes.saturating_add(fd.bytes);
        }
    }
    let mut processes: Vec<HeldOpen> = holders
        .into_iter()
        .map(|(pid, holder)| HeldOpen {
            pid,
            process: holder.process,
            bytes: holder.bytes,
        })
        .collect();
    processes.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.pid.cmp(&b.pid)));
    OpenFiles {
        processes,
        held_bytes,
        uninspected: scan.uninspected,
    }
}

/// One process's distinct held files, as [`held_open`] gathers them.
struct Holder {
    process: String,
    files: BTreeSet<(u64, u64)>,
    bytes: u64,
}

/// One cause of a Run's Not yet returned.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapCause {
    /// Which cause, with its details.
    #[serde(flatten)]
    pub kind: GapCauseKind,
    /// The part of Not yet returned it accounts for; `None` when that
    /// cannot be measured, which is never shown as 0.
    pub bytes: Option<u64>,
    /// Whether the space comes back without the user doing anything more
    /// than waiting or closing a program. Only settling and held-open files
    /// do.
    pub returns_on_its_own: bool,
}

/// The causes [`attribute_gap`] names.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "cause", rename_all = "kebab-case")]
pub enum GapCauseKind {
    /// A Stop cut the btrfs settle wait short (D275): the next commit may
    /// still return space.
    Settling,
    /// Files the Run deleted that running processes still hold open; the
    /// space returns when each process closes them or exits.
    #[serde(rename_all = "camelCase")]
    OpenFiles {
        /// Each process holding one, most bytes first.
        processes: Vec<HeldOpen>,
        /// Processes whose open files could not be inspected.
        uninspected_processes: u32,
    },
    /// btrfs snapshots taken before the Run may still reference what it
    /// deleted (D277). How much is not known here.
    #[serde(rename_all = "camelCase")]
    Snapshots {
        /// The most they can pin: what the Run deleted from subvolumes a
        /// snapper config snapshots, never more than is missing (see
        /// [`snapshotted_bytes`]). `None` when the configs could not be
        /// read, and in records written before it was measured.
        #[serde(default)]
        at_most_bytes: Option<u64>,
    },
    /// The Volume compresses, so Deleted, the uncompressed size, counts
    /// bytes that were never on disk (D219). Explained, never estimated.
    Compression,
    /// Other programs wrote to the Volume during the Run, at least
    /// `written_bytes` more than the Run freed.
    #[serde(rename_all = "camelCase")]
    OtherWriters {
        /// [`Reconciliation::other_writes_bytes`].
        written_bytes: u64,
    },
    /// What no measured cause accounts for.
    Unexplained,
}

/// What [`attribute_gap`] knows beyond the Reconciliation itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GapEvidence {
    /// The deleted files still held open, when `/proc` was read.
    pub open_files: Option<OpenFiles>,
    /// Whether snapshots may pin what was deleted: a btrfs Volume with
    /// snapper configured (D277).
    pub snapshots_may_pin: bool,
    /// What the Run deleted from subvolumes snapper snapshots, from
    /// [`snapshotted_bytes`]; `None` when that is not known.
    pub snapshotted_bytes: Option<u64>,
}

/// The causes of `reconciliation`'s Not yet returned, comes-back-on-its-own
/// causes first, and none when nothing is missing or it was not measured.
///
/// Only held-open files have a measured size: they account for up to what is
/// missing, and the rest is [`GapCauseKind::Unexplained`] with its bytes.
/// Settling, compression, snapshots and other writers are listed when they
/// apply, each with no bytes. Snapshots carry the most they can pin, and are
/// left out when the Run deleted nothing from a snapshotted subvolume. An inspection that found nothing held but
/// could not read some processes is listed with no bytes and does not return
/// on its own, since nothing is known to be held.
pub fn attribute_gap(reconciliation: &Reconciliation, evidence: &GapEvidence) -> Vec<GapCause> {
    let missing = match reconciliation.not_yet_returned_bytes {
        Some(bytes) if bytes > 0 => bytes,
        _ => return Vec::new(),
    };
    let mut remaining = missing;
    let mut causes = Vec::new();
    if reconciliation.may_still_be_settling {
        causes.push(unknown(GapCauseKind::Settling, true));
    }
    if let Some(open) = &evidence.open_files {
        if open.held_bytes > 0 || open.uninspected > 0 {
            let bytes = (open.held_bytes > 0).then(|| open.held_bytes.min(remaining));
            remaining -= bytes.unwrap_or(0);
            causes.push(GapCause {
                kind: GapCauseKind::OpenFiles {
                    processes: open.processes.clone(),
                    uninspected_processes: open.uninspected,
                },
                bytes,
                returns_on_its_own: open.held_bytes > 0,
            });
        }
    }
    if reconciliation.may_be_compressed {
        causes.push(unknown(GapCauseKind::Compression, false));
    }
    if evidence.snapshots_may_pin && evidence.snapshotted_bytes != Some(0) {
        causes.push(unknown(
            GapCauseKind::Snapshots {
                at_most_bytes: evidence.snapshotted_bytes.map(|bytes| bytes.min(missing)),
            },
            false,
        ));
    }
    if reconciliation.other_writes_bytes > 0 {
        causes.push(unknown(
            GapCauseKind::OtherWriters {
                written_bytes: reconciliation.other_writes_bytes,
            },
            false,
        ));
    }
    if remaining > 0 {
        causes.push(GapCause {
            kind: GapCauseKind::Unexplained,
            bytes: Some(remaining),
            returns_on_its_own: false,
        });
    }
    causes
}

/// How much of what a Run deleted lies on a subvolume a snapper config
/// snapshots, and so the most its snapshots can pin.
///
/// Each of `deleted` is one Step's paths and the bytes it deleted. A path
/// lies on the deepest of `mounts` that holds it, compared component by
/// component, as the pin check reads it; it is snapshotted when that mount's
/// target is one of `subvolumes`, the configs' `SUBVOLUME`s. A Step counts
/// whole when any of its paths is snapshotted, so the figure can be high,
/// never low.
pub fn snapshotted_bytes(
    subvolumes: &[&Path],
    mounts: &[&Path],
    deleted: &[(Vec<&Path>, u64)],
) -> u64 {
    let snapshotted = |path: &Path| {
        mounts
            .iter()
            .filter(|mount| path.starts_with(mount))
            .max_by_key(|mount| mount.components().count())
            .is_some_and(|mount| subvolumes.contains(mount))
    };
    deleted
        .iter()
        .filter(|(paths, _)| paths.iter().any(|path| snapshotted(path)))
        .fold(0u64, |sum, (_, bytes)| sum.saturating_add(*bytes))
}

/// A cause of no measured size.
fn unknown(kind: GapCauseKind, returns_on_its_own: bool) -> GapCause {
    GapCause {
        kind,
        bytes: None,
        returns_on_its_own,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::domain::{reconcile, DfReading};

    fn fd(pid: u32, process: &str, link: &str, ino: u64, bytes: u64) -> OpenFd {
        OpenFd {
            pid,
            process: process.into(),
            link: link.into(),
            dev: 7,
            ino,
            links: 0,
            bytes,
        }
    }

    fn scan(fds: Vec<OpenFd>, uninspected: u32) -> OpenFdScan {
        OpenFdScan { fds, uninspected }
    }

    fn cache() -> PathBuf {
        PathBuf::from("/home/ana/.cache/thumbs")
    }

    #[test]
    fn only_an_absolute_link_with_the_deleted_suffix_names_a_deleted_file() {
        assert_eq!(deleted_target("/a/b (deleted)"), Some("/a/b"));
        assert_eq!(
            deleted_target("/a/b (deleted) (deleted)"),
            Some("/a/b (deleted)")
        );
        assert_eq!(deleted_target("/a/b"), None);
        assert_eq!(deleted_target("socket:[123]"), None);
        assert_eq!(deleted_target("anon_inode:[eventfd] (deleted)"), None);
        assert_eq!(deleted_target("/a/b (deleted)\n"), None);
    }

    #[test]
    fn a_deleted_file_under_a_run_path_is_held_by_its_process() {
        let open = held_open(
            &scan(
                vec![fd(
                    41,
                    "firefox",
                    "/home/ana/.cache/thumbs/x.png (deleted)",
                    1,
                    4096,
                )],
                3,
            ),
            &[cache().as_path()],
        );
        assert_eq!(
            open,
            OpenFiles {
                processes: vec![HeldOpen {
                    pid: 41,
                    process: "firefox".into(),
                    bytes: 4096
                }],
                held_bytes: 4096,
                uninspected: 3,
            }
        );
    }

    #[test]
    fn files_outside_the_run_paths_or_still_named_are_not_held() {
        let mut named = fd(5, "vim", "/home/ana/.cache/thumbs/a (deleted)", 2, 10);
        named.links = 1;
        let fds = vec![
            fd(1, "a", "/home/ana/.cache/thumbsx/a (deleted)", 1, 10),
            fd(2, "b", "/home/ana/notes.txt (deleted)", 3, 10),
            fd(3, "c", "/home/ana/.cache/thumbs/live.png", 4, 10),
            named,
        ];
        let open = held_open(&scan(fds, 0), &[cache().as_path()]);
        assert_eq!(open, OpenFiles::default());
    }

    #[test]
    fn one_file_held_by_two_fds_or_processes_counts_once_in_the_total() {
        let fds = vec![
            fd(9, "mpv", "/home/ana/.cache/thumbs/v (deleted)", 1, 1000),
            fd(9, "mpv", "/home/ana/.cache/thumbs/v (deleted)", 1, 1000),
            fd(
                3,
                "mpv-helper",
                "/home/ana/.cache/thumbs/v (deleted)",
                1,
                1000,
            ),
            fd(
                3,
                "mpv-helper",
                "/home/ana/.cache/thumbs/w (deleted)",
                2,
                5000,
            ),
        ];
        let open = held_open(&scan(fds, 0), &[cache().as_path()]);
        assert_eq!(open.held_bytes, 6000);
        assert_eq!(
            open.processes,
            vec![
                HeldOpen {
                    pid: 3,
                    process: "mpv-helper".into(),
                    bytes: 6000
                },
                HeldOpen {
                    pid: 9,
                    process: "mpv".into(),
                    bytes: 1000
                },
            ]
        );
    }

    #[test]
    fn the_same_inode_on_another_device_is_another_file() {
        let mut other = fd(1, "a", "/home/ana/.cache/thumbs/b (deleted)", 1, 20);
        other.dev = 8;
        let fds = vec![
            fd(1, "a", "/home/ana/.cache/thumbs/a (deleted)", 1, 10),
            other,
        ];
        assert_eq!(
            held_open(&scan(fds, 0), &[cache().as_path()]).held_bytes,
            30
        );
    }

    fn df(used_bytes: u64) -> Option<DfReading> {
        Some(DfReading {
            avail_bytes: 0,
            used_bytes,
        })
    }

    /// A Reconciliation of `deleted` bytes that gained `gained`.
    fn missing(deleted: u64, gained: i64) -> Reconciliation {
        let after = 10_000u64.checked_add_signed(-gained).unwrap();
        reconcile(deleted, 0, &[df(10_000)], &[df(after)], 0, false, false)
    }

    fn kinds(causes: &[GapCause]) -> Vec<&GapCauseKind> {
        causes.iter().map(|cause| &cause.kind).collect()
    }

    #[test]
    fn nothing_missing_or_unmeasured_has_no_cause() {
        let evidence = GapEvidence {
            snapshots_may_pin: true,
            ..GapEvidence::default()
        };
        assert!(attribute_gap(&missing(100, 100), &evidence).is_empty());
        assert!(attribute_gap(&missing(100, 250), &evidence).is_empty());
        let unmeasured = reconcile(100, 0, &[None], &[df(1)], 0, true, true);
        assert!(attribute_gap(&unmeasured, &evidence).is_empty());
    }

    #[test]
    fn with_no_evidence_the_whole_gap_is_unexplained() {
        let causes = attribute_gap(&missing(100, 60), &GapEvidence::default());
        assert_eq!(
            causes,
            vec![GapCause {
                kind: GapCauseKind::Unexplained,
                bytes: Some(40),
                returns_on_its_own: false,
            }]
        );
    }

    #[test]
    fn held_open_files_account_for_their_bytes_and_return_on_their_own() {
        let evidence = GapEvidence {
            open_files: Some(OpenFiles {
                processes: vec![HeldOpen {
                    pid: 7,
                    process: "steam".into(),
                    bytes: 30,
                }],
                held_bytes: 30,
                uninspected: 2,
            }),
            snapshots_may_pin: false,
            snapshotted_bytes: None,
        };
        let causes = attribute_gap(&missing(100, 60), &evidence);
        assert_eq!(causes.len(), 2);
        assert_eq!(causes[0].bytes, Some(30));
        assert!(causes[0].returns_on_its_own);
        assert!(matches!(
            &causes[0].kind,
            GapCauseKind::OpenFiles { processes, uninspected_processes: 2 } if processes.len() == 1
        ));
        assert_eq!(causes[1].kind, GapCauseKind::Unexplained);
        assert_eq!(causes[1].bytes, Some(10));
    }

    #[test]
    fn held_bytes_never_account_for_more_than_is_missing() {
        let evidence = GapEvidence {
            open_files: Some(OpenFiles {
                processes: vec![],
                held_bytes: 500,
                uninspected: 0,
            }),
            snapshots_may_pin: false,
            snapshotted_bytes: None,
        };
        let causes = attribute_gap(&missing(100, 60), &evidence);
        assert_eq!(causes.len(), 1);
        assert_eq!(causes[0].bytes, Some(40));
    }

    #[test]
    fn processes_that_could_not_be_inspected_are_listed_without_bytes() {
        let evidence = GapEvidence {
            open_files: Some(OpenFiles {
                processes: vec![],
                held_bytes: 0,
                uninspected: 12,
            }),
            snapshots_may_pin: false,
            snapshotted_bytes: None,
        };
        let causes = attribute_gap(&missing(100, 60), &evidence);
        assert_eq!(causes[0].bytes, None);
        assert!(!causes[0].returns_on_its_own);
        assert_eq!(causes[1].bytes, Some(40));
        let none = GapEvidence {
            open_files: Some(OpenFiles::default()),
            snapshots_may_pin: false,
            snapshotted_bytes: None,
        };
        assert_eq!(
            kinds(&attribute_gap(&missing(100, 60), &none)),
            [&GapCauseKind::Unexplained]
        );
    }

    #[test]
    fn every_unmeasured_cause_is_listed_in_order_with_no_bytes() {
        let mut r = missing(100, -10);
        r.may_still_be_settling = true;
        r.may_be_compressed = true;
        let evidence = GapEvidence {
            open_files: Some(OpenFiles {
                processes: vec![],
                held_bytes: 25,
                uninspected: 1,
            }),
            snapshots_may_pin: true,
            snapshotted_bytes: None,
        };
        let causes = attribute_gap(&r, &evidence);
        assert_eq!(
            kinds(&causes),
            [
                &GapCauseKind::Settling,
                &GapCauseKind::OpenFiles {
                    processes: vec![],
                    uninspected_processes: 1
                },
                &GapCauseKind::Compression,
                &GapCauseKind::Snapshots {
                    at_most_bytes: None
                },
                &GapCauseKind::OtherWriters { written_bytes: 10 },
                &GapCauseKind::Unexplained,
            ]
        );
        let bytes: Vec<Option<u64>> = causes.iter().map(|c| c.bytes).collect();
        assert_eq!(bytes, [None, Some(25), None, None, None, Some(75)]);
        let back: Vec<bool> = causes.iter().map(|c| c.returns_on_its_own).collect();
        assert_eq!(back, [true, true, false, false, false, false]);
    }

    fn snapper(at_most: Option<u64>) -> GapEvidence {
        GapEvidence {
            snapshots_may_pin: true,
            snapshotted_bytes: at_most,
            ..GapEvidence::default()
        }
    }

    #[test]
    fn snapshots_carry_the_most_they_can_pin_capped_at_what_is_missing() {
        let causes = attribute_gap(&missing(100, 60), &snapper(Some(7)));
        assert_eq!(
            causes[0].kind,
            GapCauseKind::Snapshots {
                at_most_bytes: Some(7)
            }
        );
        assert_eq!(causes[0].bytes, None);
        assert_eq!(causes[1].bytes, Some(40));
        let capped = attribute_gap(&missing(100, 60), &snapper(Some(500)));
        assert_eq!(
            capped[0].kind,
            GapCauseKind::Snapshots {
                at_most_bytes: Some(40)
            }
        );
    }

    #[test]
    fn snapshots_are_left_out_when_nothing_deleted_was_snapshotted() {
        let causes = attribute_gap(&missing(100, 60), &snapper(Some(0)));
        assert_eq!(kinds(&causes), [&GapCauseKind::Unexplained]);
    }

    #[test]
    fn compression_comes_before_snapshots() {
        let mut r = missing(100, 60);
        r.may_be_compressed = true;
        let causes = attribute_gap(&r, &snapper(None));
        assert_eq!(
            kinds(&causes),
            [
                &GapCauseKind::Compression,
                &GapCauseKind::Snapshots {
                    at_most_bytes: None
                },
                &GapCauseKind::Unexplained,
            ]
        );
    }

    #[test]
    fn only_steps_on_a_snapshotted_subvolume_count() {
        let root = Path::new("/");
        let home = Path::new("/home");
        let cache = Path::new("/var/cache");
        let mounts = [root, home, cache];
        let deleted = [
            (vec![Path::new("/var/lib/systemd/coredump")], 660),
            (vec![Path::new("/home/ana/.cache/uv")], 30_000),
            (vec![Path::new("/var/cache/pacman/pkg")], 9_000),
            (
                vec![Path::new("/home/ana/.npm"), Path::new("/var/lib/flatpak")],
                40,
            ),
        ];
        assert_eq!(snapshotted_bytes(&[root], &mounts, &deleted), 700);
        assert_eq!(snapshotted_bytes(&[home], &mounts, &deleted), 30_040);
        assert_eq!(snapshotted_bytes(&[], &mounts, &deleted), 0);
        // Components, not text: /homework is not under /home.
        let near = [(vec![Path::new("/homework/x")], 5)];
        assert_eq!(snapshotted_bytes(&[home], &mounts, &near), 0);
        assert_eq!(
            snapshotted_bytes(&[Path::new("/home/")], &mounts, &deleted[1..2]),
            30_000
        );
    }

    #[test]
    fn a_snapshots_cause_written_before_the_cap_reads_back() {
        let old =
            serde_json::json!({ "cause": "snapshots", "bytes": null, "returnsOnItsOwn": false });
        let cause: GapCause = serde_json::from_value(old).unwrap();
        assert_eq!(
            cause.kind,
            GapCauseKind::Snapshots {
                at_most_bytes: None
            }
        );
        let json = serde_json::to_value(unknown(
            GapCauseKind::Snapshots {
                at_most_bytes: Some(3),
            },
            false,
        ))
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "cause": "snapshots", "atMostBytes": 3, "bytes": null, "returnsOnItsOwn": false })
        );
    }

    #[test]
    fn causes_serialise_tagged_in_camel_case_and_read_back() {
        let causes = vec![
            GapCause {
                kind: GapCauseKind::OpenFiles {
                    processes: vec![HeldOpen {
                        pid: 7,
                        process: "steam".into(),
                        bytes: 30,
                    }],
                    uninspected_processes: 2,
                },
                bytes: Some(30),
                returns_on_its_own: true,
            },
            GapCause {
                kind: GapCauseKind::OtherWriters { written_bytes: 10 },
                bytes: None,
                returns_on_its_own: false,
            },
            unknown(GapCauseKind::Settling, true),
        ];
        let json = serde_json::to_value(&causes).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                {
                    "cause": "open-files",
                    "processes": [{ "pid": 7, "process": "steam", "bytes": 30 }],
                    "uninspectedProcesses": 2,
                    "bytes": 30,
                    "returnsOnItsOwn": true,
                },
                {
                    "cause": "other-writers",
                    "writtenBytes": 10,
                    "bytes": null,
                    "returnsOnItsOwn": false,
                },
                { "cause": "settling", "bytes": null, "returnsOnItsOwn": true },
            ])
        );
        let back: Vec<GapCause> = serde_json::from_value(json).unwrap();
        assert_eq!(back, causes);
    }
}
