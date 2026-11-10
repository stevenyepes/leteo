//! Runs the read-only query ops, which hand their result back on stdout
//! rather than change the system.
//!
//! A query op carries no path, config or mount: the helper discovers them as
//! root, through the [`System`] port, and builds every argv with `leteo-core`'s
//! snapshot-query builders. Each argv is captured with
//! [`System::capture`], never run through the [`Runner`](crate::runner::Runner),
//! and `op.commands()` is never called: it renders no argv for a query op.
//!
//! The btrfs filesystems come from root's own [`btrfs_mounts_argv`] capture,
//! read once per filesystem through the mount [`btrfs_mounts`] picks.
//!
//! `qgroup-show` only reads the qgroups. Leteo never enables quotas: a
//! filesystem with quotas off is `off` in the document, a result rather than a
//! failure, and nothing here enables them, rescans or syncs.
//!
//! The captures fail closed. findmnt exits 1 and prints nothing when no btrfs
//! filesystem is mounted, which is no mount rather than a failure. A discovery
//! that cannot be read, a findmnt that exits non-zero otherwise and findmnt
//! output that does not parse end as [`Exit::ProbeFailed`], a tool that cannot
//! be started as [`Exit::ToolMissing`], and one that times out or prints
//! non-UTF-8 as [`Exit::OpFailed`]; none of them gives a document. A listing
//! that runs and exits non-zero is not a failure of the op: its target is
//! `failed` in the document, and the run is still [`Exit::Ok`].

use std::collections::BTreeMap;
use std::io::Write;

use crate::audit::bounded;
use crate::exit::Exit;
use crate::runner::Execution;
use crate::system::{Captured, ProbeError, System};
use leteo_core::adapters::findmnt::{parse_findmnt, MountRow};
use leteo_core::adapters::snapper::config_subvolume;
use leteo_core::adapters::snapshots::{
    classify_qgroup_show, default_snapshot, running_snapshots, QgroupStatus, SnapshotOutputError,
};
use leteo_core::domain::{
    btrfs_mounts_argv, btrfs_snapshot_list_argv, is_valid_config_name, qgroup_show_argv,
    snapper_list_argv, ConfigListing, FilesystemListing, FilesystemQgroups, Listing, PrivilegedOp,
    ProtectedSnapshots, QgroupReading, QuotaCapture, Quotas, SnapshotListing,
};

/// How a query op ran: what it captured, and the document it gives.
#[derive(Debug)]
pub(crate) struct Query {
    /// Every argv it captured or tried to, in order: the audit line's `argv`.
    pub(crate) argvs: Vec<Vec<String>>,
    /// How the captures ran, for the audit line and the exit.
    pub(crate) execution: Execution,
    /// The compact JSON document and its `\n`, for stdout. Empty unless
    /// `execution` ended [`Exit::Ok`].
    pub(crate) document: String,
}

/// Runs the query op `op`.
///
/// [`run`](crate::run) sends only ops whose
/// [`is_query`](PrivilegedOp::is_query) is true. An action op captures
/// nothing and fails closed as [`Exit::OpFailed`], with no document.
pub(crate) fn run(op: &PrivilegedOp, system: &dyn System, stderr: &mut dyn Write) -> Query {
    match op {
        PrivilegedOp::SnapshotList => snapshot_list(system, stderr),
        PrivilegedOp::QgroupShow => qgroup_show(system, stderr),
        PrivilegedOp::PaccacheTrim { .. }
        | PrivilegedOp::JournalVacuum { .. }
        | PrivilegedOp::RemoveOrphans { .. }
        | PrivilegedOp::FlatpakUninstallUnused
        | PrivilegedOp::CoredumpClean
        | PrivilegedOp::SnapperDelete { .. }
        | PrivilegedOp::DockerPrune { .. } => Query {
            argvs: Vec::new(),
            execution: Execution {
                exit: Exit::OpFailed,
                statuses: Vec::new(),
                reason: Some("the op is not a query op".to_owned()),
            },
            document: String::new(),
        },
    }
}

/// Lists the snapshots of every snapper config, in sorted order, with one
/// [`snapper_list_argv`] capture each, and the snapshots no config may delete,
/// as [`protected_snapshots`] reads them. Each config also carries the
/// `SUBVOLUME` its file names, read through [`System::snapper_config`] and
/// parsed by core's [`config_subvolume`], or `None` when it cannot be read.
///
/// With no snapper, or no valid config, it lists every btrfs filesystem
/// instead, with one [`btrfs_snapshot_list_argv`] capture each through the
/// mount [`btrfs_mounts`] picks.
fn snapshot_list(system: &dyn System, stderr: &mut dyn Write) -> Query {
    let mut captures = Captures::new(system, stderr);
    let mut configs = if system.snapper_installed() {
        match system.snapper_configs() {
            Ok(configs) => configs,
            Err(e) => return captures.failed(Exit::ProbeFailed, &e),
        }
    } else {
        Vec::new()
    };
    // The port gives valid names only; checked again here because each one
    // becomes an argv element run as root.
    configs.retain(|config| is_valid_config_name(config));
    configs.sort_unstable();
    if configs.is_empty() {
        return btrfs_snapshot_list(captures);
    }

    let mut listings = Vec::with_capacity(configs.len());
    for config in configs {
        let captured = match captures.capture(snapper_list_argv(&config)) {
            Ok(captured) => captured,
            Err(e) => return captures.failed(capture_exit(&e), &e),
        };
        let subvolume = system
            .snapper_config(&config)
            .as_deref()
            .and_then(config_subvolume);
        listings.push(ConfigListing {
            config,
            listing: listing(captured),
            subvolume,
        });
    }
    captures.done(serde_json::to_string(&SnapshotListing::Snapper {
        configs: listings,
        protected: protected_snapshots(system),
    }))
}

/// The running and default snapshots, from the two probes the
/// `snapper-delete` re-check reads them with, parsed by core's
/// [`running_snapshots`] and [`default_snapshot`].
///
/// A probe that fails, or whose output does not parse, is
/// [`ProtectedSnapshots::Unknown`] with why, cut to the audit's field bound,
/// and not a failure of the listing.
fn protected_snapshots(system: &dyn System) -> ProtectedSnapshots {
    let known = || -> Result<ProtectedSnapshots, String> {
        let fsroot = system.root_fsroot().map_err(|e| e.to_string())?;
        let running = running_snapshots(&fsroot).map_err(|e| unparseable("findmnt", &e))?;
        let get_default = system.default_subvolume().map_err(|e| e.to_string())?;
        let default = default_snapshot(&get_default).map_err(|e| unparseable("btrfs", &e))?;
        Ok(ProtectedSnapshots::Known { running, default })
    };
    known().unwrap_or_else(|reason| ProtectedSnapshots::Unknown {
        reason: bounded(&reason),
    })
}

/// Why output of `tool` that does not parse leaves the protected snapshots
/// unknown, in the words the re-check's refusal uses.
fn unparseable(tool: &str, e: &SnapshotOutputError) -> String {
    ProbeError::Unparseable(format!("{tool}: {e}")).to_string()
}

/// Lists the snapshots of every btrfs filesystem [`btrfs_mounts`] finds, in
/// its order.
fn btrfs_snapshot_list(mut captures: Captures<'_>) -> Query {
    let mounts = match btrfs_mounts(&mut captures) {
        Ok(mounts) => mounts,
        Err(e) => return captures.failed(discovery_exit(&e), &e),
    };
    let mut filesystems = Vec::with_capacity(mounts.len());
    for BtrfsMount { target, uuid } in mounts {
        let captured = match captures.capture(btrfs_snapshot_list_argv(&target)) {
            Ok(captured) => captured,
            Err(e) => return captures.failed(capture_exit(&e), &e),
        };
        filesystems.push(FilesystemListing {
            mount: target,
            uuid,
            listing: listing(captured),
        });
    }
    captures.done(serde_json::to_string(&SnapshotListing::Btrfs {
        filesystems,
    }))
}

/// Reads the qgroups of every btrfs filesystem [`btrfs_mounts`] finds, in its
/// order, as [`quotas`] does for each.
fn qgroup_show(system: &dyn System, stderr: &mut dyn Write) -> Query {
    let mut captures = Captures::new(system, stderr);
    let mounts = match btrfs_mounts(&mut captures) {
        Ok(mounts) => mounts,
        Err(e) => return captures.failed(discovery_exit(&e), &e),
    };
    let mut filesystems = Vec::with_capacity(mounts.len());
    for BtrfsMount { target, uuid } in mounts {
        let quotas = match quotas(&mut captures, &target) {
            Ok(quotas) => quotas,
            Err(e) => return captures.failed(capture_exit(&e), &e),
        };
        filesystems.push(FilesystemQgroups {
            mount: target,
            uuid,
            quotas,
        });
    }
    captures.done(serde_json::to_string(&QgroupReading { filesystems }))
}

/// The quota state of the filesystem mounted at `mount`, from a
/// [`qgroup_show_argv`] capture judged by [`classify_qgroup_show`].
///
/// Quotas off is [`Quotas::Off`], and nothing more is captured. Quotas on also
/// captures [`btrfs_snapshot_list_argv`], so the app can name each qgroup's
/// snapshot. Either capture exiting any other way is [`Quotas::Failed`],
/// naming that capture: [`QuotaCapture::Qgroups`] or
/// [`QuotaCapture::Subvolumes`].
///
/// # Errors
///
/// The capture's own [`ProbeError`]; [`capture_exit`] gives the exit.
fn quotas(captures: &mut Captures<'_>, mount: &str) -> Result<Quotas, ProbeError> {
    let qgroups = captures.capture(qgroup_show_argv(mount))?;
    let inconsistent = match classify_qgroup_show(qgroups.status, &qgroups.stdout, &qgroups.stderr)
    {
        QgroupStatus::On { inconsistent } => inconsistent,
        QgroupStatus::QuotasOff => return Ok(Quotas::Off),
        QgroupStatus::Failed => return Ok(failed_quotas(QuotaCapture::Qgroups, &qgroups)),
    };
    let subvolumes = captures.capture(btrfs_snapshot_list_argv(mount))?;
    if subvolumes.status != Some(0) {
        return Ok(failed_quotas(QuotaCapture::Subvolumes, &subvolumes));
    }
    Ok(Quotas::On {
        qgroups: qgroups.stdout,
        subvolumes: subvolumes.stdout,
        inconsistent,
    })
}

/// A [`Quotas::Failed`] naming `capture`, the capture that exited non-zero,
/// with its stderr cut to the audit's field bound so the document stays
/// bounded.
fn failed_quotas(capture: QuotaCapture, captured: &Captured) -> Quotas {
    Quotas::Failed {
        capture,
        status: captured.status,
        stderr: bounded(&captured.stderr),
    }
}

/// One btrfs filesystem, and the mount a query reads it through.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BtrfsMount {
    /// The absolute mount point, as findmnt printed it.
    target: String,
    /// The filesystem UUID; empty when it has none.
    uuid: String,
}

/// The mounted btrfs filesystems, one [`BtrfsMount`] each, from a
/// [`btrfs_mounts_argv`] capture parsed by [`parse_findmnt`] and picked as
/// [`pick_mounts`] does.
///
/// findmnt exits 1 when its filter matches no filesystem, so exit 1 with a
/// blank stdout and stderr is no btrfs mount: an empty list.
///
/// # Errors
///
/// The capture's own [`ProbeError`], a [`ProbeError::Failed`] when findmnt
/// exits non-zero otherwise, including exit 1 with anything on stdout or
/// stderr, and a [`ProbeError::Unparseable`] when its output does not parse.
/// [`discovery_exit`] gives the exit for each.
fn btrfs_mounts(captures: &mut Captures<'_>) -> Result<Vec<BtrfsMount>, ProbeError> {
    let captured = captures.capture(btrfs_mounts_argv())?;
    match captured.status {
        Some(0) => {}
        // findmnt exits 1 when nothing matches, as pacman does in `orphan_output`.
        Some(1) if captured.stdout.trim().is_empty() && captured.stderr.trim().is_empty() => {
            return Ok(Vec::new());
        }
        status => {
            return Err(ProbeError::Failed {
                tool: "findmnt",
                status,
                stderr: captured.stderr.trim().to_string(),
            });
        }
    }
    let rows =
        parse_findmnt(&captured.stdout).map_err(|e| ProbeError::Unparseable(e.to_string()))?;
    Ok(pick_mounts(rows))
}

/// One mount per btrfs filesystem, sorted by target.
///
/// Only btrfs rows with an absolute target count. A filesystem is its UUID,
/// or its source when the UUID is empty. Of its mounts, the one whose fsroot
/// is `/` wins; with none, the shortest target, ties broken by byte order.
fn pick_mounts(rows: Vec<MountRow>) -> Vec<BtrfsMount> {
    let mut picked: BTreeMap<(bool, String), MountRow> = BTreeMap::new();
    for row in rows {
        if row.fs_type != "btrfs" || !row.target.starts_with('/') {
            continue;
        }
        let filesystem = if row.uuid.is_empty() {
            (true, row.source.clone())
        } else {
            (false, row.uuid.clone())
        };
        match picked.get(&filesystem) {
            Some(best) if preference(best) <= preference(&row) => {}
            _ => {
                picked.insert(filesystem, row);
            }
        }
    }
    let mut mounts: Vec<BtrfsMount> = picked
        .into_values()
        .map(|row| BtrfsMount {
            target: row.target,
            uuid: row.uuid,
        })
        .collect();
    mounts.sort_unstable_by(|a, b| a.target.cmp(&b.target));
    mounts
}

/// How a mount ranks for [`pick_mounts`]: the least wins.
fn preference(row: &MountRow) -> (bool, usize, &str) {
    (row.fsroot != "/", row.target.len(), &row.target)
}

/// The exit a discovery that failed ends the run with: [`Exit::ProbeFailed`]
/// for a [`ProbeError::Failed`], findmnt failing as [`btrfs_mounts`] judges
/// it, or a [`ProbeError::Unparseable`], output that does not parse. findmnt
/// exiting 1 with no output is no btrfs mount, not a failure, so it never
/// reaches here.
///
/// Any other error is the capture's own and gets the exit [`capture_exit`]
/// gives it: [`Exit::ToolMissing`] for a [`ProbeError::Spawn`],
/// [`Exit::OpFailed`] for a [`ProbeError::TimedOut`] or
/// [`ProbeError::NotUtf8`], and [`Exit::ProbeFailed`] for a
/// [`ProbeError::Read`].
fn discovery_exit(e: &ProbeError) -> Exit {
    match e {
        ProbeError::Failed { .. } | ProbeError::Unparseable(_) => Exit::ProbeFailed,
        ProbeError::Spawn { .. }
        | ProbeError::Read { .. }
        | ProbeError::TimedOut { .. }
        | ProbeError::NotUtf8 { .. } => capture_exit(e),
    }
}

/// The exit a capture that could not finish ends the run with:
/// [`Exit::ToolMissing`] when its tool could not be started, and
/// [`Exit::OpFailed`] when it started but timed out or printed output that is
/// not UTF-8.
///
/// The other arms cover errors [`System::capture`] does not return today. A
/// [`ProbeError::Read`], a file that could not be read, is
/// [`Exit::ProbeFailed`], as an unreadable snapper config listing is in
/// [`snapshot_list`]. A [`ProbeError::Failed`] or [`ProbeError::Unparseable`]
/// is [`Exit::OpFailed`].
fn capture_exit(e: &ProbeError) -> Exit {
    match e {
        ProbeError::Spawn { .. } => Exit::ToolMissing,
        ProbeError::Read { .. } => Exit::ProbeFailed,
        ProbeError::Failed { .. }
        | ProbeError::TimedOut { .. }
        | ProbeError::NotUtf8 { .. }
        | ProbeError::Unparseable(_) => Exit::OpFailed,
    }
}

/// A listing's result: its stdout when it exited 0, and otherwise how it
/// exited and its stderr, cut to the audit's field bound so the document
/// stays bounded.
fn listing(captured: Captured) -> Listing {
    if captured.status == Some(0) {
        Listing::Listed {
            output: captured.stdout,
        }
    } else {
        Listing::Failed {
            status: captured.status,
            stderr: bounded(&captured.stderr),
        }
    }
}

/// The captures of one query run, recorded as the audit line needs them.
struct Captures<'a> {
    /// Where each argv is captured.
    system: &'a dyn System,
    /// Where each argv is logged before it runs.
    stderr: &'a mut dyn Write,
    /// Every argv captured or tried, in order.
    argvs: Vec<Vec<String>>,
    /// One entry per argv that was started.
    statuses: Vec<Option<i32>>,
}

impl<'a> Captures<'a> {
    fn new(system: &'a dyn System, stderr: &'a mut dyn Write) -> Self {
        Self {
            system,
            stderr,
            argvs: Vec::new(),
            statuses: Vec::new(),
        }
    }

    /// Writes `leteo-helper: $ <argv joined by spaces>` to stderr, ignoring a
    /// write error, then captures `argv` and records it.
    fn capture(&mut self, argv: Vec<String>) -> Result<Captured, ProbeError> {
        let _ = writeln!(self.stderr, "leteo-helper: $ {}", argv.join(" "));
        let result = self.system.capture(&argv);
        self.argvs.push(argv);
        match &result {
            Ok(captured) => self.statuses.push(captured.status),
            // It never started, so it has no status.
            Err(ProbeError::Spawn { .. }) => {}
            // It started, but its code is lost: killed at the deadline, or
            // its output was refused.
            Err(_) => self.statuses.push(None),
        }
        result
    }

    /// Ends the run as `exit` because of `e`, with no document.
    fn failed(self, exit: Exit, e: &ProbeError) -> Query {
        Query {
            argvs: self.argvs,
            execution: Execution {
                exit,
                statuses: self.statuses,
                reason: Some(e.to_string()),
            },
            document: String::new(),
        }
    }

    /// Ends the run [`Exit::Ok`] with `json`, the result serialised, as the
    /// document, or [`Exit::OpFailed`] with none when it did not serialise.
    fn done(self, json: serde_json::Result<String>) -> Query {
        let (exit, reason, document) = match json {
            Ok(json) => (Exit::Ok, None, json + "\n"),
            Err(e) => (
                Exit::OpFailed,
                Some(format!("could not write the result: {e}")),
                String::new(),
            ),
        };
        Query {
            argvs: self.argvs,
            execution: Execution {
                exit,
                statuses: self.statuses,
                reason,
            },
            document,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io;

    use serde_json::{json, Value};

    use super::*;
    use crate::test_support::{
        audit_location, run_with, CaptureFailure, FakeRunner, FakeSystem, Ran, AUDIT_KEYS,
    };

    const SNAPSHOT_LIST: &str = r#"{"op":"snapshot-list"}"#;

    const ROOT_CSV: &str = "number,date,description,cleanup,type,pre-number\n\
                            0,,current,,single,\n\
                            1,2026-10-01 09:00:00,timeline,timeline,single,\n";
    const HOME_CSV: &str = "number,date,description,cleanup,type,pre-number\n\
                            0,,current,,single,\n";
    const ROOT_CONFIG: &str = "# subvolume to snapshot\nSUBVOLUME=\"/\"\nFSTYPE=\"btrfs\"\n";
    const HOME_CONFIG: &str = "SUBVOLUME=\"/home\"\nFSTYPE=\"btrfs\"\n";

    /// Two btrfs filesystems: one mounted at `/`, `/home` and `/.snapshots`,
    /// the other at `/srv` and, from its top level, `/mnt/pool`.
    const FINDMNT_BTRFS: &str =
        include_str!("../../leteo-core/src/adapters/fixtures/findmnt-btrfs.txt");
    const ROOT_UUID: &str = "11111111-2222-3333-4444-555555555555";
    const POOL_UUID: &str = "66666666-7777-8888-9999-000000000000";
    const ROOT_SUBVOLUMES: &str =
        "ID 260 gen 90 cgen 80 top level 258 otime 2026-10-01 09:00:00 path .snapshots/1/snapshot\n";

    fn listed(stdout: &str) -> Result<Captured, CaptureFailure> {
        Ok(Captured {
            status: Some(0),
            stdout: stdout.to_owned(),
            stderr: String::new(),
        })
    }

    /// A system with snapper installed and the configs `home` and `root`,
    /// whose listings print `home` and `root`.
    fn snapper_system(
        home: Result<Captured, CaptureFailure>,
        root: Result<Captured, CaptureFailure>,
    ) -> FakeSystem {
        let mut system = FakeSystem::safe();
        system.config_files.insert("home", HOME_CONFIG);
        system.config_files.insert("root", ROOT_CONFIG);
        system.captures.insert(snapper_list_argv("home"), home);
        system.captures.insert(snapper_list_argv("root"), root);
        system
    }

    /// A system whose findmnt capture gives `findmnt`, and whose listing of
    /// `/` prints `ROOT_SUBVOLUMES` and of `/mnt/pool` exits 1.
    fn btrfs_system(findmnt: Result<Captured, CaptureFailure>) -> FakeSystem {
        let mut system = FakeSystem::safe();
        system.captures.insert(btrfs_mounts_argv(), findmnt);
        system
            .captures
            .insert(btrfs_snapshot_list_argv("/"), listed(ROOT_SUBVOLUMES));
        system.captures.insert(
            btrfs_snapshot_list_argv("/mnt/pool"),
            Ok(Captured {
                status: Some(1),
                stdout: String::new(),
                stderr: "ERROR\n".to_owned(),
            }),
        );
        system
    }

    fn run(system: &FakeSystem) -> Ran {
        let (_, audit) = audit_location();
        run_with(SNAPSHOT_LIST, system, FakeRunner::default(), &audit)
    }

    const QGROUP_SHOW: &str = r#"{"op":"qgroup-show"}"#;
    const QGROUPS: &str =
        include_str!("../../leteo-core/src/adapters/fixtures/btrfs-qgroup-show-raw.txt");
    const QUOTAS_OFF: &str =
        include_str!("../../leteo-core/src/adapters/fixtures/btrfs-qgroup-quotas-off.txt");

    fn exited(status: Option<i32>, stdout: &str, stderr: &str) -> Result<Captured, CaptureFailure> {
        Ok(Captured {
            status,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        })
    }

    /// A system whose findmnt capture lists `/` alone, and whose qgroup show
    /// of `/` gives `qgroups`.
    fn qgroup_system(qgroups: Result<Captured, CaptureFailure>) -> FakeSystem {
        let root = FINDMNT_BTRFS.lines().next().unwrap().to_owned() + "\n";
        let mut system = FakeSystem::safe();
        system.captures.insert(btrfs_mounts_argv(), listed(&root));
        system.captures.insert(qgroup_show_argv("/"), qgroups);
        system
            .captures
            .insert(btrfs_snapshot_list_argv("/"), listed(ROOT_SUBVOLUMES));
        system
    }

    fn run_qgroup_show(system: &FakeSystem) -> Ran {
        let (_, audit) = audit_location();
        run_with(QGROUP_SHOW, system, FakeRunner::default(), &audit)
    }

    /// The one audit line of `ran`, asserted to be a `qgroup-show` that
    /// ended ok, recorded every argv it captured and has `statuses`.
    fn assert_qgroup_audit(ran: &Ran, statuses: Value) {
        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        let keys: BTreeSet<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(AUDIT_KEYS));
        assert_eq!(line["op"], "qgroup-show");
        assert_eq!(line["args"], json!({}));
        assert_eq!(line["argv"], json!(ran.captured));
        assert_eq!(line["argv"][0], json!(btrfs_mounts_argv()));
        assert_eq!(line["statuses"], statuses);
        assert_eq!(line["result"], "ok");
        assert_eq!(line["exit"], 0);
        assert_eq!(line["reason"], Value::Null);
    }

    /// Asserts that `ran` ran no runner command and captured only `/usr/bin/`
    /// tools.
    fn assert_captured_only(ran: &Ran) {
        assert_eq!(ran.argvs, Vec::<Vec<String>>::new());
        for argv in &ran.captured {
            assert!(argv[0].starts_with("/usr/bin/"), "{argv:?}");
        }
    }

    #[test]
    fn lists_every_snapper_config_in_sorted_order() {
        let mut system = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
        system.configs = Ok(vec!["root", "-x", "home"]);
        let ran = run(&system);

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        assert_eq!(
            ran.captured,
            [snapper_list_argv("home"), snapper_list_argv("root")]
        );
        assert_captured_only(&ran);
        assert!(ran.stdout.ends_with('\n'), "{:?}", ran.stdout);
        assert_eq!(ran.stdout.matches('\n').count(), 1, "{:?}", ran.stdout);
        let document: Value = serde_json::from_str(&ran.stdout).unwrap();
        assert_eq!(
            document,
            json!({
                "source": "snapper",
                "configs": [
                    {
                        "config": "home",
                        "listing": {"state": "listed", "output": HOME_CSV},
                        "subvolume": "/home",
                    },
                    {
                        "config": "root",
                        "listing": {"state": "listed", "output": ROOT_CSV},
                        "subvolume": "/",
                    },
                ],
                "protected": {"state": "known", "running": [], "default": null},
            })
        );
        assert_eq!(
            ran.stderr,
            format!(
                "leteo-helper: $ {}\nleteo-helper: $ {}\n",
                snapper_list_argv("home").join(" "),
                snapper_list_argv("root").join(" ")
            )
        );
    }

    #[test]
    fn a_config_whose_subvolume_cannot_be_read_still_lists_with_none() {
        let cases = [
            (None, "unreadable"),
            (Some("FSTYPE=\"btrfs\"\n"), "no SUBVOLUME line"),
            (Some("SUBVOLUME=/home\n"), "unquoted"),
            (Some("SUBVOLUME=\"home\"\n"), "relative"),
        ];
        for (home, case) in cases {
            let mut system = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
            match home {
                Some(text) => system.config_files.insert("home", text),
                None => system.config_files.remove("home"),
            };
            let ran = run(&system);

            assert_eq!(ran.exit, Exit::Ok, "{case}: {}", ran.stderr);
            assert_eq!(
                ran.captured,
                [snapper_list_argv("home"), snapper_list_argv("root")],
                "{case}"
            );
            let listing: SnapshotListing = serde_json::from_str(&ran.stdout).unwrap();
            let SnapshotListing::Snapper { configs, .. } = listing else {
                panic!("{case}: {listing:?}");
            };
            let subvolumes: Vec<_> = configs.iter().map(|c| c.subvolume.as_deref()).collect();
            assert_eq!(subvolumes, [None, Some("/")], "{case}");
            assert_eq!(
                configs[0].listing,
                Listing::Listed {
                    output: HOME_CSV.to_owned()
                },
                "{case}"
            );
        }
    }

    #[test]
    fn a_config_whose_listing_exits_non_zero_is_failed_and_the_run_is_ok() {
        let refused = Ok(Captured {
            status: Some(1),
            stdout: String::new(),
            stderr: format!("Unknown config.\n{}", "x".repeat(4096)),
        });
        let ran = run(&snapper_system(refused, listed(ROOT_CSV)));

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        let listing: SnapshotListing = serde_json::from_str(&ran.stdout).unwrap();
        let SnapshotListing::Snapper { configs, .. } = listing else {
            panic!("{listing:?}");
        };
        assert_eq!(configs.len(), 2);
        let Listing::Failed { status, stderr } = &configs[0].listing else {
            panic!("{configs:?}");
        };
        assert_eq!(configs[0].config, "home");
        assert_eq!(*status, Some(1));
        assert!(stderr.starts_with("Unknown config.\n"), "{stderr}");
        assert!(stderr.len() <= crate::audit::AUDIT_FIELD_MAX_BYTES);
        assert_eq!(
            configs[1].listing,
            Listing::Listed {
                output: ROOT_CSV.to_owned()
            }
        );

        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["statuses"], json!([1, 0]));
        assert_eq!(lines[0]["result"], "ok");
    }

    #[test]
    fn the_snapper_listing_names_the_running_and_default_snapshots() {
        let mut system = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
        system.fsroot = Ok("/@/.snapshots/42/snapshot\n");
        system.default_subvolume =
            Ok("ID 268 gen 1017 top level 257 path @/.snapshots/7/snapshot\n");
        let ran = run(&system);

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        assert_eq!(
            ran.captured,
            [snapper_list_argv("home"), snapper_list_argv("root")]
        );
        let document: Value = serde_json::from_str(&ran.stdout).unwrap();
        assert_eq!(
            document["protected"],
            json!({"state": "known", "running": [42], "default": 7})
        );
    }

    #[test]
    fn a_protected_probe_that_fails_or_does_not_parse_is_unknown_and_the_run_is_ok() {
        let mut fsroot_failed = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
        fsroot_failed.fsroot = Err(io::ErrorKind::NotFound);
        let mut fsroot_empty = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
        fsroot_empty.fsroot = Ok("");
        let mut default_failed = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
        default_failed.default_subvolume = Err(io::ErrorKind::PermissionDenied);
        let mut not_btrfs = snapper_system(listed(HOME_CSV), listed(ROOT_CSV));
        not_btrfs.default_subvolume = Ok("ERROR: not a btrfs filesystem: /\n");
        let cases = [
            (fsroot_failed, "findmnt"),
            (fsroot_empty, "findmnt"),
            (default_failed, "btrfs"),
            (not_btrfs, "btrfs"),
        ];
        for (system, tool) in cases {
            let ran = run(&system);

            assert_eq!(ran.exit, Exit::Ok, "{tool}: {}", ran.stderr);
            let listing: SnapshotListing = serde_json::from_str(&ran.stdout).unwrap();
            let SnapshotListing::Snapper { configs, protected } = listing else {
                panic!("{listing:?}");
            };
            assert_eq!(configs.len(), 2, "{tool}");
            let ProtectedSnapshots::Unknown { reason } = protected else {
                panic!("{tool}: {protected:?}");
            };
            assert!(reason.contains(tool), "{tool}: {reason}");
            assert!(reason.len() <= crate::audit::AUDIT_FIELD_MAX_BYTES);

            let lines = ran.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0]["result"], "ok", "{tool}");
            assert_eq!(lines[0]["reason"], Value::Null, "{tool}");
        }
    }

    #[test]
    fn writes_one_audit_line_with_the_captured_argvs() {
        let ran = run(&snapper_system(listed(HOME_CSV), listed(ROOT_CSV)));
        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);

        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        let keys: BTreeSet<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(AUDIT_KEYS));
        assert_eq!(line["op"], "snapshot-list");
        assert_eq!(line["args"], json!({}));
        assert_eq!(line["argv"], json!(ran.captured));
        assert_eq!(
            line["argv"],
            json!([snapper_list_argv("home"), snapper_list_argv("root")])
        );
        assert_eq!(line["statuses"], json!([0, 0]));
        assert_eq!(line["result"], "ok");
        assert_eq!(line["exit"], 0);
        assert_eq!(line["reason"], Value::Null);
    }

    #[test]
    fn no_snapper_or_no_config_lists_each_btrfs_filesystem_once() {
        let mut absent = btrfs_system(listed(FINDMNT_BTRFS));
        absent.snapper_installed = false;
        let mut no_config = btrfs_system(listed(FINDMNT_BTRFS));
        no_config.configs = Ok(vec!["-x"]);
        for system in [absent, no_config] {
            let ran = run(&system);

            assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
            assert_eq!(
                ran.captured,
                [
                    btrfs_mounts_argv(),
                    btrfs_snapshot_list_argv("/"),
                    btrfs_snapshot_list_argv("/mnt/pool"),
                ]
            );
            assert_captured_only(&ran);
            assert_eq!(ran.stdout.matches('\n').count(), 1, "{:?}", ran.stdout);
            let document: Value = serde_json::from_str(&ran.stdout).unwrap();
            assert_eq!(
                document,
                json!({
                    "source": "btrfs",
                    "filesystems": [
                        {
                            "mount": "/",
                            "uuid": ROOT_UUID,
                            "listing": {"state": "listed", "output": ROOT_SUBVOLUMES},
                        },
                        {
                            "mount": "/mnt/pool",
                            "uuid": POOL_UUID,
                            "listing": {"state": "failed", "status": 1, "stderr": "ERROR\n"},
                        },
                    ],
                })
            );
        }
    }

    #[test]
    fn the_btrfs_fallback_writes_one_audit_line_with_the_findmnt_argv_first() {
        let mut system = btrfs_system(listed(FINDMNT_BTRFS));
        system.snapper_installed = false;
        let ran = run(&system);
        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);

        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        let keys: BTreeSet<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(AUDIT_KEYS));
        assert_eq!(line["op"], "snapshot-list");
        assert_eq!(line["args"], json!({}));
        assert_eq!(line["argv"], json!(ran.captured));
        assert_eq!(line["argv"][0], json!(btrfs_mounts_argv()));
        assert_eq!(line["statuses"], json!([0, 0, 1]));
        assert_eq!(line["result"], "ok");
        assert_eq!(line["exit"], 0);
        assert_eq!(line["reason"], Value::Null);
    }

    #[test]
    fn no_btrfs_mount_gives_an_empty_btrfs_listing() {
        let ext4 = "TARGET=\"/\" SOURCE=\"/dev/sda2\" FSTYPE=\"ext4\" FSROOT=\"/\" \
                    OPTIONS=\"rw\" UUID=\"u\" SIZE=\"1\" USED=\"0\" AVAIL=\"1\"\n";
        // findmnt exits 1 and prints nothing when no filesystem matches.
        let cases = [
            (exited(Some(1), "", ""), json!([1])),
            (listed(ext4), json!([0])),
        ];
        for (findmnt, statuses) in cases {
            let mut system = btrfs_system(findmnt);
            system.snapper_installed = false;
            let ran = run(&system);

            assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
            assert_eq!(ran.captured, [btrfs_mounts_argv()]);
            assert_eq!(ran.stdout, "{\"source\":\"btrfs\",\"filesystems\":[]}\n");
            let lines = ran.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0]["result"], "ok");
            assert_eq!(lines[0]["statuses"], statuses);
        }
    }

    #[test]
    fn a_findmnt_that_fails_or_does_not_parse_is_a_probe_failure_with_no_document() {
        let cases = [
            (
                exited(Some(1), "", "findmnt: oops\n"),
                "findmnt exited with status 1: findmnt: oops",
            ),
            (exited(Some(2), "", ""), "findmnt exited with status 2"),
            (
                exited(Some(1), FINDMNT_BTRFS, ""),
                "findmnt exited with status 1",
            ),
            (
                listed("TARGET=\"/\"\n"),
                "could not read the output of findmnt line 1: ",
            ),
        ];
        for (findmnt, expected) in cases {
            let mut system = btrfs_system(findmnt);
            system.snapper_installed = false;
            let ran = run(&system);

            assert_eq!(ran.exit, Exit::ProbeFailed, "{}", ran.stderr);
            assert_eq!(ran.stdout, "");
            assert_eq!(ran.captured, [btrfs_mounts_argv()]);
            assert_captured_only(&ran);
            let lines = ran.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0]["result"], "refused");
            assert_eq!(lines[0]["exit"], 6);
            assert_eq!(lines[0]["argv"], json!([btrfs_mounts_argv()]));
            let reason = lines[0]["reason"].as_str().unwrap();
            assert!(reason.starts_with(expected), "{reason}");
        }
    }

    #[test]
    fn a_findmnt_that_cannot_start_is_tool_missing() {
        let mut system = btrfs_system(Err(CaptureFailure::Spawn(io::ErrorKind::NotFound)));
        system.snapper_installed = false;
        let ran = run(&system);

        assert_eq!(ran.exit, Exit::ToolMissing);
        assert_eq!(ran.stdout, "");
        let lines = ran.lines();
        assert_eq!(lines[0]["result"], "failed");
        assert_eq!(lines[0]["statuses"], json!([]));
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(reason.starts_with("could not run findmnt: "), "{reason}");
    }

    #[test]
    fn picks_one_absolute_btrfs_mount_per_filesystem() {
        let row = |target: &str, source: &str, fs_type: &str, fsroot: &str, uuid: &str| MountRow {
            target: target.to_owned(),
            source: source.to_owned(),
            fs_type: fs_type.to_owned(),
            fsroot: fsroot.to_owned(),
            options: Vec::new(),
            uuid: uuid.to_owned(),
            size: None,
            used: None,
            avail: None,
        };
        let mount = |target: &str, uuid: &str| BtrfsMount {
            target: target.to_owned(),
            uuid: uuid.to_owned(),
        };
        let rows = vec![
            row("/b", "/dev/a", "btrfs", "/@b", "A"),
            row("/a", "/dev/a", "btrfs", "/@a", "A"),
            row("/data/x", "/dev/b", "btrfs", "/@x", ""),
            row("/data", "/dev/b", "btrfs", "/@d", ""),
            row("/z", "/dev/c", "btrfs", "/@z", ""),
            row("/zz/top", "/dev/c", "btrfs", "/", ""),
            row("relative", "/dev/d", "btrfs", "/", "D"),
            row("/ext", "/dev/e", "ext4", "/", "E"),
        ];
        assert_eq!(
            pick_mounts(rows),
            [mount("/a", "A"), mount("/data", ""), mount("/zz/top", "")]
        );
    }

    #[test]
    fn an_unreadable_configs_directory_is_a_probe_failure_with_no_document() {
        let mut system = FakeSystem::safe();
        system.configs = Err(io::ErrorKind::PermissionDenied);
        let ran = run(&system);

        assert_eq!(ran.exit, Exit::ProbeFailed);
        assert_eq!(ran.stdout, "");
        assert_eq!(ran.captured, Vec::<Vec<String>>::new());
        assert_captured_only(&ran);
        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["result"], "refused");
        assert_eq!(lines[0]["exit"], 6);
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(
            reason.starts_with("could not read the snapper configs directory: "),
            "{reason}"
        );
        assert!(ran.stderr.ends_with(&format!("leteo-helper: {reason}\n")));
    }

    #[test]
    fn a_listing_that_cannot_start_is_tool_missing_with_no_document() {
        let ran = run(&snapper_system(
            listed(HOME_CSV),
            Err(CaptureFailure::Spawn(io::ErrorKind::NotFound)),
        ));

        assert_eq!(ran.exit, Exit::ToolMissing);
        assert_eq!(ran.stdout, "");
        assert_captured_only(&ran);
        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["result"], "failed");
        assert_eq!(lines[0]["exit"], 7);
        assert_eq!(
            lines[0]["argv"],
            json!([snapper_list_argv("home"), snapper_list_argv("root")])
        );
        assert_eq!(lines[0]["statuses"], json!([0]));
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(reason.starts_with("could not run snapper: "), "{reason}");
    }

    #[test]
    fn a_listing_that_times_out_or_is_not_utf8_fails_with_no_document() {
        for failure in [CaptureFailure::TimedOut, CaptureFailure::NotUtf8] {
            let ran = run(&snapper_system(Err(failure), listed(ROOT_CSV)));
            assert_eq!(ran.exit, Exit::OpFailed, "{failure:?}");
            assert_eq!(ran.stdout, "", "{failure:?}");
            assert_eq!(ran.captured, [snapper_list_argv("home")], "{failure:?}");
            let lines = ran.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0]["result"], "failed", "{failure:?}");
            assert_eq!(lines[0]["exit"], 1, "{failure:?}");
            assert_eq!(lines[0]["statuses"], json!([null]), "{failure:?}");
        }
    }

    #[test]
    fn quotas_on_reads_the_qgroups_then_the_snapshots_of_each_filesystem() {
        let mut system = btrfs_system(listed(FINDMNT_BTRFS));
        system
            .captures
            .insert(qgroup_show_argv("/"), listed(QGROUPS));
        system.captures.insert(
            qgroup_show_argv("/mnt/pool"),
            exited(
                Some(0),
                QGROUPS,
                "WARNING: qgroup data inconsistent, rescan recommended\n",
            ),
        );
        system
            .captures
            .insert(btrfs_snapshot_list_argv("/mnt/pool"), listed(""));
        let ran = run_qgroup_show(&system);

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        assert_eq!(
            ran.captured,
            [
                btrfs_mounts_argv(),
                qgroup_show_argv("/"),
                btrfs_snapshot_list_argv("/"),
                qgroup_show_argv("/mnt/pool"),
                btrfs_snapshot_list_argv("/mnt/pool"),
            ]
        );
        assert_captured_only(&ran);
        assert!(ran.stdout.ends_with('\n'), "{:?}", ran.stdout);
        assert_eq!(ran.stdout.matches('\n').count(), 1, "{:?}", ran.stdout);
        let document: Value = serde_json::from_str(&ran.stdout).unwrap();
        assert_eq!(
            document,
            json!({
                "filesystems": [
                    {
                        "mount": "/",
                        "uuid": ROOT_UUID,
                        "quotas": {
                            "state": "on",
                            "qgroups": QGROUPS,
                            "subvolumes": ROOT_SUBVOLUMES,
                            "inconsistent": false,
                        },
                    },
                    {
                        "mount": "/mnt/pool",
                        "uuid": POOL_UUID,
                        "quotas": {
                            "state": "on",
                            "qgroups": QGROUPS,
                            "subvolumes": "",
                            "inconsistent": true,
                        },
                    },
                ],
            })
        );
        assert_qgroup_audit(&ran, json!([0, 0, 0, 0, 0]));
    }

    #[test]
    fn quotas_off_is_a_result_and_lists_no_subvolumes() {
        let ran = run_qgroup_show(&qgroup_system(exited(Some(1), "", QUOTAS_OFF)));

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        assert_eq!(ran.captured, [btrfs_mounts_argv(), qgroup_show_argv("/")]);
        assert!(
            !ran.captured.contains(&btrfs_snapshot_list_argv("/")),
            "{:?}",
            ran.captured
        );
        assert_captured_only(&ran);
        assert!(
            ran.stdout.contains(r#""quotas":{"state":"off"}"#),
            "{}",
            ran.stdout
        );
        let reading: QgroupReading = serde_json::from_str(&ran.stdout).unwrap();
        assert_eq!(
            reading,
            QgroupReading {
                filesystems: vec![FilesystemQgroups {
                    mount: "/".to_owned(),
                    uuid: ROOT_UUID.to_owned(),
                    quotas: Quotas::Off,
                }],
            }
        );
        assert_qgroup_audit(&ran, json!([0, 1]));
    }

    #[test]
    fn a_qgroup_show_that_fails_otherwise_is_failed_not_off() {
        let long = format!("ERROR: cannot access '/': {}\n", "x".repeat(4096));
        let cases = [
            (
                Some(1),
                "ERROR: cannot access '/': No such file or directory\n",
            ),
            (Some(2), QUOTAS_OFF),
            (None, ""),
            (Some(1), long.as_str()),
        ];
        for (status, stderr) in cases {
            let ran = run_qgroup_show(&qgroup_system(exited(status, "", stderr)));

            assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
            assert_eq!(ran.captured, [btrfs_mounts_argv(), qgroup_show_argv("/")]);
            let reading: QgroupReading = serde_json::from_str(&ran.stdout).unwrap();
            assert_eq!(
                reading.filesystems[0].quotas,
                Quotas::Failed {
                    capture: QuotaCapture::Qgroups,
                    status,
                    stderr: bounded(stderr),
                },
                "{status:?}"
            );
            assert!(bounded(stderr).len() <= crate::audit::AUDIT_FIELD_MAX_BYTES);
            assert!(
                ran.stdout.contains(r#""quotas":{"state":"failed","#),
                "{}",
                ran.stdout
            );
            assert_eq!(ran.lines()[0]["result"], "ok");
        }
    }

    #[test]
    fn a_subvolume_list_that_exits_non_zero_is_failed() {
        let mut system = qgroup_system(listed(QGROUPS));
        system.captures.insert(
            btrfs_snapshot_list_argv("/"),
            exited(Some(1), "", "ERROR: can't perform the search\n"),
        );
        let ran = run_qgroup_show(&system);

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        let reading: QgroupReading = serde_json::from_str(&ran.stdout).unwrap();
        assert_eq!(
            reading.filesystems[0].quotas,
            Quotas::Failed {
                capture: QuotaCapture::Subvolumes,
                status: Some(1),
                stderr: "ERROR: can't perform the search\n".to_owned(),
            }
        );
        assert!(
            ran.stdout.contains(r#""capture":"subvolumes""#),
            "{}",
            ran.stdout
        );
        assert_qgroup_audit(&ran, json!([0, 0, 1]));
    }

    #[test]
    fn no_btrfs_mount_gives_an_empty_qgroup_reading() {
        // findmnt exits 1 and prints nothing when no filesystem matches.
        let mut system = FakeSystem::safe();
        system
            .captures
            .insert(btrfs_mounts_argv(), exited(Some(1), "", ""));
        let ran = run_qgroup_show(&system);

        assert_eq!(ran.exit, Exit::Ok, "{}", ran.stderr);
        assert_eq!(ran.captured, [btrfs_mounts_argv()]);
        assert_eq!(ran.stdout, "{\"filesystems\":[]}\n");
        assert_qgroup_audit(&ran, json!([1]));
    }

    #[test]
    fn a_qgroup_show_whose_discovery_or_capture_fails_writes_no_document() {
        let findmnt_failed = |findmnt| {
            let mut system = FakeSystem::safe();
            system.captures.insert(btrfs_mounts_argv(), findmnt);
            system
        };
        let not_started = qgroup_system(Err(CaptureFailure::Spawn(io::ErrorKind::NotFound)));
        let timed_out = qgroup_system(Err(CaptureFailure::TimedOut));
        let cases = [
            (
                findmnt_failed(exited(Some(1), "", "findmnt: oops\n")),
                Exit::ProbeFailed,
                "refused",
                6,
            ),
            (
                findmnt_failed(exited(Some(2), "", "")),
                Exit::ProbeFailed,
                "refused",
                6,
            ),
            (
                findmnt_failed(exited(Some(1), FINDMNT_BTRFS, "")),
                Exit::ProbeFailed,
                "refused",
                6,
            ),
            (not_started, Exit::ToolMissing, "failed", 7),
            (timed_out, Exit::OpFailed, "failed", 1),
        ];
        for (system, exit, result, code) in cases {
            let ran = run_qgroup_show(&system);

            assert_eq!(ran.exit, exit, "{}", ran.stderr);
            assert_eq!(ran.stdout, "");
            assert_captured_only(&ran);
            let lines = ran.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0]["op"], "qgroup-show");
            assert_eq!(lines[0]["result"], result);
            assert_eq!(lines[0]["exit"], code);
            assert_eq!(lines[0]["argv"], json!(ran.captured));
        }
    }

    #[test]
    fn an_action_op_captures_nothing_and_fails_closed() {
        let system = FakeSystem::safe();
        let mut stderr = Vec::new();
        let query = super::run(&PrivilegedOp::CoredumpClean, &system, &mut stderr);

        assert_eq!(query.execution.exit, Exit::OpFailed);
        assert_eq!(query.argvs, Vec::<Vec<String>>::new());
        assert_eq!(query.execution.statuses, Vec::<Option<i32>>::new());
        assert_eq!(query.document, "");
        assert_eq!(system.captured(), Vec::<Vec<String>>::new());
        assert_eq!(stderr, b"");
    }
}
