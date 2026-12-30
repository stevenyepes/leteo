//! The Run adapter on Scans stored by hand. Fixtures live under the temp
//! dir and are never deleted; `home` is always a fixture subdirectory,
//! never the real `$HOME`.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use leteo_core::detectors::python_pycache;
use leteo_core::domain::{
    gate_launch, Category, CategoryResult, CleanMethod, ConfigListing, FilesystemListing, GapCause,
    GapCauseKind, GateDecision, GateSkipReason, Item, Listing, MovePath, MoveRequest, MoveStage,
    NotRunReason, OutputStream, PinIndex, PlanError, PreflightResult, PrivilegedOp, Protected,
    ProtectedSnapshots, QgroupReading, QuotaState, Reconciliation, Safety, ScanItem, ScanReport,
    ScanResult, SelectionError, SnapperConfig, SnapshotListing, SnapshotsOutcome, SnapshotsView,
    Staleness, StepId, StepOutcome, StepResult, UnsafePath, Volume, VolumeMount,
    MIN_JOURNAL_SIZE_BYTES, MOVE_HEADROOM_BYTES, VFAT_MAX_FILE_BYTES,
};

use super::exec::{execute, run_move, step_command, StopHandle, LINE_BYTES, STEP_LINE_LIMIT};
use super::gate::helper_installed_in;
use super::open_files;
use super::preflight::{
    in_use, preflight_step, read_mountinfo, same_device, target_avail, MountPoints, OnDevice,
    MOUNTINFO,
};
use super::*;
use crate::adapters::run_history;
use crate::adapters::scan::{item_devs, LastScan, ScanError};
use crate::adapters::snapshots::{list_snapshots_for, list_snapshots_with, listing_gate};

/// A new, empty directory under the temp dir.
fn fixture() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("leteo-run-{}-{nanos}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A build-output Item at `path` that removes its own tree.
fn item(path: &Path, size_bytes: u64) -> Item {
    Item {
        path: path.to_path_buf(),
        category: Category::BuildArtifacts,
        safety: Safety::Regenerates,
        clean: CleanMethod::RemoveTree {
            path: path.to_path_buf(),
        },
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        detector: "test",
        label: "Test",
        recurrence_tip: None,
        note: None,
        owner: None,
        project: None,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    }
}

fn scan_item(item: Item) -> ScanItem {
    let command = item.clean.display();
    ScanItem {
        item,
        preselected: false,
        protected: false,
        size_complete: true,
        read_only_dirs: false,
        command,
    }
}

fn category(id: &'static str, items: Vec<Item>) -> CategoryResult {
    let items: Vec<ScanItem> = items.into_iter().map(scan_item).collect();
    let total_bytes = items.iter().map(|i| i.item.size_bytes).sum();
    CategoryResult {
        id,
        category: Category::BuildArtifacts,
        label: "Test",
        items,
        readings: Vec::new(),
        total_bytes,
        error: None,
        denied: None,
    }
}

/// A Volume mounted at each of `targets`.
fn volume(targets: &[&Path]) -> Volume {
    Volume {
        uuid: "0f1e2d3c-test".into(),
        fs_type: "ext4".into(),
        encrypted: false,
        size_bytes: 1 << 40,
        used_bytes: 1 << 39,
        avail_bytes: 1 << 39,
        mounts: targets
            .iter()
            .map(|target| VolumeMount {
                target: target.display().to_string(),
                fsroot: "/".into(),
                subvolume: None,
                options: vec!["rw".into()],
            })
            .collect(),
        contains_home: true,
    }
}

/// A completed Scan of `root`, with `root/home` as home and `root` as its
/// one walk root, mount and skipped path besides `/`. Each Item's device is
/// read from its path as it is now, as [`LastScan::new`] reads it.
fn last_scan(root: &Path, categories: Vec<CategoryResult>) -> LastScan {
    let volume = volume(&[root]);
    let item_devs = item_devs(categories.iter().flat_map(|c| &c.items));
    LastScan {
        report: ScanReport {
            volume: volume.clone(),
            categories,
            denied: Vec::new(),
            unclaimed_bytes: 0,
            duration_ms: 0,
            scanned_at: 0,
            snapper_configured: false,
            pins: PinIndex::default(),
        },
        volume,
        roots: vec![root.to_path_buf()],
        skip: BTreeSet::from([PathBuf::from("/"), root.to_path_buf()]),
        home: root.join("home"),
        item_devs,
        walked: true,
    }
}

#[test]
fn scan_result_lists_the_items_in_report_order_with_every_known_mount_point() {
    let root = fixture();
    let home = root.join("home");
    let a = item(&home.join("a/target"), 10);
    let b = item(&home.join("b/target"), 300);
    let c = item(&home.join("c/target"), 20);
    let mut last = last_scan(
        &root,
        vec![
            category("first", vec![a.clone(), b.clone()]),
            category("empty", Vec::new()),
            category("last", vec![c.clone()]),
        ],
    );
    // Each source of mount points holds one the others do not.
    last.roots.push(root.join("walked"));
    last.skip.insert(root.join("skipped"));
    last.volume
        .mounts
        .extend(volume(&[&root.join("mounted")]).mounts);

    let mut mount_points = vec![
        PathBuf::from("/"),
        root.clone(),
        root.join("walked"),
        root.join("skipped"),
        root.join("mounted"),
    ];
    mount_points.sort();
    assert_eq!(
        last.scan_result(),
        ScanResult::new(home, mount_points, vec![a, b, c]),
    );
}

#[test]
fn plan_for_selection_with_no_stored_scan_is_refused() {
    let root = fixture();
    let session = ScanSession::default();
    let selection = [root.join("home/a/target")];
    assert!(matches!(
        plan_for_selection(&session, &selection, &[]),
        Err(RunError::NoScan),
    ));
}

#[test]
fn plan_for_selection_refuses_a_path_the_stored_scan_has_no_item_at() {
    let root = fixture();
    let known = root.join("home/a/target");
    let unknown = root.join("home/b/target");
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&known, 10)])],
    ));
    match plan_for_selection(&session, std::slice::from_ref(&unknown), &[]) {
        Err(RunError::Selection(SelectionError::UnknownPath(path))) => assert_eq!(path, unknown),
        other => panic!("expected an unknown path, got {other:?}"),
    }
}

#[test]
fn plan_for_selection_refuses_an_empty_selection_as_the_plan_does() {
    let root = fixture();
    let session = ScanSession::default();
    let known = root.join("home/a/target");
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&known, 10)])],
    ));
    assert!(matches!(
        plan_for_selection(&session, &[], &[]),
        Err(RunError::Plan(PlanError::EmptySelection)),
    ));
}

#[test]
fn plan_for_selection_plans_the_selected_item_from_the_stored_scan() {
    let root = fixture();
    let selected = root.join("home/a/target");
    let other = root.join("home/b/target");
    fs::create_dir_all(&selected).unwrap();
    fs::create_dir_all(&other).unwrap();
    let last = last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&other, 20), item(&selected, 10)],
        )],
    );
    let session = ScanSession::default();
    session.store(last.clone());

    let (scan, plan) = plan_for_selection(&session, std::slice::from_ref(&selected), &[]).unwrap();

    assert_eq!(scan, last.scan_result());
    let covered: Vec<&Path> = plan
        .steps()
        .iter()
        .flat_map(|step| step.item_paths())
        .map(PathBuf::as_path)
        .collect();
    assert_eq!(covered, [selected.as_path()]);
    // Planning reads the stored Scan only: nothing on disk changes.
    assert!(selected.is_dir());
    assert!(other.is_dir());
}

/// The fingerprint of the Plan for `selection` in `session`'s stored Scan:
/// the one the user reviewed.
fn reviewed(session: &ScanSession, selection: &[PathBuf]) -> Fingerprint {
    plan_for_selection(session, selection, &[])
        .unwrap()
        .1
        .fingerprint()
}

/// The one preflight result of the one-Step Plan for `selection`.
fn preflight_one(session: &ScanSession, selection: &[PathBuf]) -> PreflightResult {
    preflight_one_protecting(session, selection, &[])
}

/// The one preflight result of the one-Step Plan for `selection`, with
/// `protected_paths` the user's protected paths.
fn preflight_one_protecting(
    session: &ScanSession,
    selection: &[PathBuf],
    protected_paths: &[PathBuf],
) -> PreflightResult {
    let fingerprint = reviewed(session, selection);
    let results =
        preflight_selection(session, selection, &[], fingerprint, protected_paths).unwrap();
    let [only] = results.as_slice() else {
        panic!("expected one Step, got {results:?}");
    };
    only.result.clone()
}

#[test]
fn preflight_passes_a_directory_that_is_still_there() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::Ok
    );
    assert!(path.is_dir());
}

#[test]
fn preflight_rejects_a_path_that_became_a_symlink_after_the_scan() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let fingerprint = reviewed(&session, std::slice::from_ref(&path));

    // After the review, the directory is swapped for a link to another tree.
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("keep"), b"keep").unwrap();
    fs::remove_dir(&path).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();

    let results =
        preflight_selection(&session, std::slice::from_ref(&path), &[], fingerprint, &[]).unwrap();
    assert_eq!(
        results.iter().map(|r| r.result.clone()).collect::<Vec<_>>(),
        [PreflightResult::Symlink { path: path.clone() }],
    );
    assert!(fs::symlink_metadata(&path)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(elsewhere.join("keep")).unwrap(), b"keep");
}

/// The one preflight result of the Plan for the one Item at a directory
/// whose recorded device `record` rewrites after the Scan stored it.
fn preflight_with_recorded_dev(
    record: impl FnOnce(&mut BTreeMap<PathBuf, u64>, &Path),
) -> (PathBuf, PreflightResult) {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    let mut last = last_scan(&root, vec![category("test", vec![item(&path, 10)])]);
    record(&mut last.item_devs, &path);
    let session = ScanSession::default();
    session.store(last);

    let result = preflight_one(&session, std::slice::from_ref(&path));
    assert!(path.is_dir());
    (path, result)
}

#[test]
fn preflight_rejects_a_path_on_another_device_than_the_scan_recorded() {
    let now = fs::symlink_metadata(fixture()).unwrap().dev();
    let recorded = now.wrapping_add(1);
    let (path, result) = preflight_with_recorded_dev(|devs, path| {
        devs.insert(path.to_path_buf(), recorded);
    });

    assert_eq!(
        result,
        PreflightResult::DeviceChanged {
            path,
            recorded,
            now,
        },
    );
}

#[test]
fn preflight_rejects_a_path_whose_device_the_scan_did_not_record() {
    let (path, result) = preflight_with_recorded_dev(|devs, path| {
        assert!(devs.remove(path).is_some());
    });

    assert_eq!(result, PreflightResult::DeviceUnknown { path });
}

#[test]
fn preflight_rejects_a_path_under_dot_ssh() {
    let root = fixture();
    let home = root.join("home");
    let path = home.join(".ssh/target");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("id_ed25519"), b"key").unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::Protected {
            path: path.clone(),
            resolved: fs::canonicalize(&path).unwrap(),
            protected: Protected::Floor {
                floor: home.join(".ssh"),
            },
        },
    );
    assert_eq!(fs::read(path.join("id_ed25519")).unwrap(), b"key");
}

#[test]
fn preflight_rejects_a_path_that_resolves_under_dot_ssh_through_a_symlinked_ancestor() {
    let root = fixture();
    let home = root.join("home");
    let keys = home.join(".ssh/keys");
    fs::create_dir_all(&keys).unwrap();
    // `<home>/link` is a symlink to `<home>/.ssh`, so the Item's last
    // component is a real directory but it resolves under the floor.
    std::os::unix::fs::symlink(home.join(".ssh"), home.join("link")).unwrap();
    let path = home.join("link/keys");
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));

    match preflight_one(&session, std::slice::from_ref(&path)) {
        PreflightResult::Protected {
            path: named,
            resolved,
            protected: Protected::Floor { .. },
        } => {
            assert_eq!(named, path);
            assert_eq!(resolved, fs::canonicalize(&keys).unwrap());
        }
        other => panic!("expected a protected path, got {other:?}"),
    }
    assert!(keys.is_dir());
}

/// A stored Scan of `root` with one Item at `root/proj/target`, after which
/// `root/proj` is swapped for a symlink to `root/other`, which holds a
/// `target` of its own. Returns the Item path and the tree it now reaches.
fn scan_then_swap_an_ancestor_for_a_symlink(root: &Path) -> (ScanSession, PathBuf, PathBuf) {
    let path = root.join("proj/target");
    let other = root.join("other/target");
    tree(&path);
    tree(&other);
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    fs::remove_dir_all(root.join("proj")).unwrap();
    std::os::unix::fs::symlink(root.join("other"), root.join("proj")).unwrap();
    (session, path, other)
}

#[test]
fn preflight_rejects_a_path_that_resolves_elsewhere_through_a_symlinked_ancestor() {
    let root = fixture();
    let (session, path, other) = scan_then_swap_an_ancestor_for_a_symlink(&root);

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::ResolvesElsewhere {
            path,
            resolved: other.clone(),
        },
    );
    assert_eq!(fs::read(other.join("keep")).unwrap(), b"keep");
}

#[test]
fn preflight_passes_a_path_under_a_home_that_is_itself_a_symlink() {
    let root = fixture();
    // Home as named is `<root>/home`, a symlink to a real directory.
    let real_home = root.join("real-home");
    fs::create_dir_all(&real_home).unwrap();
    std::os::unix::fs::symlink(&real_home, root.join("home")).unwrap();
    let path = root.join("home/a/target");
    tree(&path);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::Ok
    );
    assert!(real_home.join("a/target/keep").is_file());
}

#[test]
fn preflight_reports_a_path_that_is_gone_as_missing() {
    let root = fixture();
    let path = root.join("home/a/target");
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::Missing { path },
    );
}

/// A coredump-clean Gate at `path`.
fn gate_item(path: &Path, size_bytes: u64) -> Item {
    Item {
        clean: CleanMethod::Privileged {
            op: PrivilegedOp::CoredumpClean,
        },
        ..item(path, size_bytes)
    }
}

#[test]
fn preflight_asks_polkit_or_needs_the_package_for_a_gate_and_checks_the_others() {
    let root = fixture();
    let tree = root.join("home/a/target");
    fs::create_dir_all(&tree).unwrap();
    let gone = root.join("home/b/target");
    let dumps = root.join("coredump");
    fs::create_dir_all(&dumps).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&tree, 10), item(&gone, 5), gate_item(&dumps, 20)],
        )],
    ));
    let selection = [tree.clone(), gone.clone(), dumps.clone()];
    let (_, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
    assert_eq!(
        plan.steps().iter().filter(|step| step.needs_root()).count(),
        1
    );

    for (installed, gate) in [
        (true, PreflightResult::GateAsksPolkit),
        (false, PreflightResult::GateNeedsPackage),
    ] {
        let mut probes = 0;
        let results = preflight_selection_reading(
            &session,
            &selection,
            &[],
            plan.fingerprint(),
            &[],
            &mut read_mountinfo,
            &mut || {
                probes += 1;
                installed
            },
        )
        .unwrap();

        let expected: Vec<StepPreflight> = plan
            .steps()
            .iter()
            .map(|step| StepPreflight {
                step: step.id(),
                result: match step.item_paths().first() {
                    _ if step.needs_root() => gate.clone(),
                    Some(path) if *path == gone => PreflightResult::Missing { path: gone.clone() },
                    _ => PreflightResult::Ok,
                },
            })
            .collect();
        assert_eq!(results, expected);
        assert_eq!(probes, 1, "the probe is asked for the Gate alone");
    }
    assert!(tree.is_dir());
    assert!(dumps.is_dir());
}

/// A stored Scan of `root` with a user-level Item at `root/home/a/target`,
/// which holds a `keep`, and a coredump-clean Gate at `gate`. Returns the
/// user-level Item's path and the selection of both.
fn scan_with_a_gate(root: &Path, gate: &Path) -> (ScanSession, PathBuf, [PathBuf; 2]) {
    let tree_path = root.join("home/a/target");
    tree(&tree_path);
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category(
            "test",
            vec![item(&tree_path, 10), gate_item(gate, 20)],
        )],
    ));
    let selection = [tree_path.clone(), gate.to_path_buf()];
    (session, tree_path, selection)
}

#[test]
fn a_gate_whose_item_path_is_user_protected_refuses_the_preflight_and_the_run() {
    /// Sets up `<root>/var`; returns the Gate's Item path and the user's
    /// protected entry.
    type SetUp = fn(&Path) -> (PathBuf, PathBuf);
    fn dumps_in(root: &Path) -> PathBuf {
        let dumps = root.join("var/coredump");
        fs::create_dir_all(dumps.join("kept")).unwrap();
        dumps
    }
    let cases: [(&str, SetUp); 6] = [
        ("the path is the entry", |root| {
            let dumps = dumps_in(root);
            (dumps.clone(), dumps)
        }),
        ("the path is under the entry", |root| {
            (dumps_in(root), root.join("var"))
        }),
        ("the path holds the entry", |root| {
            let dumps = dumps_in(root);
            (dumps.clone(), dumps.join("kept"))
        }),
        ("the path resolves to the entry", |root| {
            let dumps = dumps_in(root);
            std::os::unix::fs::symlink(root.join("var"), root.join("link")).unwrap();
            (root.join("link/coredump"), dumps)
        }),
        ("the entry resolves to the path", |root| {
            let dumps = dumps_in(root);
            std::os::unix::fs::symlink(root.join("var"), root.join("link")).unwrap();
            (dumps, root.join("link/coredump"))
        }),
        // Nothing to resolve, so the path is checked as named alone.
        ("the path is gone and is the entry", |root| {
            let dumps = root.join("var/coredump");
            (dumps.clone(), dumps)
        }),
    ];

    for (case, set_up) in cases {
        let root = fixture();
        let (dumps, entry) = set_up(&root);
        let (session, tree_path, selection) = scan_with_a_gate(&root, &dumps);
        let (_, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
        let gate = plan.steps().iter().find(|step| step.needs_root()).unwrap();
        let protected_paths = [entry.clone()];
        let resolved = fs::canonicalize(&dumps).unwrap_or_else(|_| dumps.clone());
        let table = live_table(&[]);

        let preflight = preflight_selection_reading(
            &session,
            &selection,
            &[],
            plan.fingerprint(),
            &protected_paths,
            &mut || Ok(table.clone()),
            &mut || true,
        )
        .unwrap();
        let expected: Vec<StepPreflight> = plan
            .steps()
            .iter()
            .map(|step| StepPreflight {
                step: step.id(),
                result: if step.needs_root() {
                    PreflightResult::Protected {
                        path: dumps.clone(),
                        resolved: resolved.clone(),
                        protected: Protected::User {
                            protected_path: entry.clone(),
                        },
                    }
                } else {
                    PreflightResult::Ok
                },
            })
            .collect();
        assert_eq!(preflight, expected, "{case}");

        let runs = RunSession::default();
        let mut events = Vec::new();
        let refused = start_reading(
            runs.begin(&session).unwrap(),
            &session,
            &selection,
            &[],
            plan.fingerprint(),
            &protected_paths,
            &mut |targets| vec![Some(df_of(100)); targets.len()],
            &mut || 0,
            &mut || Ok(table.clone()),
            &mut || true,
            &mut no_launch,
            &mut |_| Ok(()),
            no_settle(),
            &mut |event| events.push(event),
        );

        match refused {
            Err(RunError::Protected {
                step,
                path,
                resolved: to,
                protected: Protected::User { protected_path },
            }) => {
                assert_eq!(step, gate.id(), "{case}");
                assert_eq!(path, dumps, "{case}");
                assert_eq!(to, resolved, "{case}");
                assert_eq!(protected_path, entry, "{case}");
            }
            other => panic!("{case}: expected a user-protected Gate, got {other:?}"),
        }
        // No Gate waited and no Step started; `no_launch` panics if asked.
        assert!(events.is_empty(), "{case}: {events:?}");
        assert_eq!(fs::read(tree_path.join("keep")).unwrap(), b"keep", "{case}");
        // The refused Run freed both slots.
        assert!(runs.begin(&session).is_ok(), "{case}");
    }
}

#[test]
fn a_gate_whose_item_path_only_a_user_step_would_refuse_still_asks_polkit_and_runs() {
    let root = fixture();
    let home = root.join("home");
    let dumps = root.join("coredump");
    let mounted = dumps.join("mnt/mnt disk");
    fs::create_dir_all(&mounted).unwrap();
    fs::create_dir_all(home.join(".ssh")).unwrap();
    std::os::unix::fs::symlink(&dumps, root.join("link")).unwrap();
    let (session, tree_path, selection) = scan_with_a_gate(&root, &dumps);
    let (scan, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
    let fingerprint = plan.fingerprint();
    // The user protects paths beside the Gate's, none that is, is under or
    // holds it; the Gate's path holds a live mount, which refuses a
    // user-level Step.
    let protected_paths = [root.join("coredump-old"), root.join("home-old")];
    let table = live_table(&[&dumps.join("mnt")]);

    // Every refusal a user-level Step's paths can meet, none of them the
    // user's: the same paths on a Gate ask polkit.
    let ctx = PreflightContext {
        protected_paths: protected_paths.to_vec(),
        ..PreflightContext::of(&session.last_scan().unwrap(), &scan)
    };
    let gate = plan.steps().iter().find(|step| step.needs_root()).unwrap();
    let homes = homes(&ctx.home);
    let live = MountPoints::read(&ctx, &mut || Ok(table.clone()));
    let unread = MountPoints::read(&ctx, &mut || Err(std::io::Error::other("no table")));
    for (path, mounts) in [
        (dumps.clone(), &live),       // holds a mount point
        (mounted.clone(), &live),     // a mount root
        (home.clone(), &live),        // home
        (home.join(".ssh"), &live),   // a floor directory
        (root.join("gone"), &live),   // missing
        (root.join("link"), &live),   // a symlink
        (home.join("a"), &live),      // no recorded device
        (tree_path.clone(), &unread), // the mount table cannot be read
    ] {
        let gated = RunStep {
            item_paths: vec![path.clone()],
            occupied_paths: vec![path.clone()],
            removed_operands: vec![path.clone()],
            ..RunStep::of(gate, &scan)
        };
        let ungated = RunStep {
            gated: false,
            ..gated.clone()
        };
        assert_ne!(
            preflight_paths(&ungated, &ctx, &homes, mounts, &mut || true),
            PreflightResult::Ok,
            "{}",
            path.display()
        );
        assert_eq!(
            preflight_paths(&gated, &ctx, &homes, mounts, &mut || true),
            PreflightResult::GateAsksPolkit,
            "{}",
            path.display()
        );
        assert_eq!(
            preflight_paths(&gated, &ctx, &homes, mounts, &mut || false),
            PreflightResult::GateNeedsPackage,
            "{}",
            path.display()
        );
    }

    let preflight = preflight_selection_reading(
        &session,
        &selection,
        &[],
        fingerprint,
        &protected_paths,
        &mut || Ok(table.clone()),
        &mut || true,
    )
    .unwrap();
    let mut results: Vec<_> = preflight.into_iter().map(|r| r.result).collect();
    results.sort_by_key(|r| *r != PreflightResult::Ok);
    assert_eq!(
        results,
        [PreflightResult::Ok, PreflightResult::GateAsksPolkit]
    );

    let runs = RunSession::default();
    let report = start_reading(
        runs.begin(&session).unwrap(),
        &session,
        &selection,
        &[],
        fingerprint,
        &protected_paths,
        &mut |targets| vec![Some(df_of(100)); targets.len()],
        &mut || 0,
        &mut || Ok(table.clone()),
        &mut || true,
        &mut no_launch,
        &mut |_| Ok(()),
        no_settle(),
        &mut |event| {
            // Opened before it is sent, so the wait takes the answer.
            if let RunEvent::GateWaiting { step, .. } = event {
                assert!(runs.answer_gate(step, GateDecision::Skip));
            }
        },
    );

    let report = match report {
        Ok(report) => report,
        Err(e) => panic!("a Gate's path the user does not protect must not refuse the Run: {e:?}"),
    };
    assert!(outcomes(&report.steps).contains(&StepOutcome::Done));
    assert!(outcomes(&report.steps).contains(&StepOutcome::GateSkipped {
        reason: GateSkipReason::ByYou
    }));
    assert!(!tree_path.exists());
    assert!(dumps.join("mnt").is_dir());
}

#[test]
fn preflight_selection_refuses_a_fingerprint_other_than_the_plans_and_deletes_nothing() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("out"), b"out").unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let actual = reviewed(&session, std::slice::from_ref(&path));
    let other: Fingerprint = if actual.to_string() == "0000000000000000" {
        "0000000000000001"
    } else {
        "0000000000000000"
    }
    .parse()
    .unwrap();

    match preflight_selection(&session, std::slice::from_ref(&path), &[], other, &[]) {
        Err(RunError::Plan(PlanError::FingerprintMismatch {
            reviewed,
            actual: rebuilt,
        })) => {
            assert_eq!(reviewed, other);
            assert_eq!(rebuilt, actual);
        }
        other => panic!("expected a fingerprint mismatch, got {other:?}"),
    }
    assert_eq!(fs::read(path.join("out")).unwrap(), b"out");
}

/// The move of the Item at `path` into `target_dir`, as the webview asks.
fn move_to(path: &Path, target_dir: &Path) -> MovePath {
    MovePath {
        path: path.to_path_buf(),
        target_dir: target_dir.to_path_buf(),
    }
}

#[test]
fn plan_for_selection_plans_a_move_of_an_item_from_the_stored_scan() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![movable(&source, 10)])],
    ));

    let (_, plan) = plan_for_selection(&session, &[], &[move_to(&source, &target)]).unwrap();

    let [step] = plan.steps() else {
        panic!("expected one Step, got {:?}", plan.steps());
    };
    match step.kind() {
        StepKind::Move {
            source: moved,
            destination,
            ..
        } => {
            assert_eq!(moved, &source);
            assert_eq!(destination, &target.join("disk.img"));
        }
        other => panic!("expected a Move Step, got {other:?}"),
    }
    // Planning reads the stored Scan only: nothing on disk changes.
    assert_eq!(fs::read(&source).unwrap(), b"image");
    assert!(!target.exists());
}

#[test]
fn plan_for_selection_refuses_a_move_of_a_path_the_stored_scan_has_no_item_at() {
    let root = fixture();
    let source = move_source(&root);
    let unknown = root.join("home/vm/other.img");
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![movable(&source, 10)])],
    ));

    match plan_for_selection(&session, &[], &[move_to(&unknown, &root.join("disk2"))]) {
        Err(RunError::Selection(SelectionError::UnknownPath(path))) => assert_eq!(path, unknown),
        other => panic!("expected an unknown path, got {other:?}"),
    }
}

#[test]
fn a_reviewed_move_rebuilt_with_another_target_folder_is_refused_and_moves_nothing() {
    let root = fixture();
    let source = move_source(&root);
    let (target, changed) = (root.join("disk2"), root.join("disk3"));
    fs::create_dir_all(&target).unwrap();
    fs::create_dir_all(&changed).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![movable(&source, 10)])],
    ));
    let reviewed_moves = [move_to(&source, &target)];
    let fingerprint = plan_for_selection(&session, &[], &reviewed_moves)
        .unwrap()
        .1
        .fingerprint();
    let changed_moves = [move_to(&source, &changed)];
    let rebuilt = plan_for_selection(&session, &[], &changed_moves)
        .unwrap()
        .1
        .fingerprint();
    assert_ne!(rebuilt, fingerprint);
    // The reviewed moves still pass the check.
    assert!(preflight_selection(&session, &[], &reviewed_moves, fingerprint, &[]).is_ok());

    let mismatch = |refused: Result<_, RunError>| match refused {
        Err(RunError::Plan(PlanError::FingerprintMismatch { reviewed, actual })) => {
            assert_eq!(reviewed, fingerprint);
            assert_eq!(actual, rebuilt);
        }
        other => panic!("expected a fingerprint mismatch, got {other:?}"),
    };
    mismatch(preflight_selection(&session, &[], &changed_moves, fingerprint, &[]).map(|_| ()));
    let runs = RunSession::default();
    let mut events = Vec::new();
    mismatch(
        start(
            runs.begin(&session).unwrap(),
            &session,
            &[],
            &changed_moves,
            fingerprint,
            &[],
            None,
            &mut |event| events.push(event),
        )
        .map(|_| ()),
    );

    assert!(events.is_empty(), "{events:?}");
    assert_eq!(fs::read(&source).unwrap(), b"image");
    assert!(!target.join("disk.img").exists());
    assert!(!changed.join("disk.img").exists());
}

/// A `/usr/bin/sleep 30` whose working directory is `cwd`, killed and
/// reaped when dropped, so a failed assertion leaves no process behind.
struct Sleeper(Child);

impl Sleeper {
    fn in_dir(cwd: &Path) -> Self {
        let child = Command::new("/usr/bin/sleep")
            .arg("30")
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn preflight_holds_a_step_in_use_when_a_process_has_its_cwd_inside_the_item() {
    let root = fixture();
    let path = root.join("home/a/target");
    let inside = path.join("debug");
    fs::create_dir_all(&inside).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let sleeper = Sleeper::in_dir(&inside);

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::InUse {
            pid: sleeper.pid(),
            comm: "sleep".to_owned(),
            cwd: fs::canonicalize(&inside).unwrap(),
        },
    );
    assert!(inside.is_dir());
}

#[test]
fn preflight_passes_an_item_when_the_only_process_nearby_works_outside_it() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    // A sibling whose name extends the Item's: inside it is not inside the
    // Item.
    let beside = root.join("home/a/target-old");
    fs::create_dir_all(&beside).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let _sleeper = Sleeper::in_dir(&beside);

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::Ok
    );
}

#[test]
fn preflight_passes_an_item_whose_only_process_inside_works_in_a_deleted_directory() {
    let root = fixture();
    let path = root.join("home/a/target");
    let gone = path.join("gone");
    fs::create_dir_all(&gone).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let _sleeper = Sleeper::in_dir(&gone);
    // The kernel now names the process's cwd `<gone> (deleted)`: removing
    // the Item can no longer take it away.
    fs::remove_dir(&gone).unwrap();

    assert_eq!(
        preflight_one(&session, std::slice::from_ref(&path)),
        PreflightResult::Ok
    );
}

/// Adds a process `pid` named `comm` working in `cwd` to the fabricated
/// `/proc` at `proc`.
fn fake_process(proc: &Path, pid: u32, comm: &str, cwd: &Path) {
    let dir = proc.join(pid.to_string());
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(cwd, dir.join("cwd")).unwrap();
    fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
}

#[test]
fn preflight_all_checks_every_step_against_one_proc_snapshot() {
    let root = fixture();
    let paths: Vec<PathBuf> = ["a", "b", "c"]
        .iter()
        .map(|name| root.join("home").join(name).join("target"))
        .collect();
    let items = paths
        .iter()
        .map(|path| {
            fs::create_dir_all(path.join("debug")).unwrap();
            item(path, 10)
        })
        .collect();
    let session = ScanSession::default();
    session.store(last_scan(&root, vec![category("test", items)]));
    let (_, plan) = plan_for_selection(&session, &paths, &[]).unwrap();
    let (plan, steps, ctx, _) =
        reviewed_plan(&session, &paths, &[], plan.fingerprint(), &[]).unwrap();
    let [first, second, third] = plan.steps() else {
        panic!("expected three Steps, got {:?}", plan.steps());
    };
    let inside = fs::canonicalize(&second.item_paths()[0])
        .unwrap()
        .join("debug");
    let proc = root.join("proc");
    fake_process(&proc, 4242, "cargo", &inside);
    // Leteo itself, working inside Step 1's Item, never holds it.
    fake_process(&proc, ctx.own_pid, "leteo", &first.item_paths()[0]);
    // An entry that is no process, and a process whose cwd is unreadable.
    fs::create_dir_all(proc.join("self")).unwrap();
    fs::create_dir_all(proc.join("4343")).unwrap();

    let procs = ProcCwds::read_from(&proc, ctx.own_pid);
    let mounts = MountPoints::read(&ctx, &mut read_mountinfo);
    let results = preflight_all(&steps, &ctx, &mounts, &procs, &mut || true);

    assert_eq!(
        results,
        vec![
            StepPreflight {
                step: first.id(),
                result: PreflightResult::Ok,
            },
            StepPreflight {
                step: second.id(),
                result: PreflightResult::InUse {
                    pid: 4242,
                    comm: "cargo".to_owned(),
                    cwd: inside.clone(),
                },
            },
            StepPreflight {
                step: third.id(),
                result: PreflightResult::Ok,
            },
        ],
    );
    assert!(inside.is_dir());
}

/// The Step that removes the one Item at `path` in a Scan of `root`, and
/// the context its preflight would run in, but with `project_roots` and
/// `own_pid`.
fn step_and_context(
    root: &Path,
    path: &Path,
    project_roots: Vec<PathBuf>,
    own_pid: u32,
) -> (RunStep, PreflightContext) {
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category("test", vec![item(path, 10)])],
    ));
    let (scan, plan) = plan_for_selection(&session, &[path.to_path_buf()], &[]).unwrap();
    let step = RunStep {
        project_roots,
        ..RunStep::of(&plan.steps()[0], &scan)
    };
    let ctx = PreflightContext {
        own_pid,
        ..PreflightContext::of(&session.last_scan().unwrap(), &scan)
    };
    (step, ctx)
}

#[test]
fn preflight_holds_a_step_in_use_when_a_process_works_in_its_project_root() {
    let root = fixture();
    let project = root.join("home/a");
    let path = project.join("target");
    let src = project.join("src");
    fs::create_dir_all(&path).unwrap();
    fs::create_dir_all(&src).unwrap();
    let (step, ctx) = step_and_context(&root, &path, vec![project.clone()], std::process::id());
    let sleeper = Sleeper::in_dir(&src);

    assert_eq!(
        preflight_step(&step, &ctx, &mut read_mountinfo, &mut || true),
        PreflightResult::InUse {
            pid: sleeper.pid(),
            comm: "sleep".to_owned(),
            cwd: fs::canonicalize(&src).unwrap(),
        },
    );
}

#[test]
fn preflight_never_holds_a_step_for_leteos_own_process() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    let sleeper = Sleeper::in_dir(&path);
    // The sleeper stands in for Leteo itself.
    let (step, ctx) = step_and_context(&root, &path, Vec::new(), sleeper.pid());

    assert_eq!(
        preflight_step(&step, &ctx, &mut read_mountinfo, &mut || true),
        PreflightResult::Ok
    );
}

#[test]
fn preflight_step_asks_the_probe_it_is_given_for_a_gate() {
    let root = fixture();
    let (steps, ctx, _) = gated_steps(&root, &["coredump"]);

    for (installed, gate) in [
        (true, PreflightResult::GateAsksPolkit),
        (false, PreflightResult::GateNeedsPackage),
    ] {
        let mut probes = 0;
        assert_eq!(
            preflight_step(&steps[0], &ctx, &mut read_mountinfo, &mut || {
                probes += 1;
                installed
            }),
            gate
        );
        assert_eq!(probes, 1);
    }
}

/// A file Item at `path`, as the large-file detector finds one: an Item a
/// Move may take.
fn movable(path: &Path, size_bytes: u64) -> Item {
    Item {
        detector: "large-file",
        ..item(path, size_bytes)
    }
}

/// The Move Step that moves the one Item at `source` in a Scan of `root`
/// into `target_dir`, and the context its preflight would run in, with
/// `protected_paths` the user's protected paths.
fn move_step(
    root: &Path,
    source: &Path,
    target_dir: &Path,
    protected_paths: &[PathBuf],
) -> (RunStep, PreflightContext) {
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category("test", vec![movable(source, 10)])],
    ));
    let last = session.last_scan().unwrap();
    let scan = last.scan_result();
    let ids = scan.ids_of(&[source.to_path_buf()]).unwrap();
    let request = MoveRequest {
        item: ids[0],
        target_dir: target_dir.to_path_buf(),
    };
    let plan = Plan::from_selection(&scan, &[], &[request]).unwrap();
    let step = RunStep::of(&plan.steps()[0], &scan);
    let ctx = PreflightContext {
        protected_paths: protected_paths.to_vec(),
        ..PreflightContext::of(&last, &scan)
    };
    (step, ctx)
}

/// A mount table with only `/`, on btrfs, so that a fixture folder lies on
/// a disk filesystem even where the temp dir is `tmpfs`, which a Move's
/// preflight refuses as a target (D270).
const ROOT_ON_DISK: &str = "22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/mapper/root rw\n";

/// Reads [`ROOT_ON_DISK`], in place of the live mount table.
fn root_on_disk() -> std::io::Result<String> {
    Ok(ROOT_ON_DISK.to_owned())
}

/// The preflight of `step` against [`ROOT_ON_DISK`] and the live `/proc`.
fn preflight_moving(step: &RunStep, ctx: &PreflightContext) -> PreflightResult {
    preflight_step(step, ctx, &mut root_on_disk, &mut || true)
}

/// A source file, `root/home/vm/disk.img`, ready to be moved.
fn move_source(root: &Path) -> PathBuf {
    let source = root.join("home/vm/disk.img");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, b"image").unwrap();
    source
}

/// `ctx` with the source and every target folder on other filesystems, as
/// a second disk would be, with all the space a file could need; the temp
/// dir holds only one filesystem, which tests cannot fill.
fn on_another_device(ctx: PreflightContext) -> PreflightContext {
    PreflightContext {
        same_device: |_, _, _| Ok(false),
        target_avail: |_| Some(u64::MAX),
        ..ctx
    }
}

#[test]
fn a_move_step_carries_its_source_destination_and_four_argvs_and_no_single_argv() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    let (step, _) = move_step(&root, &source, &target, &[]);

    let (src, dst) = (
        source.display().to_string(),
        target.join("disk.img").display().to_string(),
    );
    let argv = |args: &[&str]| args.iter().map(|&a| a.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        step.moving,
        Some(RunMove {
            source: source.clone(),
            destination: target.join("disk.img"),
            argvs: vec![
                argv(&[
                    "cp",
                    "--no-dereference",
                    "--no-target-directory",
                    "--no-clobber",
                    "--sparse=auto",
                    "--preserve=timestamps",
                    "--",
                    &src,
                    &dst,
                ]),
                argv(&["sync", "--data", "--", &dst]),
                argv(&["cmp", "--silent", "--", &src, &dst]),
                argv(&["rm", "--", &src]),
            ],
        })
    );
    assert!(step.argv.is_empty());
    assert!(!step.gated);
}

#[test]
fn preflight_passes_a_move_to_an_existing_folder_on_another_device() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::Ok
    );
    assert!(source.is_file());
    assert!(!target.join("disk.img").exists());
}

#[test]
fn preflight_refuses_a_move_whose_source_is_not_a_regular_file() {
    let root = fixture();
    let source = root.join("home/vm/disk.img");
    fs::create_dir_all(&source).unwrap();
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::NotAFile { path: source }
    );
}

#[test]
fn preflight_refuses_a_move_whose_destination_already_exists() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let destination = target.join("disk.img");
    // A dangling symlink still exists: lstat does not follow it.
    std::os::unix::fs::symlink(root.join("nowhere"), &destination).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::DestinationExists { path: destination }
    );
}

#[test]
fn preflight_refuses_a_move_whose_target_folder_is_missing_and_never_creates_it() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2/new");
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::DestinationParentMissing {
            path: target.clone()
        }
    );
    assert!(!root.join("disk2").exists());
}

#[test]
fn preflight_refuses_a_move_whose_target_folder_is_a_symlink() {
    let root = fixture();
    let source = move_source(&root);
    let real = root.join("real");
    fs::create_dir(&real).unwrap();
    let target = root.join("link");
    std::os::unix::fs::symlink(&real, &target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::Symlink { path: target }
    );
}

#[test]
fn preflight_refuses_a_move_whose_target_folder_is_not_a_directory() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::write(&target, b"a file").unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::DestinationNotDirectory { path: target }
    );
}

#[test]
fn preflight_refuses_a_move_into_a_floor_directory_or_a_user_protected_path() {
    let root = fixture();
    let source = move_source(&root);
    let home = root.join("home");
    let floor = home.join(".ssh");
    let keep = root.join("keep");
    let under_keep = keep.join("sub");
    fs::create_dir_all(&floor).unwrap();
    fs::create_dir_all(&under_keep).unwrap();

    let (step, ctx) = move_step(&root, &source, &floor, &[]);
    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::Protected {
            path: floor.clone(),
            resolved: fs::canonicalize(&floor).unwrap(),
            protected: Protected::Floor {
                floor: floor.clone()
            },
        }
    );

    let (step, ctx) = move_step(&root, &source, &under_keep, std::slice::from_ref(&keep));
    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::Protected {
            path: under_keep.clone(),
            resolved: fs::canonicalize(&under_keep).unwrap(),
            protected: Protected::User {
                protected_path: keep.clone()
            },
        }
    );

    // A folder that only holds a protected path or a floor directory, and
    // a mount point such as the Scan's root, takes a new file.
    let (step, ctx) = move_step(&root, &source, &root, std::slice::from_ref(&under_keep));
    assert_eq!(
        preflight_moving(&step, &on_another_device(ctx)),
        PreflightResult::Ok
    );
}

#[test]
fn preflight_refuses_a_move_to_a_folder_on_the_sources_device() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    // The production check: the temp dir is one filesystem.
    let (step, ctx) = move_step(&root, &source, &target, &[]);

    assert_eq!(
        preflight_moving(&step, &ctx),
        PreflightResult::DestinationSameDevice { path: target }
    );
}

/// A live table with `/` and two mounts, `root/home` on the device `home`
/// and `root/srv` on `srv`, each a btrfs subvolume when they are alike.
fn subvolume_table(root: &Path, home: &str, srv: &str) -> String {
    let (root, mut text) = (root.display(), ROOT_ON_DISK.to_owned());
    text += &format!("40 22 {home} /@home {root}/home rw - btrfs /dev/sda2 rw,subvol=/@home\n");
    text += &format!("41 22 {srv} /@srv {root}/srv rw - btrfs /dev/sda2 rw,subvol=/@srv\n");
    text
}

/// Another filesystem's lstat than any under the temp dir: `/proc`'s, as a
/// btrfs subvolume's anonymous `st_dev` differs from its siblings'.
fn another_st_dev() -> fs::Metadata {
    fs::symlink_metadata("/proc").unwrap()
}

/// The production [`same_device`] with the folder's `st_dev` another than
/// the source's, as on two btrfs subvolumes, so only the mounts decide.
fn same_device_apart_by_st_dev(
    source: OnDevice<'_>,
    folder: OnDevice<'_>,
    mounts: &MountPoints,
) -> Result<bool, PreflightResult> {
    let elsewhere = another_st_dev();
    same_device(
        source,
        OnDevice {
            meta: &elsewhere,
            ..folder
        },
        mounts,
    )
}

#[test]
fn same_device_holds_for_a_folder_on_another_subvolume_of_the_sources_filesystem() {
    let root = fs::canonicalize(fixture()).unwrap();
    let source = move_source(&root);
    let source_dir = source.parent().unwrap();
    let folder = root.join("srv/vm");
    fs::create_dir_all(&folder).unwrap();
    let (source_meta, folder_meta) = (fs::symlink_metadata(&source).unwrap(), another_st_dev());
    assert_ne!(source_meta.dev(), folder_meta.dev());
    let (_, ctx) = move_step(&root, &source, &folder, &[]);
    let check = |table: String| {
        let mounts = MountPoints::read(&ctx, &mut || Ok(table.clone()));
        same_device(
            OnDevice {
                dir: source_dir,
                meta: &source_meta,
            },
            OnDevice {
                dir: &folder,
                meta: &folder_meta,
            },
            &mounts,
        )
    };

    // Two subvolumes of one btrfs filesystem: one superblock device.
    assert_eq!(check(subvolume_table(&root, "0:45", "0:45")), Ok(true));
    // Two filesystems.
    assert_eq!(check(subvolume_table(&root, "0:45", "8:17")), Ok(false));
    // No table: never another device.
    let mounts = MountPoints::read(&ctx, &mut || Err(std::io::Error::other("no table")));
    let unreadable = same_device(
        OnDevice {
            dir: source_dir,
            meta: &source_meta,
        },
        OnDevice {
            dir: &folder,
            meta: &folder_meta,
        },
        &mounts,
    );
    assert!(
        matches!(&unreadable, Err(PreflightResult::Unreadable { path, .. }) if path == Path::new(MOUNTINFO)),
        "{unreadable:?}"
    );
    // One `st_dev` is one filesystem, whatever the table says.
    assert_eq!(
        same_device(
            OnDevice {
                dir: source_dir,
                meta: &source_meta,
            },
            OnDevice {
                dir: &folder,
                meta: &source_meta,
            },
            &mounts,
        ),
        Ok(true)
    );
}

#[test]
fn preflight_refuses_a_move_to_a_folder_on_another_subvolume_of_the_sources_filesystem() {
    let root = fs::canonicalize(fixture()).unwrap();
    let source = move_source(&root);
    let target = root.join("srv");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    let ctx = PreflightContext {
        same_device: same_device_apart_by_st_dev,
        target_avail: |_| Some(u64::MAX),
        ..ctx
    };
    let preflight =
        |table: String| preflight_step(&step, &ctx, &mut || Ok(table.clone()), &mut || true);

    assert_eq!(
        preflight(subvolume_table(&root, "0:45", "0:45")),
        PreflightResult::DestinationSameDevice { path: target }
    );
    assert_eq!(
        preflight(subvolume_table(&root, "0:45", "8:17")),
        PreflightResult::Ok
    );
}

#[test]
fn a_move_whose_copy_lands_on_another_subvolume_of_the_sources_filesystem_keeps_the_source() {
    let root = fs::canonicalize(fixture()).unwrap();
    let source = move_source(&root);
    let target = root.join("srv");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    let ctx = PreflightContext {
        same_device: same_device_apart_by_st_dev,
        ..ctx
    };
    let table = subvolume_table(&root, "0:45", "0:45");

    let outcome = run_move(
        step.id,
        step.moving.as_ref().unwrap(),
        &ctx,
        &MountPoints::read(&ctx, &mut || Ok(table.clone())),
        &StopHandle::default(),
        &mut |_| {},
    );

    match &outcome {
        StepOutcome::MoveFailed {
            stage, stderr_tail, ..
        } => {
            assert_eq!(*stage, MoveStage::Copy);
            assert!(
                stderr_tail[0].contains("on the source's filesystem"),
                "{stderr_tail:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(source.exists());
}

#[test]
fn preflight_refuses_a_move_whose_source_this_process_holds_open() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    // No process has pid 0, so the real `/proc` lists this one too.
    let ctx = PreflightContext {
        own_pid: 0,
        ..on_another_device(ctx)
    };
    assert_eq!(preflight_moving(&step, &ctx), PreflightResult::Ok);

    let held = fs::File::open(&source).unwrap();
    let comm = fs::read_to_string("/proc/self/comm").unwrap();

    assert_eq!(
        preflight_moving(&step, &ctx),
        PreflightResult::OpenBy {
            path: source.clone(),
            pid: std::process::id(),
            comm: comm.trim_end().to_owned(),
        }
    );
    drop(held);
    assert_eq!(preflight_moving(&step, &ctx), PreflightResult::Ok);
}

/// `pid` in the fake `/proc` at `proc` holds `file` open as its fd `fd`.
fn fake_open_file(proc: &Path, pid: u32, fd: u32, file: &Path) {
    let dir = proc.join(pid.to_string()).join("fd");
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(file, dir.join(fd.to_string())).unwrap();
}

#[test]
fn preflight_all_reads_open_files_from_the_proc_it_is_given_but_leteos_own() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    let ctx = on_another_device(ctx);
    let resolved = fs::canonicalize(&source).unwrap();
    let elsewhere = fs::canonicalize(&root).unwrap();
    let proc = root.join("proc");
    // Leteo itself holding the source never refuses it, nor does a process
    // holding only another file, nor one whose fds cannot be read.
    fake_process(&proc, ctx.own_pid, "leteo", &elsewhere);
    fake_open_file(&proc, ctx.own_pid, 3, &resolved);
    fake_process(&proc, 4141, "vim", &elsewhere);
    fake_open_file(&proc, 4141, 3, &root.join("home/notes"));
    fake_process(&proc, 4242, "qemu-system-x86", &elsewhere);
    fake_open_file(&proc, 4242, 0, &root.join("home/other.img"));
    fake_open_file(&proc, 4242, 17, &resolved);
    let mounts = MountPoints::read(&ctx, &mut root_on_disk);
    let preflight = |procs: &ProcCwds| {
        preflight_all(
            std::slice::from_ref(&step),
            &ctx,
            &mounts,
            procs,
            &mut || true,
        )[0]
        .result
        .clone()
    };

    assert_eq!(
        preflight(&ProcCwds::read_from(&proc, ctx.own_pid)),
        PreflightResult::OpenBy {
            path: source.clone(),
            pid: 4242,
            comm: "qemu-system-x86".to_owned(),
        }
    );
    fs::remove_file(proc.join("4242/fd/17")).unwrap();
    assert_eq!(
        preflight(&ProcCwds::read_from(&proc, ctx.own_pid)),
        PreflightResult::Ok
    );
}

#[test]
fn a_step_removing_one_file_is_held_while_a_process_has_it_open() {
    open_file_holds(|image| CleanMethod::ToolCommand {
        argv: [
            "/usr/bin/virsh",
            "--connect",
            "qemu:///session",
            "vol-delete",
            &image.display().to_string(),
        ]
        .map(String::from)
        .to_vec(),
    });
    open_file_holds(|image| CleanMethod::RemoveTree {
        path: image.to_path_buf(),
    });
}

/// Checks the preflight of the Step that removes one disk image by `clean`:
/// ready, then held by the process that has it open.
fn open_file_holds(clean: impl Fn(&Path) -> CleanMethod) {
    let root = fixture();
    let image = root.join("home/win.qcow2");
    tree(&root.join("home/a"));
    fs::write(&image, b"disk").unwrap();
    let volume = Item {
        clean: clean(&image),
        ..item(&image, 4)
    };
    let session = ScanSession::default();
    session.store(last_scan(&root, vec![category("test", vec![volume])]));
    let selection = [image.clone()];
    let (scan, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
    let step = RunStep::of(&plan.steps()[0], &scan);
    assert_eq!(step.removed_operands, selection);
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    let proc = root.join("proc");
    fake_process(&proc, 4242, "qemu-system-x86", Path::new("/"));
    let mounts = MountPoints::read(&ctx, &mut root_on_disk);
    let preflight = |step: &RunStep| {
        preflight_all(
            std::slice::from_ref(step),
            &ctx,
            &mounts,
            &ProcCwds::read_from(&proc, ctx.own_pid),
            &mut || true,
        )[0]
        .result
        .clone()
    };
    assert_eq!(preflight(&step), PreflightResult::Ok);

    fake_open_file(&proc, 4242, 17, &fs::canonicalize(&image).unwrap());
    assert_eq!(
        preflight(&step),
        PreflightResult::OpenBy {
            path: image.clone(),
            pid: 4242,
            comm: "qemu-system-x86".to_owned(),
        }
    );
    // Gone, or replaced by a symlink, since the Scan.
    fs::remove_file(&image).unwrap();
    assert!(matches!(preflight(&step), PreflightResult::Missing { .. }));
    std::os::unix::fs::symlink(root.join("home/a"), &image).unwrap();
    assert!(matches!(preflight(&step), PreflightResult::Symlink { .. }));
}

#[test]
fn preflight_refuses_a_move_that_does_not_fit_with_the_headroom_by_a_fresh_df() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    let needed = fs::symlink_metadata(&source).unwrap().len();
    assert_eq!(needed, 5);

    let short = PreflightContext {
        target_avail: |_| Some(MOVE_HEADROOM_BYTES + 4),
        ..on_another_device(ctx.clone())
    };
    assert_eq!(
        preflight_moving(&step, &short),
        PreflightResult::NoSpace {
            path: target.clone(),
            needed,
            avail: MOVE_HEADROOM_BYTES + 4,
        }
    );

    let exact = PreflightContext {
        target_avail: |_| Some(MOVE_HEADROOM_BYTES + 5),
        ..on_another_device(ctx.clone())
    };
    assert_eq!(preflight_moving(&step, &exact), PreflightResult::Ok);

    // No reading is never a fit.
    let unread = PreflightContext {
        target_avail: |_| None,
        ..on_another_device(ctx)
    };
    assert_eq!(
        preflight_moving(&step, &unread),
        PreflightResult::Unreadable {
            path: target,
            error: "df gave no available bytes".to_owned(),
        }
    );
}

/// A live mount table with `/` on btrfs and a filesystem of type `fs_type`
/// mounted at `target`, which holds no space, tab, newline or backslash.
fn table_with(target: &Path, fs_type: &str) -> String {
    format!(
        "22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/mapper/root rw\n\
         50 22 8:33 / {} rw,relatime shared:40 - {fs_type} /dev/sdc1 rw\n",
        fs::canonicalize(target).unwrap().display()
    )
}

#[test]
fn preflight_refuses_a_move_too_large_for_a_vfat_target_whatever_its_space() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("usb");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    let ctx = on_another_device(ctx);
    let file = fs::File::options().write(true).open(&source).unwrap();
    let preflight_on = |fs_type: &str| {
        let table = table_with(&target, fs_type);
        preflight_step(&step, &ctx, &mut || Ok(table.clone()), &mut || true)
    };

    // Sparse: its apparent length, not its blocks, is what is needed.
    file.set_len(VFAT_MAX_FILE_BYTES + 1).unwrap();
    assert_eq!(
        preflight_on("vfat"),
        PreflightResult::DestinationTooLarge {
            path: target.clone(),
            needed: VFAT_MAX_FILE_BYTES + 1,
            fs_type: "vfat".to_owned(),
        }
    );
    assert_eq!(preflight_on("ext4"), PreflightResult::Ok);

    file.set_len(VFAT_MAX_FILE_BYTES).unwrap();
    assert_eq!(preflight_on("vfat"), PreflightResult::Ok);
}

/// A typed folder is held to the picker's pseudo-filesystem rule (D270):
/// on another device and with room, a folder on `tmpfs` or a `fuse.*`
/// mount is still refused, and one on a disk Volume is not.
#[test]
fn preflight_refuses_a_move_whose_folder_is_on_a_pseudo_filesystem() {
    let root = fixture();
    let source = move_source(&root);
    let target = root.join("typed");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(&root, &source, &target, &[]);
    let ctx = on_another_device(ctx);
    let preflight_on = |fs_type: &str| {
        let table = table_with(&target, fs_type);
        preflight_step(&step, &ctx, &mut || Ok(table.clone()), &mut || true)
    };

    for fs_type in ["tmpfs", "fuse.sshfs"] {
        assert_eq!(
            preflight_on(fs_type),
            PreflightResult::DestinationPseudoFs {
                path: target.clone(),
                fs_type: fs_type.to_owned(),
            }
        );
    }
    for fs_type in ["ext4", "fuseblk"] {
        assert_eq!(preflight_on(fs_type), PreflightResult::Ok, "{fs_type}");
    }
}

#[test]
fn the_production_target_avail_reads_a_real_folder_and_not_a_non_utf8_one() {
    use std::os::unix::ffi::OsStrExt;
    let root = fixture();

    assert!(target_avail(&root).is_some());
    assert_eq!(target_avail(&root.join(OsStr::from_bytes(b"\xff"))), None);
}

/// A mountinfo line mounting a filesystem at `target`, which holds no
/// space, tab, newline or backslash, under ` /mnt\040disk`.
fn mountinfo_line(id: u32, target: &Path) -> String {
    format!(
        "{id} 22 8:17 / {}/mnt\\040disk rw,relatime shared:30 - ext4 /dev/sdb1 rw\n",
        target.display()
    )
}

/// A live mount table with `/` and a mount inside each of `inside`.
fn live_table(inside: &[&Path]) -> String {
    let root = "22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/mapper/root rw\n".to_owned();
    (0..)
        .zip(inside)
        .fold(root, |text, (n, path)| text + &mountinfo_line(40 + n, path))
}

#[test]
fn the_real_mount_table_reads_and_parses_with_root_among_its_mount_points() {
    let text = read_mountinfo().unwrap();
    let points = leteo_core::adapters::mountinfo::mount_points(&text).unwrap();
    assert!(points.iter().any(|point| point == "/"), "{points:?}");
}

#[test]
fn preflight_protects_an_item_that_holds_a_mount_made_after_the_scan() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(path.join("mnt disk")).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let selection = [path.clone()];
    let fingerprint = reviewed(&session, &selection);
    // The Scan's snapshot has no mount inside the Item; only the live table does.
    let (_, _, ctx, _) = reviewed_plan(&session, &selection, &[], fingerprint, &[]).unwrap();
    assert!(!ctx.mount_points.iter().any(|m| m.starts_with(&path)));
    let table = live_table(&[&path]);

    let results = preflight_selection_reading(
        &session,
        &selection,
        &[],
        fingerprint,
        &[],
        &mut || Ok(table.clone()),
        &mut || true,
    )
    .unwrap();

    assert_eq!(
        results.iter().map(|r| r.result.clone()).collect::<Vec<_>>(),
        [PreflightResult::Protected {
            path: path.clone(),
            resolved: fs::canonicalize(&path).unwrap(),
            protected: Protected::Unsafe {
                reason: UnsafePath::HoldsMountPoint,
            },
        }],
    );
    assert!(path.join("mnt disk").is_dir());
}

#[test]
fn a_run_whose_item_holds_a_mount_made_after_the_scan_is_refused_whole() {
    let root = fixture();
    let [ordinary, mounted] = ["a/target", "b/target"].map(|name| root.join("home").join(name));
    tree(&ordinary);
    tree(&mounted);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&ordinary, 2048), item(&mounted, 10)],
        )],
    ));
    let selection = [ordinary.clone(), mounted.clone()];
    let fingerprint = reviewed(&session, &selection);
    let table = live_table(&[&mounted]);
    let mut events = Vec::new();

    let refused = start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &selection,
        &[],
        fingerprint,
        &[],
        &mut |_| unreachable!("a refused Run reads no available bytes"),
        &mut || unreachable!("a refused Run reads no clock"),
        &mut || Ok(table.clone()),
        &mut || true,
        &mut no_launch,
        &mut |_| unreachable!("a refused Run writes no history"),
        no_settle(),
        &mut |event| events.push(event),
    );

    match refused {
        Err(RunError::Protected {
            path,
            protected:
                Protected::Unsafe {
                    reason: UnsafePath::HoldsMountPoint,
                },
            ..
        }) => assert_eq!(path, mounted),
        other => panic!("expected a protected path, got {other:?}"),
    }
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(fs::read(ordinary.join("keep")).unwrap(), b"keep");
    assert_eq!(fs::read(mounted.join("keep")).unwrap(), b"keep");
}

#[test]
fn a_step_whose_item_gains_a_mount_once_the_run_started_is_skipped_as_protected() {
    let root = fixture();
    let path = root.join("home/a/target");
    tree(&path);
    let (steps, ctx) = run_steps(&root, std::slice::from_ref(&path));
    let table = live_table(&[&path]);
    let mut events = Vec::new();

    let results = execute(
        &steps,
        &ctx,
        &StopHandle::default(),
        &mut Gates {
            wait: &GateWait::default(),
            helper_installed: &mut || true,
            launch: &mut no_launch,
        },
        &mut || Ok(table.clone()),
        &mut |_| None,
        &mut |event| events.push(event),
    );

    assert!(matches!(
        outcomes(&results).as_slice(),
        [StepOutcome::Skipped {
            preflight: PreflightResult::Protected {
                protected: Protected::Unsafe {
                    reason: UnsafePath::HoldsMountPoint
                },
                ..
            }
        }]
    ));
    assert!(!events
        .iter()
        .any(|e| matches!(e, RunEvent::StepStarted { .. })));
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"keep");
}

#[test]
fn an_unreadable_or_unparsable_mount_table_fails_every_ungated_step_closed() {
    let root = fixture();
    let path = root.join("home/a/target");
    let dumps = root.join("coredump");
    fs::create_dir_all(&path).unwrap();
    fs::create_dir_all(&dumps).unwrap();
    let gated = Item {
        clean: CleanMethod::Privileged {
            op: PrivilegedOp::CoredumpClean,
        },
        ..item(&dumps, 20)
    };
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10), gated])],
    ));
    let selection = [path.clone(), dumps.clone()];
    let fingerprint = reviewed(&session, &selection);
    // The table's text, or the error reading it fails with, and the error
    // every ungated Step is then unreadable with.
    let cases = [
        (Err("denied"), "denied"),
        (Ok("22 1 0:21 /\n"), "mountinfo line 1: no mount point"),
    ];

    for (table, error) in cases {
        let expected = PreflightResult::Unreadable {
            path: PathBuf::from(MOUNTINFO),
            error: error.to_owned(),
        };
        let mut read = || table.map(str::to_owned).map_err(std::io::Error::other);
        let results = preflight_selection_reading(
            &session,
            &selection,
            &[],
            fingerprint,
            &[],
            &mut read,
            &mut || true,
        )
        .unwrap();
        let results: Vec<_> = results.into_iter().map(|r| r.result).collect();
        assert!(results.contains(&PreflightResult::GateAsksPolkit));
        assert_eq!(
            results
                .into_iter()
                .filter(|r| *r != PreflightResult::GateAsksPolkit)
                .collect::<Vec<_>>(),
            [expected],
        );
    }
    assert!(path.is_dir());
}

#[test]
fn the_mount_table_is_read_once_per_preflight_pass_not_per_step_or_path() {
    let root = fixture();
    let paths: Vec<PathBuf> = ["a", "b", "c"]
        .iter()
        .map(|name| root.join("home").join(name).join("target"))
        .collect();
    for path in &paths {
        tree(path);
    }
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            paths.iter().map(|path| item(path, 10)).collect(),
        )],
    ));
    let fingerprint = reviewed(&session, &paths);
    let mut reads = 0;
    let mut counted = || {
        reads += 1;
        read_mountinfo()
    };

    let results = preflight_selection_reading(
        &session,
        &paths,
        &[],
        fingerprint,
        &[],
        &mut counted,
        &mut || true,
    )
    .unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(reads, 1, "one dry-run pass over three Steps");

    reads = 0;
    let mut counted = || {
        reads += 1;
        read_mountinfo()
    };
    let report = start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &paths,
        &[],
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut counted,
        &mut || true,
        &mut no_launch,
        &mut |_| Ok(()),
        no_settle(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        outcomes(&report.steps),
        [StepOutcome::Done, StepOutcome::Done, StepOutcome::Done]
    );
    // The whole-Run pass, then one pass per Step just before it starts.
    assert_eq!(reads, 1 + 3);
}

/// A directory at `path` holding one file, `keep`.
fn tree(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("keep"), b"keep").unwrap();
}

/// `rm` by its absolute path, removing `path` as a `RemoveTree` Step does.
fn rm(path: &Path) -> Vec<String> {
    let path = path.display().to_string();
    ["/usr/bin/rm", "-rf", "--one-file-system", "--", &path]
        .map(str::to_owned)
        .to_vec()
}

/// The Steps that remove the one Item at each of `paths` in a stored Scan
/// of `root`, in the order of `paths`, and the context they run in. The
/// `n`th Item's scanned size is `n` KiB.
fn run_steps(root: &Path, paths: &[PathBuf]) -> (Vec<RunStep>, PreflightContext) {
    let items = (1..)
        .zip(paths)
        .map(|(n, path)| item(path, n * 1024))
        .collect();
    let session = ScanSession::default();
    session.store(last_scan(root, vec![category("test", items)]));
    let (scan, plan) = plan_for_selection(&session, paths, &[]).unwrap();
    let steps = paths
        .iter()
        .map(|path| {
            let step = plan
                .steps()
                .iter()
                .find(|step| step.item_paths() == std::slice::from_ref(path))
                .unwrap();
            RunStep::of(step, &scan)
        })
        .collect();
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    (steps, ctx)
}

/// The launch of a Run that launches no Gate: never called.
fn no_launch() -> Command {
    panic!("no Gate is launched here")
}

/// Executes `steps`, returning their results and every event sent.
fn execute_all(steps: &[RunStep], ctx: &PreflightContext) -> (Vec<StepResult>, Vec<RunEvent>) {
    let mut events = Vec::new();
    let results = execute(
        steps,
        ctx,
        &StopHandle::default(),
        &mut Gates {
            wait: &GateWait::default(),
            helper_installed: &mut || true,
            launch: &mut no_launch,
        },
        &mut root_on_disk,
        &mut |_| None,
        &mut |event| events.push(event),
    );
    (results, events)
}

fn outcomes(results: &[StepResult]) -> Vec<StepOutcome> {
    results.iter().map(|r| r.outcome.clone()).collect()
}

#[test]
fn a_failed_step_is_recorded_and_the_steps_after_it_still_run() {
    let root = fixture();
    let [a, b, c] = ["a", "b", "c"].map(|name| root.join("home").join(name));
    for path in [&a, &b, &c] {
        tree(path);
    }
    let (mut steps, ctx) = run_steps(&root, &[a.clone(), b.clone(), c.clone()]);
    steps[0].argv = rm(&a);
    steps[1].argv = vec!["/usr/bin/false".to_owned()];
    steps[2].argv = rm(&c);

    let (results, events) = execute_all(&steps, &ctx);

    let outcomes = outcomes(&results);
    assert_eq!(outcomes[0], StepOutcome::Done);
    assert!(
        matches!(
            outcomes[1],
            StepOutcome::Failed {
                exit_code: Some(1),
                signal: None,
                ..
            }
        ),
        "{outcomes:?}"
    );
    assert_eq!(outcomes[2], StepOutcome::Done);
    assert_eq!(
        results.iter().map(|r| r.deleted_bytes).collect::<Vec<_>>(),
        [steps[0].expected_bytes, 0, steps[2].expected_bytes],
    );
    assert!(steps[0].expected_bytes > 0 && steps[2].expected_bytes > 0);
    assert!(!a.exists());
    assert_eq!(fs::read(b.join("keep")).unwrap(), b"keep");
    assert!(!c.exists());
    let expected: Vec<RunEvent> = steps
        .iter()
        .zip(&results)
        .flat_map(|(step, result)| {
            [
                RunEvent::StepStarted { step: step.id },
                RunEvent::StepFinished {
                    step: step.id,
                    outcome: result.outcome.clone(),
                    deleted_bytes: result.deleted_bytes,
                },
            ]
        })
        .collect();
    assert_eq!(events, expected);
}

#[test]
fn a_user_step_runs_each_next_argv_only_once_the_one_before_ended_done() {
    let root = fixture();
    let [a, b] = ["a", "b"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let (mut steps, ctx) = run_steps(&root, &[a.clone(), b.clone()]);
    steps[0].argv = vec!["/usr/bin/false".to_owned()];
    steps[0].then = vec![rm(&a)];
    steps[1].argv = vec!["/usr/bin/true".to_owned()];
    steps[1].then = vec![rm(&b)];

    let (results, _) = execute_all(&steps, &ctx);

    let outcomes = outcomes(&results);
    assert!(
        matches!(
            outcomes[0],
            StepOutcome::Failed {
                exit_code: Some(1),
                ..
            }
        ),
        "{outcomes:?}"
    );
    assert_eq!(outcomes[1], StepOutcome::Done);
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
    assert!(!b.exists());
}

#[test]
fn a_read_only_tree_step_makes_the_tree_writable_then_removes_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = fixture();
    let path = root.join("home/go/pkg/mod");
    let module = path.join("golang.org/x/text@v0.1.0");
    fs::create_dir_all(&module).unwrap();
    fs::write(module.join("go.mod"), b"module x").unwrap();
    for dir in [&module, &path.join("golang.org/x")] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
    }
    let session = ScanSession::default();
    let read_only = Item {
        clean: CleanMethod::RemoveReadOnlyTree { path: path.clone() },
        ..item(&path, 1024)
    };
    session.store(last_scan(&root, vec![category("test", vec![read_only])]));
    let (scan, plan) = plan_for_selection(&session, std::slice::from_ref(&path), &[]).unwrap();
    let [step] = plan.steps() else {
        panic!("one Step: {:?}", plan.steps());
    };
    let step = RunStep::of(step, &scan);
    let shown = path.display().to_string();
    assert_eq!(
        (step.argv.clone(), step.then.clone()),
        (
            ["chmod", "-R", "u+w", "--", &shown]
                .map(str::to_owned)
                .to_vec(),
            vec![["rm", "-rf", "--one-file-system", "--", &shown]
                .map(str::to_owned)
                .to_vec()],
        )
    );
    assert_eq!(step.removed_operands, std::slice::from_ref(&path));
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);

    let (results, _) = execute_all(std::slice::from_ref(&step), &ctx);

    assert_eq!(outcomes(&results), [StepOutcome::Done]);
    assert!(!path.exists());
}

#[test]
fn a_step_that_depends_on_a_failed_step_is_not_run() {
    let root = fixture();
    let [a, b] = ["a", "b"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let (mut steps, ctx) = run_steps(&root, &[a.clone(), b.clone()]);
    steps[0].argv = vec!["/usr/bin/false".to_owned()];
    steps[1].argv = rm(&b);
    steps[1].depends_on = vec![steps[0].id];

    let (results, events) = execute_all(&steps, &ctx);

    let outcomes = outcomes(&results);
    assert!(
        matches!(outcomes[0], StepOutcome::Failed { .. }),
        "{outcomes:?}"
    );
    assert_eq!(
        outcomes[1],
        StepOutcome::NotRun {
            reason: NotRunReason::DependsOn { step: steps[0].id },
        },
    );
    assert_eq!(results[1].deleted_bytes, 0);
    assert_eq!(fs::read(b.join("keep")).unwrap(), b"keep");
    assert!(!events.contains(&RunEvent::StepStarted { step: steps[1].id }));
}

#[test]
fn a_failed_step_keeps_its_exit_code_and_a_bounded_stderr_tail() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    // `rm` without `-f` writes one stderr line per missing operand: 24
    // short ones, then one longer than the tail keeps of a line.
    let missing = root.join("missing");
    let mut argv = vec!["/usr/bin/rm".to_owned(), "--".to_owned()];
    argv.extend((1..=24).map(|n| missing.join(format!("gone-{n:02}")).display().to_string()));
    argv.push(missing.join("x/".repeat(3000)).display().to_string());
    steps[0].argv = argv;

    let (results, _) = execute_all(&steps, &ctx);

    let StepOutcome::Failed {
        exit_code,
        signal,
        stderr_tail,
    } = &results[0].outcome
    else {
        panic!("expected a failed Step, got {:?}", results[0].outcome);
    };
    assert_eq!(*exit_code, Some(1));
    assert_eq!(*signal, None);
    assert_eq!(stderr_tail.len(), 20, "{stderr_tail:?}");
    assert!(stderr_tail[0].contains("gone-06"), "{stderr_tail:?}");
    assert!(stderr_tail[18].contains("gone-24"), "{stderr_tail:?}");
    assert_eq!(stderr_tail[19].len(), 4096);
    assert!(stderr_tail.iter().all(|line| !line.ends_with('\n')));
    assert_eq!(results[0].deleted_bytes, 0);
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
}

#[test]
fn a_steps_stdout_lines_are_sent_between_its_start_and_its_finish() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = ["/usr/bin/echo", "hello"].map(str::to_owned).to_vec();

    let (results, events) = execute_all(&steps, &ctx);

    let step = steps[0].id;
    assert_eq!(results[0].outcome, StepOutcome::Done);
    assert_eq!(
        events,
        [
            RunEvent::StepStarted { step },
            RunEvent::Line {
                step,
                stream: OutputStream::Stdout,
                line: "hello".to_owned(),
            },
            RunEvent::StepFinished {
                step,
                outcome: StepOutcome::Done,
                deleted_bytes: steps[0].expected_bytes,
            },
        ],
    );
}

#[test]
fn a_failed_steps_stderr_lines_are_sent_and_still_kept_as_its_tail() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    // `rm` without `-f` writes one stderr line per missing operand.
    let missing = ["gone-1", "gone-2"].map(|name| root.join("missing").join(name));
    let mut argv = vec!["/usr/bin/rm".to_owned(), "--".to_owned()];
    argv.extend(missing.iter().map(|path| path.display().to_string()));
    steps[0].argv = argv;

    let (results, events) = execute_all(&steps, &ctx);

    let step = steps[0].id;
    let StepOutcome::Failed {
        exit_code,
        signal,
        stderr_tail,
    } = &results[0].outcome
    else {
        panic!("expected a failed Step, got {:?}", results[0].outcome);
    };
    assert_eq!(*exit_code, Some(1));
    assert_eq!(*signal, None);
    assert_eq!(stderr_tail.len(), 2, "{stderr_tail:?}");
    assert!(stderr_tail[0].contains("gone-1"), "{stderr_tail:?}");
    assert!(stderr_tail[1].contains("gone-2"), "{stderr_tail:?}");
    let lines: Vec<RunEvent> = stderr_tail
        .iter()
        .map(|line| RunEvent::Line {
            step,
            stream: OutputStream::Stderr,
            line: line.clone(),
        })
        .collect();
    let mut expected = vec![RunEvent::StepStarted { step }];
    expected.extend(lines);
    expected.push(RunEvent::StepFinished {
        step,
        outcome: results[0].outcome.clone(),
        deleted_bytes: 0,
    });
    assert_eq!(events, expected);
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
}

/// The `Line` events of `step` among `events`, and its `LinesOmitted`
/// events with the event that follows each.
fn lines_of(step: StepId, events: &[RunEvent]) -> (Vec<&RunEvent>, Vec<(u64, &RunEvent)>) {
    let lines = events
        .iter()
        .filter(|e| matches!(e, RunEvent::Line { step: s, .. } if *s == step))
        .collect();
    let omitted = events
        .windows(2)
        .filter_map(|pair| match pair[0] {
            RunEvent::LinesOmitted { step: s, count } if s == step => Some((count, &pair[1])),
            _ => None,
        })
        .collect();
    (lines, omitted)
}

#[test]
fn a_step_past_the_line_limit_sends_the_limit_then_counts_the_rest() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = ["/usr/bin/seq", "1", "100000"].map(str::to_owned).to_vec();

    let (results, events) = execute_all(&steps, &ctx);

    let step = steps[0].id;
    assert_eq!(results[0].outcome, StepOutcome::Done);
    let (lines, omitted) = lines_of(step, &events);
    assert_eq!(lines.len() as u64, STEP_LINE_LIMIT);
    assert_eq!(
        lines.first(),
        Some(&&RunEvent::Line {
            step,
            stream: OutputStream::Stdout,
            line: "1".to_owned(),
        }),
    );
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert_eq!(omitted[0].0, 100_000 - STEP_LINE_LIMIT);
    assert!(
        matches!(omitted[0].1, RunEvent::StepFinished { step: s, .. } if *s == step),
        "{omitted:?}"
    );
}

#[test]
fn a_step_that_writes_no_newline_sends_lines_cut_to_the_limit() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = ["/usr/bin/head", "-c", "10000000", "/dev/zero"]
        .map(str::to_owned)
        .to_vec();

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(results[0].outcome, StepOutcome::Done);
    let (lines, omitted) = lines_of(steps[0].id, &events);
    assert_eq!(lines.len(), 1, "one line, however long");
    assert!(omitted.is_empty(), "{omitted:?}");
    assert!(
        lines
            .iter()
            .all(|e| matches!(e, RunEvent::Line { line, .. } if line.len() <= LINE_BYTES)),
        "a line was longer than {LINE_BYTES} bytes"
    );
}

#[test]
fn a_long_line_is_cut_on_a_char_boundary() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    // One ASCII byte, then two-byte chars: byte 4096 ends inside one.
    steps[0].argv = vec![
        "/usr/bin/echo".to_owned(),
        format!("x{}", "é".repeat(LINE_BYTES)),
    ];

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(results[0].outcome, StepOutcome::Done);
    let (lines, _) = lines_of(steps[0].id, &events);
    let [RunEvent::Line { line, .. }] = lines.as_slice() else {
        panic!("expected one line, got {lines:?}");
    };
    assert!(line.len() <= LINE_BYTES, "{}", line.len());
    assert!(line.len() >= LINE_BYTES - 3, "{}", line.len());
    assert!(line.starts_with("xé"), "{line}");
    assert!(
        line.chars().skip(1).all(|c| c == 'é' || c == '\u{FFFD}'),
        "{line}"
    );
}

#[test]
fn a_failed_step_past_the_line_limit_keeps_its_last_stderr_lines() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    // `rm` without `-f` writes one stderr line per missing operand.
    let total = STEP_LINE_LIMIT + 50;
    let missing = root.join("missing");
    let mut argv = vec!["/usr/bin/rm".to_owned(), "--".to_owned()];
    argv.extend((1..=total).map(|n| missing.join(format!("gone-{n:05}")).display().to_string()));
    steps[0].argv = argv;

    let (results, events) = execute_all(&steps, &ctx);

    let StepOutcome::Failed { stderr_tail, .. } = &results[0].outcome else {
        panic!("expected a failed Step, got {:?}", results[0].outcome);
    };
    assert_eq!(stderr_tail.len(), 20, "{stderr_tail:?}");
    for (line, n) in stderr_tail.iter().zip(total - 19..=total) {
        assert!(line.contains(&format!("gone-{n:05}")), "{stderr_tail:?}");
    }
    let (lines, omitted) = lines_of(steps[0].id, &events);
    assert_eq!(lines.len() as u64, STEP_LINE_LIMIT);
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert_eq!(omitted[0].0, 50);
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
}

#[test]
fn a_stopped_step_past_the_line_limit_still_says_how_many_lines_were_omitted() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = vec!["/usr/bin/yes".to_owned()];
    let step = steps[0].id;
    let handle = std::sync::Arc::new(StopHandle::default());
    let stopper = std::sync::Arc::clone(&handle);
    let (sender, received) = mpsc::channel();
    let run = thread::spawn(move || {
        let mut lines = 0;
        execute(
            &steps,
            &ctx,
            &handle,
            &mut Gates {
                wait: &GateWait::default(),
                helper_installed: &mut || true,
                launch: &mut no_launch,
            },
            &mut read_mountinfo,
            &mut |_| None,
            &mut |event| {
                if matches!(event, RunEvent::Line { .. }) {
                    lines += 1;
                    // Every line it may send is sent; stop it past them.
                    if lines == STEP_LINE_LIMIT {
                        stopper.request();
                    }
                }
                let _ = sender.send(event);
            },
        )
    });

    let results = run.join().unwrap();
    let events: Vec<RunEvent> = received.try_iter().collect();

    assert_eq!(outcomes(&results), [StepOutcome::Stopped]);
    let (lines, omitted) = lines_of(step, &events);
    assert_eq!(lines.len() as u64, STEP_LINE_LIMIT);
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].0 > 0);
    assert!(
        matches!(omitted[0].1, RunEvent::StepFinished { step: s, .. } if *s == step),
        "{omitted:?}"
    );
}

#[test]
fn a_step_whose_program_cannot_start_is_failed_with_the_error() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = vec![root.join("no-such-program").display().to_string()];

    let (results, _) = execute_all(&steps, &ctx);

    match &results[0].outcome {
        StepOutcome::Failed {
            exit_code: None,
            signal: None,
            stderr_tail,
        } => assert_eq!(stderr_tail.len(), 1, "{stderr_tail:?}"),
        other => panic!("expected a Step that could not start, got {other:?}"),
    }
    assert!(a.is_dir());
}

#[test]
fn a_step_whose_path_is_gone_is_skipped_and_the_run_goes_on() {
    let root = fixture();
    let [a, b] = ["a", "b"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let (mut steps, ctx) = run_steps(&root, &[a.clone(), b.clone()]);
    steps[0].argv = rm(&a);
    steps[1].argv = rm(&b);
    // Gone between the review and the Run.
    fs::remove_dir_all(&a).unwrap();

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::Skipped {
                preflight: PreflightResult::Missing { path: a.clone() },
            },
            StepOutcome::Done,
        ],
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert!(!b.exists());
    assert!(!events.contains(&RunEvent::StepStarted { step: steps[0].id }));
}

#[test]
fn a_step_whose_path_resolves_elsewhere_is_skipped_and_deletes_nothing() {
    let root = fixture();
    let (session, path, other) = scan_then_swap_an_ancestor_for_a_symlink(&root);
    let (scan, plan) = plan_for_selection(&session, std::slice::from_ref(&path), &[]).unwrap();
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    let mut step = RunStep::of(&plan.steps()[0], &scan);
    step.argv = rm(&path);

    let (results, events) = execute_all(std::slice::from_ref(&step), &ctx);

    assert!(
        matches!(
            outcomes(&results).as_slice(),
            [StepOutcome::Skipped {
                preflight: PreflightResult::ResolvesElsewhere { .. },
            }],
        ),
        "{results:?}"
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert!(!events.contains(&RunEvent::StepStarted { step: step.id }));
    assert_eq!(fs::read(other.join("keep")).unwrap(), b"keep");
}

#[test]
fn a_step_whose_item_became_a_symlink_is_skipped_and_the_next_step_runs() {
    let root = fixture();
    let [a, b] = ["a", "b"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let (mut steps, ctx) = run_steps(&root, &[a.clone(), b.clone()]);
    steps[0].argv = rm(&a);
    steps[1].argv = rm(&b);
    // Swapped for a link to another tree between the review and the Run.
    let elsewhere = root.join("elsewhere");
    tree(&elsewhere);
    fs::remove_dir_all(&a).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &a).unwrap();

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::Skipped {
                preflight: PreflightResult::Symlink { path: a.clone() },
            },
            StepOutcome::Done,
        ],
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert!(!events.contains(&RunEvent::StepStarted { step: steps[0].id }));
    assert!(fs::symlink_metadata(&a).unwrap().file_type().is_symlink());
    assert_eq!(fs::read(elsewhere.join("keep")).unwrap(), b"keep");
    assert!(!b.exists());
}

#[test]
fn a_step_whose_item_device_changed_is_skipped_and_the_next_step_runs() {
    let root = fixture();
    let [a, b] = ["a", "b"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let (mut steps, mut ctx) = run_steps(&root, &[a.clone(), b.clone()]);
    steps[0].argv = rm(&a);
    steps[1].argv = rm(&b);
    let now = fs::symlink_metadata(&a).unwrap().dev();
    let recorded = now.wrapping_add(1);
    ctx.item_devs.insert(a.clone(), recorded);

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::Skipped {
                preflight: PreflightResult::DeviceChanged {
                    path: a.clone(),
                    recorded,
                    now,
                },
            },
            StepOutcome::Done,
        ],
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert!(!events.contains(&RunEvent::StepStarted { step: steps[0].id }));
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
    assert!(!b.exists());
}

#[test]
fn a_step_command_runs_in_root_with_the_system_path_and_without_the_removed_variables() {
    let argv = ["/usr/bin/true", "x"].map(str::to_owned);
    let command = step_command(&argv).unwrap();

    assert_eq!(command.get_program(), "/usr/bin/true");
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["x"]);
    assert_eq!(command.get_current_dir(), Some(Path::new("/")));
    let envs: BTreeMap<_, _> = command.get_envs().collect();
    assert_eq!(
        envs,
        BTreeMap::from([
            ("BUN_INSTALL_CACHE_DIR".as_ref(), None),
            ("CARGO_BUILD_BUILD_DIR".as_ref(), None),
            ("PATH".as_ref(), Some("/usr/bin".as_ref())),
            ("UV_CACHE_DIR".as_ref(), None),
            ("UV_CONFIG_FILE".as_ref(), None),
        ]),
    );
    assert!(step_command(&[]).is_none());
}

/// The variables `argv`'s Step command removes from its environment.
fn removed_by(argv: &[&str]) -> BTreeSet<String> {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    step_command(&argv)
        .unwrap()
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(var, _)| var.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_step_drops_what_would_move_its_own_programs_data_and_no_other_programs() {
    let common = removed_by(&["rm"]);
    assert_eq!(common, REMOVED_VARS.map(String::from).into());
    for (argv, vars) in [
        (
            &["rustup", "toolchain", "uninstall", "x"][..],
            &["RUSTUP_HOME"][..],
        ),
        (
            &["mise", "uninstall", "node@20.11.0"],
            &["MISE_DATA_DIR", "MISE_INSTALLS_DIR", "XDG_DATA_HOME"],
        ),
        (
            &["asdf", "uninstall", "nodejs", "20.11.0"],
            &["ASDF_DATA_DIR"],
        ),
        (&["pyenv", "uninstall", "-f", "3.11.9"], &["PYENV_ROOT"]),
        (
            &["/usr/bin/podman", "image", "prune", "-f"],
            &["CONTAINER_HOST", "CONTAINER_CONNECTION", "XDG_DATA_HOME"],
        ),
    ] {
        let removed = removed_by(argv);
        for var in vars {
            assert!(removed.contains(*var), "{argv:?} keeps {var}");
        }
        assert!(removed.is_superset(&common), "{argv:?}");
    }
    // gio finds the trash by XDG_DATA_HOME, and cargo may be a rustup proxy.
    assert_eq!(removed_by(&["gio", "trash", "--empty"]), common);
    assert_eq!(removed_by(&["/usr/bin/cargo", "clean"]), common);
}

#[test]
fn a_step_runs_in_the_root_directory() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = vec!["/usr/bin/pwd".to_owned()];

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(outcomes(&results), [StepOutcome::Done]);
    let lines: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, RunEvent::Line { .. }))
        .collect();
    assert_eq!(
        lines,
        [&RunEvent::Line {
            step: steps[0].id,
            stream: OutputStream::Stdout,
            line: "/".to_owned(),
        }],
    );
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
}

/// Set on the re-exec of the test binary that runs
/// [`a_spawned_step_sees_the_system_path_and_none_of_the_removed_variables`]
/// with the removed variables in its environment.
const STEP_ENV_CHILD: &str = "LETEO_STEP_ENV_CHILD";

/// The variables a Step must not inherit. Set on a re-exec of the test
/// binary, never with `set_var` here: tests run in parallel and other tests
/// spawn children.
const REMOVED_VARS: [&str; 4] = [
    "BUN_INSTALL_CACHE_DIR",
    "CARGO_BUILD_BUILD_DIR",
    "UV_CACHE_DIR",
    "UV_CONFIG_FILE",
];

#[test]
fn a_spawned_step_sees_the_system_path_and_none_of_the_removed_variables() {
    if std::env::var_os(STEP_ENV_CHILD).is_none() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "adapters::run::tests::a_spawned_step_sees_the_system_path_and_none_of_the_removed_variables",
                "--nocapture",
            ])
            .env(STEP_ENV_CHILD, "1")
            .env("PATH", "/nonexistent/leteo-bin:/usr/bin");
        for var in REMOVED_VARS {
            command.env(var, "/nonexistent/leteo-set");
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains("1 passed"), "{stdout}");
        return;
    }

    for var in REMOVED_VARS {
        assert!(std::env::var_os(var).is_some(), "{var} is not set");
    }
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = vec!["/usr/bin/env".to_owned()];

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(outcomes(&results), [StepOutcome::Done]);
    let lines: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            RunEvent::Line {
                stream: OutputStream::Stdout,
                line,
                ..
            } => Some(line.as_str()),
            _ => None,
        })
        .collect();
    // Only the lines checked, so a failure doesn't print the whole environment.
    let paths: Vec<_> = lines.iter().filter(|l| l.starts_with("PATH=")).collect();
    assert_eq!(paths, [&"PATH=/usr/bin"]);
    for var in REMOVED_VARS {
        let prefix = format!("{var}=");
        let inherited: Vec<_> = lines.iter().filter(|l| l.starts_with(&prefix)).collect();
        assert!(inherited.is_empty(), "{inherited:?}");
    }
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"keep");
}

/// A fingerprint other than `actual`.
fn other_than(actual: Fingerprint) -> Fingerprint {
    if actual.to_string() == "0000000000000000" {
        "0000000000000001"
    } else {
        "0000000000000000"
    }
    .parse()
    .unwrap()
}

#[test]
fn a_plan_whose_fingerprint_differs_from_the_reviewed_one_is_refused_and_deletes_nothing() {
    let root = fixture();
    let path = root.join("home/a/target");
    tree(&path);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let actual = reviewed(&session, std::slice::from_ref(&path));
    let other = other_than(actual);
    let runs = RunSession::default();
    let mut events = Vec::new();

    let refused = start(
        runs.begin(&session).unwrap(),
        &session,
        std::slice::from_ref(&path),
        &[],
        other,
        &[],
        None,
        &mut |event| events.push(event),
    );

    match refused {
        Err(RunError::Plan(PlanError::FingerprintMismatch {
            reviewed,
            actual: rebuilt,
        })) => {
            assert_eq!(reviewed, other);
            assert_eq!(rebuilt, actual);
        }
        other => panic!("expected a fingerprint mismatch, got {other:?}"),
    }
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"keep");
    // The refused Run freed both slots.
    assert!(runs.begin(&session).is_ok());
}

#[test]
fn a_run_with_a_protected_path_is_refused_whole_before_any_step_starts() {
    let root = fixture();
    let home = root.join("home");
    let ordinary = home.join("a/target");
    tree(&ordinary);
    tree(&home.join(".ssh"));
    // `<root>/link` is home, so `<root>/link/.ssh` is home's `.ssh`.
    std::os::unix::fs::symlink(&home, root.join("link")).unwrap();
    let keys = root.join("link/.ssh");
    let session = ScanSession::default();
    // The ordinary Item is larger, so its Step comes first in the Plan.
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&ordinary, 2048), item(&keys, 10)],
        )],
    ));
    let selection = [ordinary.clone(), keys.clone()];
    let (_, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
    assert_eq!(
        plan.steps()[0].item_paths(),
        std::slice::from_ref(&ordinary)
    );
    let mut events = Vec::new();

    let refused = start(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &selection,
        &[],
        plan.fingerprint(),
        &[],
        None,
        &mut |event| events.push(event),
    );

    match &refused {
        Err(
            error @ RunError::Protected {
                step,
                path,
                resolved,
                ..
            },
        ) => {
            assert_eq!(*step, plan.steps()[1].id());
            assert_eq!(*path, keys);
            assert_eq!(*resolved, fs::canonicalize(home.join(".ssh")).unwrap());
            assert_eq!(
                error.to_string(),
                format!(
                    "Step {} would remove the protected path {}, so the Run was refused",
                    step.get(),
                    keys.display()
                )
            );
        }
        other => panic!("expected a protected path, got {other:?}"),
    }
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(fs::read(ordinary.join("keep")).unwrap(), b"keep");
    assert_eq!(fs::read(home.join(".ssh/keep")).unwrap(), b"keep");
}

/// A stored Scan of `root` with one Item at `path`, which is made a tree.
fn scan_of_one_item(root: &Path, path: &Path) -> ScanSession {
    tree(path);
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category("test", vec![item(path, 10)])],
    ));
    session
}

#[test]
fn preflight_rejects_an_item_under_a_user_protected_path() {
    let root = fixture();
    let entry = root.join("home/work");
    let path = entry.join("a/target");
    let session = scan_of_one_item(&root, &path);

    assert_eq!(
        preflight_one_protecting(
            &session,
            std::slice::from_ref(&path),
            std::slice::from_ref(&entry)
        ),
        PreflightResult::Protected {
            path: path.clone(),
            resolved: fs::canonicalize(&path).unwrap(),
            protected: Protected::User {
                protected_path: entry,
            },
        },
    );
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"keep");
}

#[test]
fn preflight_rejects_an_item_that_holds_a_user_protected_path() {
    let root = fixture();
    let path = root.join("home/a/target");
    let entry = path.join("notes");
    let session = scan_of_one_item(&root, &path);
    tree(&entry);

    assert_eq!(
        preflight_one_protecting(
            &session,
            std::slice::from_ref(&path),
            std::slice::from_ref(&entry)
        ),
        PreflightResult::Protected {
            path: path.clone(),
            resolved: fs::canonicalize(&path).unwrap(),
            protected: Protected::User {
                protected_path: entry.clone(),
            },
        },
    );
    assert_eq!(fs::read(entry.join("keep")).unwrap(), b"keep");
}

/// A grouped Item at `path` from `detector`, whose `rm` removes only
/// `operands`, as the `~/.cache` remainder and a `__pycache__` aggregate do.
fn grouped_item(detector: &'static str, path: &Path, operands: &[PathBuf]) -> Item {
    let mut argv: Vec<String> = ["rm", "-rf", "--one-file-system", "--"]
        .map(String::from)
        .to_vec();
    argv.extend(operands.iter().map(|operand| operand.display().to_string()));
    Item {
        detector,
        clean: CleanMethod::ToolCommand { argv },
        ..item(path, 10)
    }
}

/// A stored Scan of `root` with one grouped Item at `path` from `detector`
/// over `operands`, each made a tree.
fn scan_of_one_grouped_item(
    root: &Path,
    detector: &'static str,
    path: &Path,
    operands: &[PathBuf],
) -> ScanSession {
    operands.iter().for_each(|operand| tree(operand));
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category(
            "test",
            vec![grouped_item(detector, path, operands)],
        )],
    ));
    session
}

#[test]
fn a_pycache_aggregate_in_a_dotfiles_home_is_neither_protected_nor_held_by_home() {
    let root = fixture();
    let home = root.join("home");
    let pycache = home.join("bin/__pycache__");
    let notes = home.join("notes");
    tree(&notes);
    let session = scan_of_one_grouped_item(
        &root,
        python_pycache::DETECTOR.id,
        &home,
        std::slice::from_ref(&pycache),
    );
    let selection = [home.clone()];

    assert_eq!(preflight_one(&session, &selection), PreflightResult::Ok);

    // Someone working in home, beside the `__pycache__`, does not hold the
    // Step; someone working inside it does.
    let (_, steps, ctx, _) = reviewed_plan(
        &session,
        &selection,
        &[],
        reviewed(&session, &selection),
        &[],
    )
    .unwrap();
    let [step] = steps.as_slice() else {
        panic!("expected one Step, got {steps:?}");
    };
    let proc = root.join("proc");
    fake_process(&proc, 4242, "vim", &fs::canonicalize(&notes).unwrap());
    assert_eq!(
        in_use(step, &ProcCwds::read_from(&proc, ctx.own_pid)),
        PreflightResult::Ok
    );
    let inside = fs::canonicalize(&pycache).unwrap();
    fake_process(&proc, 4343, "python", &inside);
    assert_eq!(
        in_use(step, &ProcCwds::read_from(&proc, ctx.own_pid)),
        PreflightResult::InUse {
            pid: 4343,
            comm: "python".to_owned(),
            cwd: inside,
        },
    );

    let (report, _) = start_selection(&session, &selection, &mut |_| vec![None]);

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    assert!(!pycache.exists());
    assert_eq!(fs::read(notes.join("keep")).unwrap(), b"keep");
}

#[test]
fn a_pycache_aggregate_is_judged_by_its_operands_not_by_its_repository() {
    let root = fixture();
    let proj = root.join("home/proj");
    let operands = [proj.join("a/__pycache__"), proj.join("b/__pycache__")];
    let src = proj.join("src");
    tree(&src);
    let session = scan_of_one_grouped_item(&root, python_pycache::DETECTOR.id, &proj, &operands);
    let selection = [proj.clone()];

    // A protected path in the repository, beside every `__pycache__`.
    assert_eq!(
        preflight_one_protecting(&session, &selection, std::slice::from_ref(&src)),
        PreflightResult::Ok
    );

    // A protected path inside a listed `__pycache__` still refuses.
    let entry = operands[0].join("keep");
    assert_eq!(
        preflight_one_protecting(&session, &selection, std::slice::from_ref(&entry)),
        PreflightResult::Protected {
            path: operands[0].clone(),
            resolved: fs::canonicalize(&operands[0]).unwrap(),
            protected: Protected::User {
                protected_path: entry.clone(),
            },
        },
    );

    // The repository root is still checked as a path: gone is missing.
    fs::remove_dir_all(&proj).unwrap();
    assert_eq!(
        preflight_one(&session, &selection),
        PreflightResult::Missing { path: proj }
    );
}

#[test]
fn the_cache_remainder_is_judged_by_its_operands_not_by_dot_cache() {
    let root = fixture();
    let cache = root.join("home/.cache");
    let operands = [cache.join("a"), cache.join("b")];
    let kept = cache.join("kept");
    tree(&kept);
    let session = scan_of_one_grouped_item(&root, cache_remainder::ID, &cache, &operands);
    let selection = [cache.clone()];

    assert_eq!(
        preflight_one_protecting(&session, &selection, std::slice::from_ref(&kept)),
        PreflightResult::Ok
    );
    assert_eq!(
        preflight_one_protecting(&session, &selection, &operands[1..]),
        PreflightResult::Protected {
            path: operands[1].clone(),
            resolved: fs::canonicalize(&operands[1]).unwrap(),
            protected: Protected::User {
                protected_path: operands[1].clone(),
            },
        },
    );
}

#[test]
fn preflight_rejects_an_item_under_a_user_protected_path_stored_through_a_symlinked_ancestor() {
    let root = fixture();
    let home = root.join("home");
    let path = home.join("work/target");
    let session = scan_of_one_item(&root, &path);
    // `<root>/link` is home, so the entry as stored never names the Item's
    // path; only the entry as resolved now does.
    std::os::unix::fs::symlink(&home, root.join("link")).unwrap();
    let entry = root.join("link/work");

    assert_eq!(
        preflight_one_protecting(
            &session,
            std::slice::from_ref(&path),
            std::slice::from_ref(&entry)
        ),
        PreflightResult::Protected {
            path: path.clone(),
            resolved: fs::canonicalize(&path).unwrap(),
            protected: Protected::User {
                protected_path: entry,
            },
        },
    );
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"keep");
}

#[test]
fn preflight_passes_an_item_under_no_user_protected_path() {
    let root = fixture();
    let home = root.join("home");
    // `workbench` shares a string prefix with `work`, not a component; the
    // entry that is gone cannot be resolved and is checked as stored.
    let path = home.join("workbench/target");
    let session = scan_of_one_item(&root, &path);
    let entries = [home.join("work"), root.join("gone")];

    assert_eq!(
        preflight_one_protecting(&session, std::slice::from_ref(&path), &entries),
        PreflightResult::Ok
    );
    assert!(path.is_dir());
}

#[test]
fn preflight_reports_a_floor_directory_before_a_user_protected_path() {
    let root = fixture();
    let home = root.join("home");
    let path = home.join(".ssh/target");
    let session = scan_of_one_item(&root, &path);

    assert_eq!(
        preflight_one_protecting(&session, std::slice::from_ref(&path), &[home.join(".ssh")]),
        PreflightResult::Protected {
            path: path.clone(),
            resolved: fs::canonicalize(&path).unwrap(),
            protected: Protected::Floor {
                floor: home.join(".ssh"),
            },
        },
    );
}

#[test]
fn a_run_with_a_user_protected_item_is_refused_whole_before_any_step_starts() {
    let root = fixture();
    let home = root.join("home");
    let ordinary = home.join("a/target");
    let entry = home.join("work");
    let kept = entry.join("target");
    tree(&ordinary);
    tree(&kept);
    let session = ScanSession::default();
    // The ordinary Item is larger, so its Step comes first in the Plan.
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&ordinary, 2048), item(&kept, 10)],
        )],
    ));
    let selection = [ordinary.clone(), kept.clone()];
    let (_, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
    assert_eq!(
        plan.steps()[0].item_paths(),
        std::slice::from_ref(&ordinary)
    );
    let runs = RunSession::default();
    let mut events = Vec::new();

    let refused = start(
        runs.begin(&session).unwrap(),
        &session,
        &selection,
        &[],
        plan.fingerprint(),
        std::slice::from_ref(&entry),
        None,
        &mut |event| events.push(event),
    );

    match refused {
        Err(RunError::Protected {
            step,
            path,
            protected: Protected::User { protected_path },
            ..
        }) => {
            assert_eq!(step, plan.steps()[1].id());
            assert_eq!(path, kept);
            assert_eq!(protected_path, entry);
        }
        other => panic!("expected a user-protected path, got {other:?}"),
    }
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(fs::read(ordinary.join("keep")).unwrap(), b"keep");
    assert_eq!(fs::read(kept.join("keep")).unwrap(), b"keep");
    // The refused Run freed both slots.
    assert!(runs.begin(&session).is_ok());
}
/// The fixed time [`start_selection`]'s clock reads, in Unix seconds.
const NOW: i64 = 1_791_470_430;

/// Settle seams for a Run that must not wait to settle: the clock stands
/// still and a sleep panics.
fn no_settle() -> Settle<'static> {
    Settle {
        // Both closures capture nothing, so leaking them allocates nothing.
        elapsed: Box::leak(Box::new(|| Duration::ZERO)),
        sleep: Box::leak(Box::new(|_| {
            panic!("a Run that does not settle never sleeps")
        })),
        open_files: Box::leak(Box::new(OpenFdScan::default)),
        snapper_subvolumes: Box::leak(Box::new(|| None)),
    }
}

/// The fake Volume's size: a fake reading of `avail` bytes uses the rest.
const FAKE_SIZE: u64 = 1 << 40;

/// A fake `df` reading of `avail` available bytes on a Volume of
/// [`FAKE_SIZE`] with no reserved blocks, so gained from used is the change
/// in `avail`.
fn df_of(avail: u64) -> DfReading {
    DfReading {
        avail_bytes: avail,
        used_bytes: FAKE_SIZE - avail,
    }
}

/// `readings` of available bytes as fake `df` readings; see [`df_of`].
fn df_all(readings: Vec<Option<u64>>) -> Vec<Option<DfReading>> {
    readings.into_iter().map(|r| r.map(df_of)).collect()
}

/// Runs the reviewed Plan for `selection` in `session`, reading the
/// available bytes on the touched mount targets through `read_avail` and the
/// time as [`NOW`]. A btrfs Run settles on [`start_faked`]'s fake clock.
fn start_selection(
    session: &ScanSession,
    selection: &[PathBuf],
    read_avail: &mut dyn FnMut(&[String]) -> Vec<Option<u64>>,
) -> (RunReport, Vec<RunEvent>) {
    let run = start_faked(session, selection, read_avail, None);
    (run.report, run.events)
}

/// What a Run started by [`start_faked`] or [`start_settling`] did.
struct Settled {
    /// The Run's report.
    report: RunReport,
    /// How many times the available bytes were read.
    reads: u32,
    /// How many times the Run slept.
    sleeps: u32,
    /// Every event the Run sent, in order.
    events: Vec<RunEvent>,
    /// Every RunRecord the Run recorded, in order.
    records: Vec<RunRecord>,
}

/// Runs the reviewed Plan for `selection` in `session` as
/// [`start_selection`] does, on a fake monotonic clock that only the fake
/// sleep advances, by exactly what it is asked to sleep, so no test really
/// waits. The Unix clock reads [`NOW`] plus that clock's whole seconds, so
/// a reading taken at elapsed `t` is measured at `NOW + t`. With `stop_at`, the Run is asked to stop once that clock reaches
/// it, through [`RunSession::stop`]; `Duration::ZERO` asks before the first
/// Step.
fn start_faked(
    session: &ScanSession,
    selection: &[PathBuf],
    read_avail: &mut dyn FnMut(&[String]) -> Vec<Option<u64>>,
    stop_at: Option<Duration>,
) -> Settled {
    let fingerprint = reviewed(session, selection);
    let runs = RunSession::default();
    let run = runs.begin(session).unwrap();
    if stop_at == Some(Duration::ZERO) {
        assert!(runs.stop());
    }
    let clock = Rc::new(Cell::new(Duration::ZERO));
    let mut reads = 0;
    let mut sleeps = 0;
    let mut events = Vec::new();
    let mut records = Vec::new();
    let report = start_reading(
        run,
        session,
        selection,
        &[],
        fingerprint,
        &[],
        &mut |targets| {
            reads += 1;
            df_all(read_avail(targets))
        },
        &mut || NOW + i64::try_from(clock.get().as_secs()).unwrap(),
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| {
            records.push(record.clone());
            Ok(())
        },
        Settle {
            elapsed: &mut || clock.get(),
            sleep: &mut |duration| {
                sleeps += 1;
                clock.set(clock.get() + duration);
                if stop_at.is_some_and(|at| clock.get() >= at) {
                    runs.stop();
                }
            },
            open_files: &mut OpenFdScan::default,
            snapper_subvolumes: &mut || None,
        },
        &mut |event| events.push(event),
    )
    .unwrap();
    Settled {
        report,
        reads,
        sleeps,
        events,
        records,
    }
}

/// [`start_faked`], with each reading of the available bytes the next of
/// `df`, then `None` once `df` is used up.
fn start_settling(
    session: &ScanSession,
    selection: &[PathBuf],
    df: Vec<Option<u64>>,
    stop_at: Option<Duration>,
) -> Settled {
    let mut df = df.into_iter();
    start_faked(
        session,
        selection,
        &mut |_| vec![df.next().flatten()],
        stop_at,
    )
}

/// A Scan session holding one 30-byte Item on a Volume of `fs_type` whose
/// every mount has `options` added, and that Item's path, which exists.
fn session_on(fs_type: &str, options: &[&str]) -> (ScanSession, PathBuf) {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let session = ScanSession::default();
    let mut last = last_scan(&root, vec![category("test", vec![item(&a, 30)])]);
    for volume in [&mut last.volume, &mut last.report.volume] {
        volume.fs_type = fs_type.into();
        for mount in &mut volume.mounts {
            mount
                .options
                .extend(options.iter().map(|o| (*o).to_owned()));
        }
    }
    session.store(last);
    (session, a)
}

/// The [`RunEvent::Settling`] events in `events`, as their reconciliation,
/// `settle_by`, `commit_secs` and `deadline_secs`.
fn settling(events: &[RunEvent]) -> Vec<(Reconciliation, i64, u64, u64)> {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::Settling {
                reconciliation,
                settle_by,
                commit_secs,
                deadline_secs,
            } => Some((
                reconciliation.clone(),
                *settle_by,
                *commit_secs,
                *deadline_secs,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn start_runs_the_reviewed_plan_and_reports_what_it_deleted() {
    let root = fixture();
    let [a, b] = ["a/target", "b/target"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&a, 10), item(&b, 20)])],
    ));
    // Each reading: the targets asked for and whether the Items were still
    // there.
    let mut readings = Vec::new();
    let mut avail = [1000, 1030].into_iter();

    // The Plan's own argv, `rm` by its bare name, found on the pinned PATH.
    let (report, events) = start_selection(&session, &[a.clone(), b.clone()], &mut |targets| {
        readings.push((targets.to_vec(), a.exists(), b.exists()));
        vec![avail.next()]
    });

    assert_eq!(
        outcomes(&report.steps),
        [StepOutcome::Done, StepOutcome::Done]
    );
    let reconciliation = &report.reconciliation;
    assert_eq!(reconciliation.deleted_bytes, 30);
    assert_eq!(reconciliation.avail_before_bytes, Some(1000));
    assert_eq!(reconciliation.avail_after_bytes, Some(1030));
    assert_eq!(reconciliation.gained_bytes, Some(30));
    assert_eq!(reconciliation.not_yet_returned_bytes, Some(0));
    assert_eq!(reconciliation.measured_at, NOW);
    assert!(!reconciliation.may_still_be_settling);
    assert!(!reconciliation.may_be_compressed);
    let targets = vec![root.display().to_string()];
    assert_eq!(
        readings,
        [(targets.clone(), true, true), (targets, false, false)],
        "read the Volume's one mount before the first Step and after the last"
    );
    assert!(!a.exists());
    assert!(!b.exists());
    assert_eq!(events.len(), 4, "{events:?}");
}

#[test]
fn a_failed_avail_reading_is_none_and_the_run_still_completes() {
    let root = fixture();
    let [a, b] = ["a/target", "b/target"].map(|name| root.join("home").join(name));
    tree(&a);
    tree(&b);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&a, 10), item(&b, 20)])],
    ));
    let mut calls = 0;

    let (report, _) = start_selection(&session, &[a.clone(), b.clone()], &mut |_| {
        calls += 1;
        vec![None]
    });

    assert_eq!(calls, 2);
    assert_eq!(
        outcomes(&report.steps),
        [StepOutcome::Done, StepOutcome::Done]
    );
    let reconciliation = &report.reconciliation;
    assert_eq!(reconciliation.deleted_bytes, 30);
    assert_eq!(reconciliation.avail_before_bytes, None);
    assert_eq!(reconciliation.avail_after_bytes, None);
    assert_eq!(reconciliation.gained_bytes, None);
    assert_eq!(reconciliation.not_yet_returned_bytes, None);
    assert!(!a.exists());
    assert!(!b.exists());
}

#[test]
fn only_the_after_reading_failing_keeps_the_before_one() {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let session = ScanSession::default();
    session.store(last_scan(&root, vec![category("test", vec![item(&a, 10)])]));
    let mut avail = [Some(500), None].into_iter();

    let (report, _) = start_selection(&session, std::slice::from_ref(&a), &mut |_| {
        vec![avail.next().flatten()]
    });

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    let reconciliation = &report.reconciliation;
    assert_eq!(reconciliation.deleted_bytes, 10);
    assert_eq!(reconciliation.avail_before_bytes, Some(500));
    assert_eq!(reconciliation.avail_after_bytes, None);
    assert_eq!(reconciliation.gained_bytes, None);
    assert_eq!(reconciliation.not_yet_returned_bytes, None);
}

#[test]
fn deleted_bytes_is_the_saturating_sum_of_the_done_steps_expected_bytes() {
    let root = fixture();
    let [big, small, gone] =
        ["big/target", "small/target", "gone/target"].map(|name| root.join("home").join(name));
    for path in [&big, &small, &gone] {
        tree(path);
    }
    let session = ScanSession::default();
    // One Category each, so no Category total overflows.
    session.store(last_scan(
        &root,
        vec![
            category("big", vec![item(&big, u64::MAX - 5)]),
            category("small", vec![item(&small, 10)]),
            category("gone", vec![item(&gone, 99)]),
        ],
    ));
    let selection = [big.clone(), small.clone(), gone.clone()];
    let fingerprint = reviewed(&session, &selection);
    // Gone between the review and the Run, so its Step is skipped.
    fs::remove_dir_all(&gone).unwrap();

    let report = start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &selection,
        &[],
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |_| Ok(()),
        no_settle(),
        &mut |_| {},
    )
    .unwrap();

    // Plan order is by size, largest first.
    assert_eq!(
        outcomes(&report.steps),
        [
            StepOutcome::Done,
            StepOutcome::Skipped {
                preflight: PreflightResult::Missing { path: gone },
            },
            StepOutcome::Done,
        ],
    );
    let deleted: Vec<u64> = report.steps.iter().map(|r| r.deleted_bytes).collect();
    assert_eq!(deleted, [u64::MAX - 5, 0, 10]);
    assert_eq!(report.reconciliation.deleted_bytes, u64::MAX);
    assert!(!big.exists());
    assert!(!small.exists());
}

#[test]
fn only_the_mounts_a_step_touches_are_read() {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let session = ScanSession::default();
    let mut last = last_scan(&root, vec![category("test", vec![item(&a, 10)])]);
    // A second mount of the same Volume, outside the fixture, that no Step
    // touches.
    let untouched = volume(&[Path::new("/leteo-untouched-mount")]).mounts;
    last.volume.mounts.extend(untouched.iter().cloned());
    last.report.volume.mounts.extend(untouched);
    session.store(last);
    let mut readings = Vec::new();

    let (report, _) = start_selection(&session, std::slice::from_ref(&a), &mut |targets| {
        readings.push(targets.to_vec());
        vec![Some(100)]
    });

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    let targets = vec![root.display().to_string()];
    assert_eq!(readings, [targets.clone(), targets]);
}

#[test]
fn a_done_gates_item_mount_is_among_the_df_targets() {
    let root = fixture();
    let var = root.join("var");
    let dumps = var.join("coredump");
    fs::create_dir_all(&dumps).unwrap();
    let session = ScanSession::default();
    let mut last = last_scan(&root, vec![category("test", vec![gate_item(&dumps, 20)])]);
    // A second mount of the same Volume holds the Gate's Item; the first
    // mount, `root`, no longer stands in for it.
    let nested = volume(&[&var]).mounts;
    last.volume.mounts.extend(nested.iter().cloned());
    last.report.volume.mounts.extend(nested);
    session.store(last);

    let (report, readings) = start_authenticating(&session, vec![dumps.clone()]);

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    assert_eq!(report.steps[0].deleted_bytes, 20);
    let targets = vec![var.display().to_string()];
    assert_eq!(readings, [targets.clone(), targets]);
}

#[test]
fn a_privileged_step_carries_its_op_and_no_argv() {
    let root = fixture();
    let dumps = root.join("coredump");
    let tree = root.join("home/a/target");
    fs::create_dir_all(&dumps).unwrap();
    fs::create_dir_all(&tree).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![gate_item(&dumps, 20), item(&tree, 10)],
        )],
    ));

    let (scan, plan) = plan_for_selection(&session, &[dumps.clone(), tree.clone()], &[]).unwrap();
    let steps: Vec<RunStep> = plan
        .steps()
        .iter()
        .map(|step| RunStep::of(step, &scan))
        .collect();

    let gate = steps.iter().find(|step| step.gated).unwrap();
    assert_eq!(gate.op, Some(PrivilegedOp::CoredumpClean));
    assert!(gate.argv.is_empty());
    let other = steps.iter().find(|step| !step.gated).unwrap();
    assert_eq!(other.op, None);
    assert!(!other.argv.is_empty());
}

#[test]
fn a_mount_target_on_a_device_the_scan_never_recorded_is_not_read() {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    // No path has this device: the fixture's is the only one the Volume's
    // one mount could have.
    let elsewhere = fs::symlink_metadata(&root).unwrap().dev().wrapping_add(1);
    let mut last = last_scan(&root, vec![category("test", vec![item(&a, 10)])]);
    for dev in last.item_devs.values_mut() {
        *dev = elsewhere;
    }
    let session = ScanSession::default();
    session.store(last);
    let mut readings: Vec<Vec<String>> = Vec::new();

    let (report, _) = start_selection(&session, std::slice::from_ref(&a), &mut |targets| {
        readings.push(targets.to_vec());
        vec![Some(1000); targets.len()]
    });

    assert!(
        readings.iter().all(Vec::is_empty),
        "df never measures another filesystem: {readings:?}"
    );
    assert!(matches!(
        outcomes(&report.steps)[..],
        [StepOutcome::Skipped {
            preflight: PreflightResult::DeviceChanged { .. },
        }]
    ));
    let reconciliation = &report.reconciliation;
    assert_eq!(reconciliation.avail_before_bytes, None);
    assert_eq!(reconciliation.avail_after_bytes, None);
    assert_eq!(reconciliation.gained_bytes, None);
    assert!(a.is_dir());
}

#[test]
fn only_targets_on_a_recorded_device_are_read_and_each_keeps_its_index() {
    let root = fixture();
    let dev = fs::symlink_metadata(&root).unwrap().dev();
    let gone = root.join("unmounted");
    let targets = [&gone, &root, &gone, &root].map(|t| t.display().to_string());
    let mut asked: Vec<Vec<String>> = Vec::new();

    let readings = read_on_volume(&targets, &BTreeSet::from([dev]), &mut |targets| {
        asked.push(targets.to_vec());
        vec![Some(1000), None]
    });

    assert_eq!(asked, [vec![root.display().to_string(); 2]]);
    assert_eq!(readings, [None, Some(1000), None, None]);
}

#[test]
fn a_reader_that_answers_short_leaves_the_rest_none() {
    let root = fixture();
    let dev = fs::symlink_metadata(&root).unwrap().dev();
    let targets = [&root, &root].map(|t| t.display().to_string());

    let readings = read_on_volume(&targets, &BTreeSet::from([dev]), &mut |_| vec![Some(7)]);

    assert_eq!(readings, [Some(7), None]);
}

#[test]
fn with_no_target_on_a_recorded_device_the_reader_is_never_called() {
    let root = fixture();
    let dev = fs::symlink_metadata(&root).unwrap().dev();
    let targets = [root.display().to_string()];

    let readings = read_on_volume(
        &targets,
        &BTreeSet::from([dev.wrapping_add(1)]),
        &mut |_| -> Vec<Option<u64>> { panic!("read a target the Scan never recorded") },
    );

    assert_eq!(readings, [None]);
}

/// Runs one Item on a scanned Volume of `fs_type` mounted with a 120 s
/// commit interval, and returns the report and how often avail was read.
fn run_on(fs_type: &str) -> (RunReport, u32) {
    run_with_options(fs_type, &[])
}

/// As [`run_on`], with `options` added to every mount after `commit=120`.
/// avail reads 1000 before and 1030 after, then fails.
fn run_with_options(fs_type: &str, options: &[&str]) -> (RunReport, u32) {
    let options: Vec<&str> = ["commit=120"].iter().chain(options).copied().collect();
    let (session, a) = session_on(fs_type, &options);
    let mut avail = [1000, 1030].into_iter();
    let mut calls = 0;

    let (report, _) = start_selection(&session, std::slice::from_ref(&a), &mut |_| {
        calls += 1;
        vec![avail.next()]
    });

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    assert!(!a.exists());
    (report, calls)
}

#[test]
fn a_run_on_btrfs_waits_to_settle_and_is_then_not_flagged_as_may_still_be_settling() {
    let started = Instant::now();

    let (report, calls) = run_on("btrfs");

    assert!(
        !report.reconciliation.may_still_be_settling,
        "a completed wait is final"
    );
    assert_eq!(calls, 2 + 26, "re-read every 5 s up to commit + 10 = 130 s");
    assert_eq!(
        report.reconciliation.avail_after_bytes,
        Some(1030),
        "the failed re-reads keep the last good reading"
    );
    assert_eq!(report.reconciliation.gained_bytes, Some(30));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the wait runs on the fake clock"
    );
}

#[test]
fn a_run_on_ext4_publishes_at_once_and_is_not_flagged_as_may_still_be_settling() {
    let (session, a) = session_on("ext4", &["commit=120"]);

    let run = start_settling(
        &session,
        std::slice::from_ref(&a),
        vec![Some(1000), Some(1030), Some(1060)],
        None,
    );

    assert_eq!(outcomes(&run.report.steps), [StepOutcome::Done]);
    assert_eq!(
        run.reads, 2,
        "read once before and once after, never re-read"
    );
    assert_eq!(run.sleeps, 0);
    assert!(settling(&run.events).is_empty(), "{:?}", run.events);
    assert!(!run.report.reconciliation.may_still_be_settling);
    assert_eq!(run.report.reconciliation.avail_after_bytes, Some(1030));
}

#[test]
fn a_run_on_btrfs_that_deleted_nothing_publishes_at_once() {
    let (session, a) = session_on("btrfs", &["commit=120"]);
    // Gone before the Run, so its Step deletes nothing.
    fs::remove_dir_all(&a).unwrap();

    let run = start_settling(
        &session,
        std::slice::from_ref(&a),
        vec![Some(1000), Some(1000), Some(1000)],
        None,
    );

    assert_eq!(run.report.reconciliation.deleted_bytes, 0);
    assert_eq!(run.reads, 2, "nothing to settle, so never re-read");
    assert_eq!(run.sleeps, 0);
    assert!(settling(&run.events).is_empty(), "{:?}", run.events);
    assert!(!run.report.reconciliation.may_still_be_settling);
}

#[test]
fn a_run_on_btrfs_without_a_before_reading_publishes_at_once() {
    let (session, a) = session_on("btrfs", &["commit=120"]);

    let run = start_settling(
        &session,
        std::slice::from_ref(&a),
        vec![None, Some(1030), Some(1060)],
        None,
    );

    assert_eq!(run.report.reconciliation.deleted_bytes, 30);
    assert_eq!(run.reads, 2, "nothing to compare with, so never re-read");
    assert_eq!(run.sleeps, 0);
    assert!(settling(&run.events).is_empty(), "{:?}", run.events);
    assert!(!run.report.reconciliation.may_still_be_settling);
    assert_eq!(run.report.reconciliation.avail_after_bytes, Some(1030));
}

#[test]
fn a_run_on_btrfs_with_changing_readings_settles_at_the_deadline() {
    let (session, a) = session_on("btrfs", &["commit=120"]);
    // Before, after at 0 s, then one re-read every 5 s up to 130 s, each
    // different, and more than the Run may read.
    let df: Vec<Option<u64>> = (0..40).map(|n| Some(1000 + 10 * n)).collect();
    let started = Instant::now();

    let run = start_settling(&session, std::slice::from_ref(&a), df, None);

    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the wait runs on the fake clock"
    );
    assert_eq!(run.reads, 2 + 26, "re-read at 5, 10, …, 130 s and no later");
    assert_eq!(run.sleeps, 130, "slept in slices of at most 1 s");
    let interim = settling(&run.events);
    // One for the first after reading, then one per re-read before 130 s.
    assert_eq!(interim.len(), 1 + 25);
    for (n, (reconciliation, settle_by, commit_secs, deadline_secs)) in (0u64..).zip(&interim) {
        assert!(reconciliation.may_still_be_settling, "event {n}");
        assert_eq!(
            reconciliation.avail_after_bytes,
            Some(1010 + 10 * n),
            "event {n} holds the reading at {} s",
            5 * n
        );
        assert_eq!(reconciliation.avail_before_bytes, Some(1000));
        assert_eq!(reconciliation.deleted_bytes, 30);
        assert_eq!(
            reconciliation.measured_at,
            NOW + 5 * i64::try_from(n).unwrap(),
            "event {n} is measured when its reading was taken"
        );
        assert_eq!(*settle_by, NOW + 130, "event {n}");
        assert_eq!((*commit_secs, *deadline_secs), (120, 130), "event {n}");
    }
    let final_reading = Some(1000 + 10 * 27);
    assert_eq!(
        run.report.reconciliation.avail_after_bytes, final_reading,
        "the reading taken at 130 s"
    );
    assert!(!run.report.reconciliation.may_still_be_settling);
    assert_eq!(
        run.report.reconciliation.measured_at,
        NOW + 130,
        "measured when the reading at 130 s was taken"
    );
    assert_eq!(run.records.len(), 1, "recorded once, after the wait");
    assert_eq!(
        run.records[0].reconciliation, run.report.reconciliation,
        "the record holds the final figures"
    );
}

/// The `avail_after_bytes` of each [`RunEvent::Settling`] in `events`.
fn settling_avail(events: &[RunEvent]) -> Vec<Option<u64>> {
    settling(events)
        .into_iter()
        .map(|(reconciliation, ..)| reconciliation.avail_after_bytes)
        .collect()
}

#[test]
fn a_run_on_btrfs_whose_readings_agree_at_and_after_the_commit_interval_publishes_after_the_second()
{
    let (session, a) = session_on("btrfs", &["commit=30"]);
    // Before, then the after readings at 0, 5, …, 40 s: the ones at 30 and
    // 35 s agree.
    let df = vec![
        Some(1000),
        Some(1010),
        Some(1015),
        Some(1020),
        Some(1025),
        Some(1030),
        Some(1035),
        Some(1040),
        Some(1040),
        Some(1050),
    ];

    let run = start_settling(&session, std::slice::from_ref(&a), df, None);

    assert_eq!(
        run.reads,
        2 + 7,
        "re-read at 5, 10, …, 35 s; the 35 s reading agrees with the 30 s one, so there is no 40 s read"
    );
    assert_eq!(run.sleeps, 35, "the fake clock stopped at 35 s");
    let reconciliation = &run.report.reconciliation;
    assert_eq!(
        reconciliation.avail_after_bytes,
        Some(1040),
        "the report holds the stable value"
    );
    assert_eq!(
        reconciliation.measured_at,
        NOW + 35,
        "measured when the agreeing reading was taken"
    );
    assert!(
        !reconciliation.may_still_be_settling,
        "a wait that ended on stable readings is final"
    );
    assert_eq!(
        settling_avail(&run.events),
        [1010, 1015, 1020, 1025, 1030, 1035, 1040].map(Some),
        "one interim event for the first after reading and one per re-read up to 30 s"
    );
}

#[test]
fn readings_that_agree_before_the_commit_interval_do_not_end_the_settle_wait() {
    let (session, a) = session_on("btrfs", &["commit=30"]);
    // The readings at 5 and 10 s agree, and so do the ones at 25 and 30 s,
    // but only one of the latter was taken a full interval in.
    let df = vec![
        Some(1000),
        Some(1010),
        Some(1020),
        Some(1020),
        Some(1030),
        Some(1040),
        Some(1050),
        Some(1050),
        Some(1060),
        Some(1070),
        Some(1080),
    ];

    let run = start_settling(&session, std::slice::from_ref(&a), df, None);

    assert_eq!(
        run.reads,
        2 + 8,
        "no early agreement ends the wait, so it re-reads up to the 40 s deadline"
    );
    assert_eq!(run.sleeps, 40, "the fake clock ran to the deadline");
    let reconciliation = &run.report.reconciliation;
    assert_eq!(
        reconciliation.avail_after_bytes,
        Some(1070),
        "the reading taken at the 40 s deadline"
    );
    assert_eq!(reconciliation.measured_at, NOW + 40);
    assert!(
        !reconciliation.may_still_be_settling,
        "a wait that reached its deadline is final"
    );
}

#[test]
fn a_failed_re_read_keeps_the_last_good_reading_and_never_agrees() {
    let (session, a) = session_on("btrfs", &["commit=30"]);
    // The re-reads at 10 s and at 30, 35 and 40 s fail; the deadline is 40 s.
    let df = vec![
        Some(1000),
        Some(1010),
        Some(1020),
        None,
        Some(1030),
        Some(1040),
        Some(1050),
        None,
        None,
        None,
        Some(1060),
    ];

    let run = start_settling(&session, std::slice::from_ref(&a), df, None);

    assert_eq!(
        run.reads,
        2 + 8,
        "the failed readings at 30 and 35 s do not agree, so the wait runs to 40 s"
    );
    let reconciliation = &run.report.reconciliation;
    assert_eq!(
        reconciliation.avail_after_bytes,
        Some(1050),
        "the failed reading at the deadline keeps the one taken at 25 s"
    );
    assert_eq!(
        reconciliation.measured_at,
        NOW + 25,
        "measured when the last good reading was taken"
    );
    assert!(
        !reconciliation.may_still_be_settling,
        "a wait that reached its deadline is final"
    );
    let interim = settling(&run.events);
    assert_eq!(
        interim
            .iter()
            .map(|(r, ..)| (r.avail_after_bytes, r.measured_at - NOW))
            .collect::<Vec<_>>(),
        [
            (Some(1010), 0),
            (Some(1020), 5),
            (Some(1020), 5),
            (Some(1030), 15),
            (Some(1040), 20),
            (Some(1050), 25),
            (Some(1050), 25),
            (Some(1050), 25),
        ],
        "each interim event after a failed re-read repeats the last good reading"
    );
}

#[test]
fn the_recorded_run_holds_the_same_final_reconciliation_as_the_report() {
    let (session, a) = session_on("btrfs", &["commit=30"]);
    let df = vec![
        Some(1000),
        Some(1010),
        Some(1015),
        Some(1020),
        Some(1025),
        Some(1030),
        Some(1035),
        Some(1040),
        Some(1040),
    ];

    let run = start_settling(&session, std::slice::from_ref(&a), df, None);

    assert_eq!(run.records.len(), 1, "recorded once, after the wait");
    let record = &run.records[0];
    assert_eq!(
        record.reconciliation, run.report.reconciliation,
        "the record holds the report's final figures"
    );
    assert_eq!(record.steps, run.report.steps);
    assert_eq!(record.started_at, NOW, "the Run started before any wait");
    assert_eq!(
        record.ended_at, run.report.reconciliation.measured_at,
        "the Run ends when its final reading is measured"
    );
    assert_eq!(
        record.ended_at,
        NOW + 35,
        "the final reading is the agreeing one at 35 s"
    );
}

#[test]
fn a_stop_during_the_settle_wait_ends_it_early_with_the_last_good_reading_flagged() {
    let (session, a) = session_on("btrfs", &["commit=120"]);
    let df = vec![Some(1000), Some(1010), Some(1020), None, Some(1040)];

    let run = start_settling(
        &session,
        std::slice::from_ref(&a),
        df,
        Some(Duration::from_secs(12)),
    );

    assert_eq!(run.reads, 2 + 2, "re-read at 5 and 10 s, then stopped");
    assert!(
        run.reads < 5,
        "fewer reads than the scripted sequence holds"
    );
    assert_eq!(
        run.sleeps, 12,
        "the Stop ends the wait within a slice, long before the 130 s deadline"
    );
    let reconciliation = &run.report.reconciliation;
    assert_eq!(
        reconciliation.avail_after_bytes,
        Some(1020),
        "the failed 10 s re-read keeps the one taken at 5 s"
    );
    assert_eq!(reconciliation.measured_at, NOW + 5);
    assert!(
        reconciliation.may_still_be_settling,
        "a wait cut short by a Stop may not have settled"
    );
    assert_eq!(
        settling(&run.events).len(),
        1 + 2,
        "one interim event for the first after reading and one per re-read"
    );
    assert_eq!(
        run.records[0].reconciliation, *reconciliation,
        "the record holds the flagged figures too"
    );
    assert_eq!(run.records[0].ended_at, NOW + 5);
}

#[test]
fn a_run_on_btrfs_without_a_commit_option_waits_at_most_forty_seconds() {
    let (session, a) = session_on("btrfs", &[]);
    let df: Vec<Option<u64>> = (0..20).map(|n| Some(1000 + 10 * n)).collect();

    let run = start_settling(&session, std::slice::from_ref(&a), df, None);

    assert_eq!(
        run.reads,
        2 + 8,
        "the default 30 s commit interval plus 10 s: re-read at 5, 10, …, 40 s"
    );
    assert_eq!(run.sleeps, 40, "the fake clock ran to the 40 s deadline");
    assert_eq!(
        run.report.reconciliation.avail_after_bytes,
        Some(1000 + 10 * 9),
        "the reading taken at 40 s"
    );
    assert!(!run.report.reconciliation.may_still_be_settling);
    assert!(
        settling(&run.events)
            .iter()
            .all(|(_, settle_by, commit_secs, deadline_secs)| {
                (*settle_by, *commit_secs, *deadline_secs) == (NOW + 40, 30, 40)
            }),
        "every interim event names the default window"
    );
}

#[test]
fn a_run_on_compressed_btrfs_is_flagged_as_may_be_compressed() {
    for option in ["compress=zstd:3", "compress-force=zstd:1", "compress"] {
        let (report, _) = run_with_options("btrfs", &[option]);

        assert!(report.reconciliation.may_be_compressed, "{option}");
        assert_eq!(report.reconciliation.deleted_bytes, 30, "{option}");
        assert_eq!(report.reconciliation.gained_bytes, Some(30), "{option}");
    }
}

#[test]
fn a_run_on_btrfs_without_compression_is_not_flagged_as_may_be_compressed() {
    let (report, _) = run_on("btrfs");
    assert!(!report.reconciliation.may_be_compressed);

    let (report, _) = run_with_options("btrfs", &["compress=no"]);
    assert!(!report.reconciliation.may_be_compressed);
}

#[test]
fn a_compress_option_off_btrfs_is_not_flagged_as_may_be_compressed() {
    let (report, _) = run_with_options("ext4", &["compress=zstd"]);
    assert!(!report.reconciliation.may_be_compressed);
}

#[test]
fn a_second_run_is_refused_while_one_holds_the_slot() {
    let runs = RunSession::default();
    let scans = ScanSession::default();
    let held = runs.begin(&scans).unwrap();

    assert!(matches!(runs.clone().begin(&scans), Err(RunError::Busy)));
    assert_eq!(RunError::Busy.to_string(), "a Run is already running");
    drop(held);
    assert!(runs.begin(&scans).is_ok());
}

#[test]
fn a_run_is_refused_while_a_scan_holds_the_scan_slot_and_nothing_is_spawned() {
    let root = fixture();
    let path = root.join("home/a/target");
    tree(&path);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&path, 10)])],
    ));
    let runs = RunSession::default();
    let scan = session.begin().unwrap();

    assert!(matches!(runs.begin(&session), Err(RunError::ScanRunning)));
    assert_eq!(
        RunError::ScanRunning.to_string(),
        "a Scan is running, so a Run cannot start"
    );
    assert!(!runs.stop(), "the refused Run took no slot");
    assert!(!scan.cancel_flag().load(Ordering::Relaxed));
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"keep");
    drop(scan);
    assert!(runs.begin(&session).is_ok());
}

#[test]
fn a_scan_is_refused_as_busy_while_a_run_holds_the_slots() {
    let runs = RunSession::default();
    let scans = ScanSession::default();
    let run = runs.begin(&scans).unwrap();

    assert!(matches!(scans.clone().begin(), Err(ScanError::Busy)));
    drop(run);
    assert!(scans.begin().is_ok());
}

#[test]
fn cancel_scan_during_a_run_does_not_stop_it() {
    let root = fixture();
    let [w, x] = ["w", "x"].map(|name| root.join("home").join(name));
    tree(&w);
    tree(&x);
    let (steps, ctx) = run_steps(&root, &[w, x.clone()]);
    let runs = RunSession::default();
    let scans = ScanSession::default();
    let run = runs.begin(&scans).unwrap();
    let canceller = scans.clone();

    let (results, _) = stop_while_first_runs(
        &["/usr/bin/sleep", "0.5"],
        steps,
        ctx,
        move || {
            canceller.cancel();
        },
        run,
        Duration::from_millis(100),
    );

    assert_eq!(outcomes(&results), [StepOutcome::Done, StepOutcome::Done]);
    assert!(!x.exists());
    assert!(
        scans.begin().is_ok(),
        "the Run returned, so the slot is free"
    );
}

/// Executes `steps` on a new thread with `handle` as their stop handle,
/// the first Step's argv set to `argv`, and calls `stop` `wait` after that
/// Step has started; returns how each Step ended and how long the Run took.
fn stop_while_first_runs(
    argv: &[&str],
    mut steps: Vec<RunStep>,
    ctx: PreflightContext,
    stop: impl FnOnce() + Send + 'static,
    handle: impl AsRef<StopHandle> + Send + 'static,
    wait: Duration,
) -> (Vec<StepResult>, Duration) {
    steps[0].argv = argv.iter().map(|&a| a.to_owned()).collect();
    stop_once_first_started(steps, ctx, stop, handle, wait)
}

/// Executes `steps` on a new thread with `handle` as their stop handle,
/// and calls `stop` `wait` after the first Step has started; returns how
/// each Step ended and how long the Run took.
fn stop_once_first_started(
    steps: Vec<RunStep>,
    ctx: PreflightContext,
    stop: impl FnOnce() + Send + 'static,
    handle: impl AsRef<StopHandle> + Send + 'static,
    wait: Duration,
) -> (Vec<StepResult>, Duration) {
    let first = steps[0].id;
    let (sender, events) = mpsc::channel();
    let started = Instant::now();
    let run = thread::spawn(move || {
        let results = execute(
            &steps,
            &ctx,
            handle.as_ref(),
            &mut Gates {
                wait: &GateWait::default(),
                helper_installed: &mut || true,
                launch: &mut no_launch,
            },
            &mut root_on_disk,
            &mut |_| None,
            &mut |event| {
                let _ = sender.send(event);
            },
        );
        (results, started.elapsed())
    });
    loop {
        let event = events.recv_timeout(Duration::from_secs(10)).unwrap();
        if event == (RunEvent::StepStarted { step: first }) {
            break;
        }
    }
    thread::sleep(wait);
    stop();
    run.join().unwrap()
}

#[test]
fn stop_run_marks_the_running_step_stopped_and_the_rest_not_run() {
    let root = fixture();
    let [w, x, y] = ["w", "x", "y"].map(|name| root.join("home").join(name));
    for path in [&w, &x, &y] {
        tree(path);
    }
    let (steps, ctx) = run_steps(&root, &[w.clone(), x.clone(), y.clone()]);
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    let stopper = runs.clone();

    let (results, elapsed) = stop_while_first_runs(
        &["/usr/bin/sleep", "30"],
        steps,
        ctx,
        move || assert!(stopper.stop()),
        run,
        Duration::ZERO,
    );

    let stopped = NotRunReason::Stopped;
    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::Stopped,
            StepOutcome::NotRun {
                reason: stopped.clone()
            },
            StepOutcome::NotRun { reason: stopped },
        ]
    );
    assert!(results.iter().all(|r| r.deleted_bytes == 0), "{results:?}");
    assert!(x.join("keep").exists());
    assert!(y.join("keep").exists());
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    assert!(!runs.stop(), "the Run returned, so its slot is free");
}

/// A Run's guard lent to its executing thread, and dropped with it.
impl AsRef<StopHandle> for RunGuard {
    fn as_ref(&self) -> &StopHandle {
        self.stop_handle()
    }
}

#[test]
fn a_stopped_step_that_ignores_sigterm_is_killed_after_the_grace() {
    let root = fixture();
    let [w, x] = ["w", "x"].map(|name| root.join("home").join(name));
    tree(&w);
    tree(&x);
    let (steps, ctx) = run_steps(&root, &[w, x.clone()]);
    let handle = std::sync::Arc::new(StopHandle::with_grace(Duration::from_millis(300)));
    let stopper = std::sync::Arc::clone(&handle);

    // `env` sets SIGTERM ignored, and `sleep` keeps it across exec: no shell.
    let (results, elapsed) = stop_while_first_runs(
        &[
            "/usr/bin/env",
            "--ignore-signal=TERM",
            "/usr/bin/sleep",
            "30",
        ],
        steps,
        ctx,
        move || stopper.request(),
        handle,
        // Long enough for `env` to have ignored SIGTERM before it is sent.
        Duration::from_millis(500),
    );

    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::Stopped,
            StepOutcome::NotRun {
                reason: NotRunReason::Stopped
            },
        ]
    );
    assert!(x.join("keep").exists());
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

/// A Move of a 64 KiB file, `root/home/vm/disk.img`, into the existing
/// folder `root/disk2`, with the context it runs in: the target on another
/// device than the source, with room; see [`on_another_device`]. Returns
/// the source, its bytes, the Step and the context.
fn a_move_to_run(root: &Path) -> (PathBuf, Vec<u8>, RunStep, PreflightContext) {
    let source = root.join("home/vm/disk.img");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    let bytes: Vec<u8> = (0..64 * 1024u32).map(|n| (n % 251) as u8).collect();
    fs::write(&source, &bytes).unwrap();
    let target = root.join("disk2");
    fs::create_dir(&target).unwrap();
    let (step, ctx) = move_step(root, &source, &target, &[]);
    (source, bytes, step, on_another_device(ctx))
}

/// The destination of `step`, a Move Step.
fn destination_of(step: &RunStep) -> PathBuf {
    step.moving.as_ref().unwrap().destination.clone()
}

#[test]
fn a_move_copies_syncs_verifies_then_removes_the_source() {
    let root = fixture();
    let (source, bytes, step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);

    let (results, events) = execute_all(std::slice::from_ref(&step), &ctx);

    assert_eq!(outcomes(&results), [StepOutcome::Done], "{events:?}");
    assert_eq!(results[0].deleted_bytes, step.expected_bytes);
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert!(!source.exists());
    let started = events
        .iter()
        .filter(|e| **e == RunEvent::StepStarted { step: step.id })
        .count();
    assert_eq!(started, 1, "one Step, however many commands it runs");
}

#[test]
fn a_move_whose_copy_does_not_verify_keeps_the_source_and_the_destination() {
    let root = fixture();
    let (source, bytes, mut step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    // The seam: the sync stage alters the copy, so the real `cmp` that
    // follows finds it differs.
    let dst = destination.display().to_string();
    step.moving.as_mut().unwrap().argvs[1] = ["truncate", "--size=1", "--", &dst]
        .map(str::to_owned)
        .to_vec();

    let (results, events) = execute_all(std::slice::from_ref(&step), &ctx);

    assert_eq!(
        outcomes(&results),
        [StepOutcome::MoveFailed {
            stage: MoveStage::Verify,
            exit_code: Some(1),
            signal: None,
            stderr_tail: Vec::new(),
            destination: destination.clone(),
        }],
        "{events:?}"
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert_eq!(fs::read(&source).unwrap(), bytes, "rm never ran");
    assert_eq!(
        fs::read(&destination).unwrap(),
        &bytes[..1],
        "left as it is"
    );
}

#[test]
fn a_move_whose_copy_fails_keeps_the_source_and_runs_nothing_after_it() {
    use std::os::unix::fs::PermissionsExt;

    let root = fixture();
    let (source, bytes, step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    let target = destination.parent().unwrap().to_path_buf();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(target.join("probe"), b"").is_ok() {
        // Running as root, or with a capability that ignores the mode.
        eprintln!("skipped: an unwritable folder is writable here");
        return;
    }

    let (results, events) = execute_all(std::slice::from_ref(&step), &ctx);
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

    match &results[0].outcome {
        StepOutcome::MoveFailed {
            stage,
            exit_code,
            stderr_tail,
            destination: reported,
            ..
        } => {
            assert_eq!(*stage, MoveStage::Copy);
            assert_eq!(*exit_code, Some(1));
            assert!(!stderr_tail.is_empty(), "cp says why");
            assert_eq!(*reported, destination);
        }
        other => panic!("{other:?} {events:?}"),
    }
    assert_eq!(results[0].deleted_bytes, 0);
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert!(!destination.exists());
}

/// How `step`, a Move Step whose preflight already passed, ends when its
/// real argvs run now, with nothing preflighted again: as when its
/// destination was planted after preflight.
fn run_move_now(step: &RunStep, ctx: &PreflightContext) -> (StepOutcome, Vec<RunEvent>) {
    let mut events = Vec::new();
    let outcome = run_move(
        step.id,
        step.moving.as_ref().unwrap(),
        ctx,
        &MountPoints::read(ctx, &mut root_on_disk),
        &StopHandle::default(),
        &mut |event| events.push(event),
    );
    (outcome, events)
}

#[test]
fn a_move_whose_destination_became_a_symlink_to_the_source_after_preflight_keeps_the_source() {
    let root = fixture();
    let (source, bytes, step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    assert_eq!(preflight_moving(&step, &ctx), PreflightResult::Ok);
    // Planted once preflight passed: `cp --no-clobber` skips it, and `cmp`
    // would follow it and compare the source with itself.
    std::os::unix::fs::symlink(&source, &destination).unwrap();

    let (outcome, events) = run_move_now(&step, &ctx);

    match &outcome {
        StepOutcome::MoveFailed {
            stage,
            destination: reported,
            ..
        } => {
            assert_eq!(*stage, MoveStage::Copy);
            assert_eq!(*reported, destination);
        }
        other => panic!("{other:?} {events:?}"),
    }
    assert_eq!(fs::read(&source).unwrap(), bytes, "rm never ran");
    assert_eq!(
        fs::read_link(&destination).unwrap(),
        source,
        "left as it is"
    );
}

#[test]
fn a_move_whose_destination_was_planted_after_preflight_keeps_the_source_whatever_cp_n_exits() {
    let root = fixture();
    let (source, bytes, step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    assert_eq!(preflight_moving(&step, &ctx), PreflightResult::Ok);
    fs::write(&destination, b"someone else's file").unwrap();

    let (outcome, events) = run_move_now(&step, &ctx);

    // `cp --no-clobber` skipping it exits 0 on coreutils 8.32 and 9.5 on,
    // 1 on 9.2 to 9.4: either way the source stays.
    match &outcome {
        StepOutcome::MoveFailed {
            stage,
            destination: reported,
            ..
        } => {
            assert!(
                matches!(stage, MoveStage::Copy | MoveStage::Verify),
                "{stage:?}"
            );
            assert_eq!(*reported, destination);
        }
        other => panic!("{other:?} {events:?}"),
    }
    assert_eq!(fs::read(&source).unwrap(), bytes, "rm never ran");
    assert_eq!(fs::read(&destination).unwrap(), b"someone else's file");
}

#[test]
fn a_move_whose_copy_is_swapped_for_a_symlink_to_the_source_after_copy_keeps_the_source() {
    let root = fixture();
    let (source, bytes, mut step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    // The seam: the sync stage swaps the checked copy for a symlink to the
    // source, so the real `cmp` that follows compares the source with
    // itself and exits 0.
    let [src, dst] = [&source, &destination].map(|p| p.display().to_string());
    step.moving.as_mut().unwrap().argvs[1] = [
        "ln",
        "--symbolic",
        "--force",
        "--no-target-directory",
        "--",
        &src,
        &dst,
    ]
    .map(str::to_owned)
    .to_vec();

    let (results, events) = execute_all(std::slice::from_ref(&step), &ctx);

    match &results[0].outcome {
        StepOutcome::MoveFailed {
            stage,
            exit_code,
            stderr_tail,
            destination: reported,
            ..
        } => {
            assert_eq!(*stage, MoveStage::Verify);
            assert_eq!(*exit_code, None, "cmp exited 0; Leteo's check failed it");
            assert_eq!(stderr_tail.len(), 1);
            assert!(stderr_tail[0].contains(&dst), "{stderr_tail:?}");
            assert_eq!(*reported, destination);
        }
        other => panic!("{other:?} {events:?}"),
    }
    assert_eq!(results[0].deleted_bytes, 0);
    assert_eq!(fs::read(&source).unwrap(), bytes, "rm never ran");
    assert_eq!(
        fs::read_link(&destination).unwrap(),
        source,
        "left as it is"
    );
}

#[test]
fn a_stop_during_a_move_keeps_the_source_and_runs_nothing_after_the_stage() {
    let root = fixture();
    let (source, bytes, mut step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    // The seam: the verify stage runs long, under an argument no other
    // process has, so the stop is sent once copy and sync are done.
    let tag = format!("0.{}", std::process::id());
    step.moving.as_mut().unwrap().argvs[2] = ["sleep", "30", &tag].map(str::to_owned).to_vec();
    let handle = Arc::new(StopHandle::with_grace(Duration::from_millis(300)));
    let stopper = Arc::clone(&handle);

    let (results, elapsed) = stop_once_first_started(
        vec![step],
        ctx,
        move || {
            assert!(eventually(|| !pids_with_arg(&tag).is_empty()));
            stopper.request();
        },
        handle,
        Duration::ZERO,
    );

    assert_eq!(
        outcomes(&results),
        [StepOutcome::MoveStopped {
            stage: MoveStage::Verify,
            destination: destination.clone(),
        }]
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert_eq!(fs::read(&source).unwrap(), bytes, "rm never ran");
    assert_eq!(
        fs::read(&destination).unwrap(),
        bytes,
        "left, never deleted"
    );
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

/// A Move whose remove stage is a long `sleep` under `tag`, an argument no
/// other process has, stopped while it runs once `before_stop` has run on
/// the source: its results, the Step, its source, its bytes and its
/// destination, which is never deleted.
fn stop_a_move_during_remove(
    tag: &str,
    before_stop: impl FnOnce(&Path) + Send + 'static,
) -> (Vec<StepResult>, RunStep, PathBuf, Vec<u8>, PathBuf) {
    let root = fixture();
    let (source, bytes, mut step, ctx) = a_move_to_run(&root);
    let destination = destination_of(&step);
    // The seam: the stop is sent once copy, sync and verify are done.
    step.moving.as_mut().unwrap().argvs[3] = ["sleep", "30", tag].map(str::to_owned).to_vec();
    let handle = Arc::new(StopHandle::with_grace(Duration::from_millis(300)));
    let stopper = Arc::clone(&handle);
    let (tag, unlinked) = (tag.to_owned(), source.clone());

    let (results, elapsed) = stop_once_first_started(
        vec![step.clone()],
        ctx,
        move || {
            assert!(eventually(|| !pids_with_arg(&tag).is_empty()));
            before_stop(&unlinked);
            stopper.request();
        },
        handle,
        Duration::ZERO,
    );

    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    assert_eq!(
        fs::read(&destination).unwrap(),
        bytes,
        "left, never deleted"
    );
    (results, step, source, bytes, destination)
}

#[test]
fn a_stop_after_rm_removed_the_source_ends_the_move_done() {
    // As if `rm` had unlinked the source just before SIGTERM landed.
    let tag = format!("0.{}1", std::process::id());
    let (results, step, source, _, _) =
        stop_a_move_during_remove(&tag, |source| fs::remove_file(source).unwrap());

    assert_eq!(outcomes(&results), [StepOutcome::Done]);
    assert_eq!(results[0].deleted_bytes, step.expected_bytes);
    assert!(fs::symlink_metadata(&source).is_err());
}

#[test]
fn a_stop_during_rm_with_the_source_still_there_keeps_the_move_stopped() {
    let tag = format!("0.{}2", std::process::id());
    let (results, _, source, bytes, destination) = stop_a_move_during_remove(&tag, |_| {});

    assert_eq!(
        outcomes(&results),
        [StepOutcome::MoveStopped {
            stage: MoveStage::Remove,
            destination,
        }]
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert_eq!(fs::read(&source).unwrap(), bytes, "the source is kept");
}

/// The pids of the processes with `arg` among their arguments.
fn pids_with_arg(arg: &str) -> Vec<u32> {
    fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let cmdline = fs::read(entry.path().join("cmdline")).ok()?;
            cmdline
                .split(|&b| b == 0)
                .any(|a| a == arg.as_bytes())
                .then_some(pid)
        })
        .collect()
}

/// Waits up to 5 s for `done` to hold, polling; whether it did.
fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn a_stopped_step_takes_the_child_its_program_waits_on_with_it() {
    let root = fixture();
    let [w, x] = ["w", "x"].map(|name| root.join("home").join(name));
    tree(&w);
    tree(&x);
    let (steps, ctx) = run_steps(&root, &[w.clone(), x]);
    let handle = std::sync::Arc::new(StopHandle::default());
    let stopper = std::sync::Arc::clone(&handle);
    // A duration no other process has among its arguments.
    let duration = format!("30.{}", std::process::id());
    let wanted = duration.clone();
    let dir = w.display().to_string();

    // `find` runs `sleep` as its child and waits on it: no shell.
    let (results, elapsed) = stop_while_first_runs(
        &[
            "/usr/bin/find",
            &dir,
            "-maxdepth",
            "0",
            "-exec",
            "/usr/bin/sleep",
            &duration,
            ";",
        ],
        steps,
        ctx,
        move || {
            assert!(
                eventually(|| !pids_with_arg(&wanted).is_empty()),
                "the child never started"
            );
            stopper.request();
        },
        handle,
        Duration::ZERO,
    );

    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::Stopped,
            StepOutcome::NotRun {
                reason: NotRunReason::Stopped
            },
        ]
    );
    assert!(
        eventually(|| pids_with_arg(&duration).is_empty()),
        "the child outlived the stop: {:?}",
        pids_with_arg(&duration)
    );
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    assert_eq!(fs::read(w.join("keep")).unwrap(), b"keep");
}

#[test]
fn stop_with_no_run_running_returns_false_and_never_cancels_a_scan() {
    let runs = RunSession::default();
    assert!(!runs.stop());

    let scans = ScanSession::default();
    let scan = scans.begin().unwrap();
    assert!(!runs.stop());
    assert!(!scan.cancel_flag().load(Ordering::Relaxed));
    drop(scan);

    // A Scan cannot run beside a Run, so the one a stop could cancel is a
    // Scan that holds the slot once the Run returns.
    let run = runs.begin(&scans).unwrap();
    assert!(runs.stop());
    drop(run);
    assert!(!runs.stop());
    let scan = scans.begin().unwrap();
    assert!(!runs.stop());
    assert!(!scan.cancel_flag().load(Ordering::Relaxed));
    drop(scan);
    let next = runs.begin(&scans).unwrap();
    assert!(
        !next.stop_handle().is_requested(),
        "a later Run gets a fresh handle"
    );
}

/// The Step with id `n`.
fn step_id(n: u32) -> StepId {
    serde_json::from_value(n.into()).unwrap()
}

#[test]
fn answer_gate_with_no_run_running_is_refused() {
    let runs = RunSession::default();
    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(!runs.answer_gate(step_id(1), GateDecision::Authenticate));
}

#[test]
fn answer_gate_while_the_run_waits_on_no_step_is_refused() {
    let runs = RunSession::default();
    let _run = runs.begin(&ScanSession::default()).unwrap();
    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
}

#[test]
fn answer_gate_for_a_step_the_run_is_not_waiting_on_is_refused() {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    run.gate().begin_wait(step_id(2));

    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(!runs.answer_gate(step_id(3), GateDecision::Authenticate));
    assert_eq!(run.gate().take_decision(), None);
    assert!(runs.answer_gate(step_id(2), GateDecision::Skip));
}

#[test]
fn a_correct_first_answer_is_accepted_and_taken_once() {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    run.gate().begin_wait(step_id(1));
    assert_eq!(run.gate().take_decision(), None, "no answer yet");

    assert!(runs.answer_gate(step_id(1), GateDecision::Authenticate));
    assert_eq!(run.gate().take_decision(), Some(GateDecision::Authenticate));
    assert_eq!(run.gate().take_decision(), None, "taken once");
}

#[test]
fn a_second_answer_to_the_same_wait_is_refused() {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    run.gate().begin_wait(step_id(1));

    assert!(runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(!runs.answer_gate(step_id(1), GateDecision::Authenticate));
    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
    assert_eq!(run.gate().take_decision(), Some(GateDecision::Skip));
    assert!(
        !runs.answer_gate(step_id(1), GateDecision::Authenticate),
        "taking the answer does not reopen the wait"
    );
    assert_eq!(run.gate().take_decision(), None);
}

#[test]
fn an_ended_wait_refuses_answers_and_the_next_wait_takes_one() {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    run.gate().begin_wait(step_id(1));
    run.gate().end_wait();
    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));

    run.gate().begin_wait(step_id(2));
    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(runs.answer_gate(step_id(2), GateDecision::Skip));
    assert_eq!(run.gate().take_decision(), Some(GateDecision::Skip));
}

#[test]
fn answer_gate_after_the_run_ended_is_refused() {
    let runs = RunSession::default();
    let scans = ScanSession::default();
    let run = runs.begin(&scans).unwrap();
    run.gate().begin_wait(step_id(1));
    drop(run);

    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(!runs.answer_gate(step_id(1), GateDecision::Authenticate));
    let next = runs.begin(&scans).unwrap();
    assert!(
        !runs.answer_gate(step_id(1), GateDecision::Skip),
        "a later Run starts with no wait"
    );
    assert_eq!(next.gate().take_decision(), None);
}

#[test]
fn answer_gate_after_a_stop_was_requested_is_refused() {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    run.gate().begin_wait(step_id(1));
    assert!(runs.stop());

    assert!(!runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(!runs.answer_gate(step_id(1), GateDecision::Authenticate));
    assert_eq!(run.gate().take_decision(), None, "the wait is untouched");
}

#[test]
fn answer_gate_never_stops_the_run() {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    run.gate().begin_wait(step_id(1));

    assert!(runs.answer_gate(step_id(1), GateDecision::Skip));
    assert!(!run.stop_handle().is_requested());
    assert!(runs.stop());
    assert!(run.stop_handle().is_requested());
}

#[test]
fn a_stop_between_steps_marks_every_remaining_step_not_run_and_none_stopped() {
    let root = fixture();
    let [a, x, y] = ["a", "x", "y"].map(|name| root.join("home").join(name));
    for path in [&a, &x, &y] {
        tree(path);
    }
    let (mut steps, ctx) = run_steps(&root, &[a.clone(), x.clone(), y.clone()]);
    steps[0].argv = rm(&a);
    steps[1].argv = rm(&x);
    steps[2].argv = rm(&y);
    let first = steps[0].id;
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    let mut events = Vec::new();

    let results = execute(
        &steps,
        &ctx,
        run.stop_handle(),
        &mut Gates {
            wait: &GateWait::default(),
            helper_installed: &mut || true,
            launch: &mut no_launch,
        },
        &mut read_mountinfo,
        &mut |_| None,
        &mut |event| {
            if matches!(event, RunEvent::StepFinished { step, .. } if step == first) {
                assert!(runs.stop());
            }
            events.push(event);
        },
    );

    let stopped = StepOutcome::NotRun {
        reason: NotRunReason::Stopped,
    };
    assert_eq!(
        outcomes(&results),
        [StepOutcome::Done, stopped.clone(), stopped]
    );
    assert!(!a.exists());
    assert!(x.join("keep").exists());
    assert!(y.join("keep").exists());
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, RunEvent::StepStarted { .. }))
            .count(),
        1,
        "{events:?}"
    );
}

#[test]
fn a_stopped_run_still_takes_the_after_reading_once_its_steps_return() {
    let root = fixture();
    let [big, small] = ["big/target", "small/target"].map(|name| root.join("home").join(name));
    tree(&big);
    tree(&small);
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&big, 20), item(&small, 10)])],
    ));
    let selection = [big.clone(), small.clone()];
    let fingerprint = reviewed(&session, &selection);
    let runs = RunSession::default();
    // Each reading: the targets asked for and whether the Items were still
    // there.
    let mut readings = Vec::new();
    let mut avail = [1000, 1010].into_iter();
    let mut recorded = Vec::new();

    let report = start_reading(
        runs.begin(&session).unwrap(),
        &session,
        &selection,
        &[],
        fingerprint,
        &[],
        &mut |targets| {
            readings.push((targets.to_vec(), big.exists(), small.exists()));
            vec![avail.next().map(df_of)]
        },
        &mut || NOW,
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| {
            recorded.push(record.clone());
            Ok(())
        },
        no_settle(),
        &mut |event| {
            if matches!(event, RunEvent::StepFinished { .. }) {
                runs.stop();
            }
        },
    )
    .unwrap();

    // Plan order is by size, largest first.
    assert_eq!(
        outcomes(&report.steps),
        [
            StepOutcome::Done,
            StepOutcome::NotRun {
                reason: NotRunReason::Stopped,
            },
        ]
    );
    let targets = vec![root.display().to_string()];
    assert_eq!(
        readings,
        [(targets.clone(), true, true), (targets, false, true)],
        "read once before the first Step and once after the Stop"
    );
    let reconciliation = &report.reconciliation;
    assert_eq!(reconciliation.deleted_bytes, 20);
    assert_eq!(reconciliation.avail_before_bytes, Some(1000));
    assert_eq!(reconciliation.avail_after_bytes, Some(1010));
    assert_eq!(reconciliation.gained_bytes, Some(10));
    assert_eq!(reconciliation.not_yet_returned_bytes, Some(10));
    assert_eq!(reconciliation.measured_at, NOW);
    // A stopped Run is recorded as it ended.
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].steps, report.steps);
    assert_eq!(recorded[0].reconciliation, report.reconciliation);
    assert!(!runs.stop(), "the Run freed its slot once it returned");
    assert!(!big.exists());
    assert!(small.join("keep").exists());
}

/// A new session holding a Scan of `root` with one Item per name in
/// `names`, each a tree under `root/home`, the `n`th Item `n` KiB.
fn session_of(root: &Path, names: &[&str]) -> (ScanSession, Vec<PathBuf>) {
    let paths: Vec<PathBuf> = names
        .iter()
        .map(|name| root.join("home").join(name))
        .collect();
    for path in &paths {
        tree(path);
    }
    let session = ScanSession::default();
    session.store(last_scan(
        root,
        vec![category(
            "test",
            paths
                .iter()
                .zip(1..)
                .map(|(path, n)| item(path, n * 1024))
                .collect(),
        )],
    ));
    (session, paths)
}

/// Runs the reviewed Plan for `selection` in `session`, recording the
/// finished Run in the history under `data_dir`, with a clock that reads
/// `clock` in turn.
fn start_recording(
    session: &ScanSession,
    selection: &[PathBuf],
    data_dir: &Path,
    clock: [i64; 2],
) -> RunReport {
    let fingerprint = reviewed(session, selection);
    let mut clock = clock.into_iter();
    start_reading(
        RunSession::default().begin(session).unwrap(),
        session,
        selection,
        &[],
        fingerprint,
        &[],
        &mut |_| vec![Some(df_of(1000))],
        &mut || clock.next().unwrap(),
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| record_in(Some(data_dir), record),
        no_settle(),
        &mut |_| {},
    )
    .unwrap()
}

#[test]
fn a_finished_run_appends_one_history_line() {
    let root = fixture();
    let data_dir = fixture();
    let (session, paths) = session_of(&root, &["a/target", "b/target"]);
    let (_, plan) = plan_for_selection(&session, &paths, &[]).unwrap();
    let runs = RunSession::default();
    let mut clock = [100, 200].into_iter();
    let mut avail = [1000, 4072].into_iter();

    let report = start_reading(
        runs.begin(&session).unwrap(),
        &session,
        &paths,
        &[],
        plan.fingerprint(),
        &[],
        &mut |_| vec![avail.next().map(df_of)],
        &mut || clock.next().unwrap(),
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| {
            assert!(
                matches!(runs.begin(&session), Err(RunError::Busy)),
                "recorded while the Run still holds its slot"
            );
            run_history::append(&data_dir, record)
        },
        no_settle(),
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(
        outcomes(&report.steps),
        [StepOutcome::Done, StepOutcome::Done]
    );
    let bytes = fs::read(run_history::history_path(&data_dir)).unwrap();
    assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 1);
    assert_eq!(bytes.last(), Some(&b'\n'));
    let record: RunRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(record.schema_version, 1);
    assert_eq!(record.fingerprint, plan.fingerprint());
    assert_eq!(record.volume.uuid, volume(&[&root]).uuid);
    let planned: Vec<(StepId, &str, u64)> = record
        .planned_steps
        .iter()
        .map(|s| (s.step, s.display.as_str(), s.expected_bytes))
        .collect();
    let steps: Vec<(StepId, &str, u64)> = plan
        .steps()
        .iter()
        .map(|s| (s.id(), s.display(), s.expected_bytes()))
        .collect();
    assert_eq!(planned, steps);
    assert_eq!(record.steps, report.steps);
    assert_eq!(record.reconciliation, report.reconciliation);
    assert_eq!(record.reconciliation.deleted_bytes, 3072);
    assert_eq!(record.reconciliation.gained_bytes, Some(3072));
    assert_eq!(record.reconciliation.not_yet_returned_bytes, Some(0));
    assert_eq!(record.started_at, 100);
    assert_eq!(record.ended_at, 200);
    assert_eq!(record.reconciliation.measured_at, 200);
    // What a later pin check from History needs: the stored Scan's snapper
    // flag, the Volume's mounts and each done Step's Item paths.
    assert_eq!(record.snapper_configured, Some(false));
    assert_eq!(
        record.volume.mounts.as_ref().map(Vec::len),
        Some(volume(&[&root]).mounts.len())
    );
    let deleted: Vec<String> = plan
        .steps()
        .iter()
        .flat_map(|s| s.item_paths())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let recorded: Vec<String> = record
        .planned_steps
        .iter()
        .flat_map(|s| s.deleted_paths.clone().unwrap_or_default())
        .collect();
    assert_eq!(recorded, deleted);
}

#[test]
fn a_second_run_appends_a_second_history_line() {
    let root = fixture();
    let data_dir = fixture();
    let (session, paths) = session_of(&root, &["a/target", "b/target"]);
    let path = run_history::history_path(&data_dir);

    let first = start_recording(&session, &paths[..1], &data_dir, [100, 200]);
    let first_bytes = fs::read(&path).unwrap();
    let second = start_recording(&session, &paths[1..], &data_dir, [300, 400]);
    let bytes = fs::read(&path).unwrap();

    assert!(
        bytes.starts_with(&first_bytes),
        "the first line is unchanged"
    );
    let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], first_bytes.as_slice());
    let records: Vec<RunRecord> = lines
        .iter()
        .map(|line| {
            assert_eq!(line.last(), Some(&b'\n'));
            serde_json::from_slice(line).unwrap()
        })
        .collect();
    assert_eq!(records[0].steps, first.steps);
    assert_eq!(records[0].started_at, 100);
    assert_eq!(records[1].steps, second.steps);
    assert_eq!(records[1].started_at, 300);
    assert_ne!(records[0].id, records[1].id);
}

#[test]
fn a_refused_run_appends_no_history_line() {
    let root = fixture();
    let (session, paths) = session_of(&root, &["a/target", "work/target"]);
    let protected = root.join("home/work");
    let fingerprint = reviewed(&session, &paths);

    let refused = start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &paths,
        &[],
        fingerprint,
        std::slice::from_ref(&protected),
        &mut |_| unreachable!("a refused Run reads no available bytes"),
        &mut || unreachable!("a refused Run reads no clock"),
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |_| unreachable!("a refused Run writes no history"),
        no_settle(),
        &mut |_| unreachable!("a refused Run sends no event"),
    );

    assert!(
        matches!(refused, Err(RunError::Protected { .. })),
        "{refused:?}"
    );
    assert!(paths.iter().all(|path| path.join("keep").exists()));
}

#[test]
fn a_history_write_failure_never_fails_the_run() {
    let root = fixture();
    let (session, paths) = session_of(&root, &["a/target"]);
    let fingerprint = reviewed(&session, &paths);
    let mut recorded = Vec::new();

    let report = start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &paths,
        &[],
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| {
            recorded.push(record.steps.clone());
            Err(std::io::Error::other("disk full"))
        },
        no_settle(),
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    assert_eq!(recorded, [report.steps]);
    assert!(!paths[0].exists());
}

#[test]
fn with_no_history_dir_a_finished_run_still_returns_its_report() {
    let root = fixture();
    let (session, paths) = session_of(&root, &["a/target"]);
    let fingerprint = reviewed(&session, &paths);

    let report = start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &paths,
        &[],
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| record_in(None, record),
        no_settle(),
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(outcomes(&report.steps), [StepOutcome::Done]);
    assert!(!paths[0].exists());
}

#[test]
fn with_no_history_dir_a_record_is_dropped_without_error() {
    let root = fixture();
    let (session, paths) = session_of(&root, &["a/target"]);
    let fingerprint = reviewed(&session, &paths);
    let mut recorded = Vec::new();
    start_reading(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &paths,
        &[],
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |record| {
            recorded.push(record.clone());
            Ok(())
        },
        no_settle(),
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(recorded.len(), 1);
    assert!(record_in(None, &recorded[0]).is_ok());
}

/// Set on the re-exec of the test binary that runs [`gate_launcher`] as a
/// Gate's fake launch: the file it writes the stdin it got to.
const GATE_LAUNCHER: &str = "LETEO_GATE_LAUNCHER";

/// The line the fake launch prints on stdout, then on stderr.
const LAUNCHER_OUT: &str = "gate-launcher: out";
const LAUNCHER_ERR: &str = "gate-launcher: err";

/// How long a `late-` fake launch waits before it ends.
const LATE_END: Duration = Duration::from_millis(500);

/// A Gate's fake launch when [`GATE_LAUNCHER`] is set; a no-op otherwise.
///
/// It reads its stdin to EOF and writes it to the [`GATE_LAUNCHER`] file,
/// then writes what it saw of its process group, working directory and
/// `PATH` beside it, prints [`LAUNCHER_OUT`] and [`LAUNCHER_ERR`], and ends
/// as its last argument says: `exit=<code>`, or `signal=<name>` to be
/// killed by that signal, either after [`LATE_END`] when prefixed with
/// `late-`. With no EOF within 10 s it exits 99, a code no test ends
/// with, and writes nothing.
#[test]
fn gate_launcher() {
    let Some(stdin_file) = std::env::var_os(GATE_LAUNCHER).map(PathBuf::from) else {
        return;
    };
    let (sender, received) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes);
        let _ = sender.send(bytes);
    });
    let Ok(stdin) = received.recv_timeout(Duration::from_secs(10)) else {
        std::process::exit(99);
    };
    fs::write(&stdin_file, stdin).unwrap();
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    // `pid (comm) state ppid pgrp …`; `comm` may hold spaces.
    let (pid, rest) = stat.split_once(" (").unwrap();
    let pgrp = rest.rsplit_once(") ").unwrap().1.split(' ').nth(2).unwrap();
    let facts = format!(
        "own-group={}\ncwd={}\nPATH={}\n",
        pid == pgrp,
        std::env::current_dir().unwrap().display(),
        std::env::var("PATH").unwrap(),
    );
    fs::write(stdin_file.with_extension("facts"), facts).unwrap();
    println!("{LAUNCHER_OUT}");
    eprintln!("{LAUNCHER_ERR}");
    let end = std::env::args().next_back().unwrap();
    let end = match end.strip_prefix("late-") {
        Some(end) => {
            thread::sleep(LATE_END);
            end.to_owned()
        }
        None => end,
    };
    if let Some(signal) = end.strip_prefix("signal=") {
        Command::new("/usr/bin/kill")
            .args(["-s", signal, &std::process::id().to_string()])
            .status()
            .unwrap();
        thread::sleep(Duration::from_secs(10));
    }
    let code = end.strip_prefix("exit=").unwrap().parse().unwrap();
    std::process::exit(code);
}

/// The [`gate_launcher`] re-exec ending as `end`, writing the stdin it got
/// to `stdin_file`.
fn fake_launch(end: &str, stdin_file: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "adapters::run::tests::gate_launcher",
            "--nocapture",
            "--quiet",
            end,
        ])
        .env(GATE_LAUNCHER, stdin_file);
    command
}

/// Runs a Gate with the [`gate_launcher`] re-exec ending as `end`,
/// returning its outcome, its events, the stdin it got (`None` when it
/// wrote none) and the facts it saw.
fn run_fake_gate(end: &str) -> (StepOutcome, Vec<RunEvent>, Option<String>, String) {
    let root = fixture();
    let stdin_file = root.join("stdin.json");
    let mut events = Vec::new();
    let outcome = gate::run_gate(
        step_id(7),
        &PrivilegedOp::CoredumpClean,
        fake_launch(end, &stdin_file),
        &mut |event| events.push(event),
    );
    let stdin = fs::read_to_string(&stdin_file).ok();
    let facts = fs::read_to_string(stdin_file.with_extension("facts")).unwrap_or_default();
    (outcome, events, stdin, facts)
}

/// Asserts `events` are one [`RunEvent::StepStarted`] for `step` then only
/// its lines, among them [`LAUNCHER_OUT`] and [`LAUNCHER_ERR`].
fn assert_gate_events(step: StepId, events: &[RunEvent]) {
    let (first, rest) = events.split_first().unwrap();
    assert_eq!(first, &RunEvent::StepStarted { step }, "{events:?}");
    assert!(
        rest.iter()
            .all(|e| matches!(e, RunEvent::Line { step: s, .. } if *s == step)),
        "{events:?}"
    );
    for (stream, line) in [
        (OutputStream::Stdout, LAUNCHER_OUT),
        (OutputStream::Stderr, LAUNCHER_ERR),
    ] {
        let expected = RunEvent::Line {
            step,
            stream,
            line: line.to_owned(),
        };
        assert!(rest.contains(&expected), "{events:?}");
    }
}

#[test]
fn a_gate_launch_that_exits_0_is_done_and_got_the_op_then_eof() {
    let (outcome, events, stdin, facts) = run_fake_gate("exit=0");

    assert_eq!(outcome, StepOutcome::Done);
    assert_gate_events(step_id(7), &events);
    // Written only once the launch read its stdin to EOF.
    let op = serde_json::to_string(&PrivilegedOp::CoredumpClean).unwrap();
    assert_eq!(stdin, Some(op));
    assert_eq!(facts, "own-group=true\ncwd=/\nPATH=/usr/bin\n");
}

#[test]
fn a_gate_launch_that_exits_1_or_3_fails_with_its_stderr_tail() {
    for (end, code) in [("exit=1", 1), ("exit=3", 3)] {
        let (outcome, events, stdin, _) = run_fake_gate(end);

        let StepOutcome::Failed {
            exit_code,
            signal,
            stderr_tail,
        } = outcome
        else {
            panic!("{end}: {outcome:?}");
        };
        assert_eq!((exit_code, signal), (Some(code), None), "{end}");
        assert!(
            stderr_tail.contains(&LAUNCHER_ERR.to_owned()),
            "{end}: {stderr_tail:?}"
        );
        assert!(
            !stderr_tail.contains(&LAUNCHER_OUT.to_owned()),
            "{end}: {stderr_tail:?}"
        );
        assert_gate_events(step_id(7), &events);
        // The launch read the op to EOF, so it ended as asked rather than
        // on its no-EOF sentinel.
        assert!(stdin.is_some(), "{end}");
    }
}

#[test]
fn a_gate_launch_that_exits_126_or_127_is_skipped_by_polkit() {
    for (end, reason) in [
        ("exit=126", GateSkipReason::PolkitDismissed),
        ("exit=127", GateSkipReason::PolkitDenied),
    ] {
        let (outcome, events, stdin, _) = run_fake_gate(end);

        assert_eq!(outcome, StepOutcome::GateSkipped { reason }, "{end}");
        assert_gate_events(step_id(7), &events);
        assert!(stdin.is_some(), "{end}");
    }
}

#[test]
fn a_gate_launch_killed_by_a_signal_fails_with_that_signal() {
    let (outcome, events, _, _) = run_fake_gate("signal=KILL");

    let StepOutcome::Failed {
        exit_code,
        signal,
        stderr_tail,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!((exit_code, signal), (None, Some(9)));
    assert!(
        stderr_tail.contains(&LAUNCHER_ERR.to_owned()),
        "{stderr_tail:?}"
    );
    assert_gate_events(step_id(7), &events);
}

#[test]
fn a_gate_launch_that_cannot_start_fails_with_no_code() {
    let root = fixture();
    let mut events = Vec::new();
    let outcome = gate::run_gate(
        step_id(7),
        &PrivilegedOp::CoredumpClean,
        Command::new(root.join("missing")),
        &mut |event| events.push(event),
    );

    assert!(
        matches!(
            &outcome,
            StepOutcome::Failed { exit_code: None, signal: None, stderr_tail }
                if stderr_tail.len() == 1
        ),
        "{outcome:?}"
    );
    assert_eq!(events, [RunEvent::StepStarted { step: step_id(7) }]);
}

/// Captures a query launched as `/bin/sh -c script`, with the file the
/// script may write its stdin to as `$0`; returns the result and that
/// stdin, `None` when it wrote none.
fn capture_sh(script: &str) -> (Result<gate::Captured, String>, Option<String>) {
    let stdin_file = fixture().join("stdin.json");
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(script).arg(&stdin_file);
    let result = gate::capture_gate(&PrivilegedOp::SnapshotList, command);
    (result, fs::read_to_string(&stdin_file).ok())
}

#[test]
fn a_query_gets_the_op_then_eof_in_its_own_group_in_root_with_the_step_path() {
    let (result, stdin) = capture_sh(
        r#"cat > "$0"; [ "$(cut -d" " -f5 /proc/$$/stat)" -eq $$ ] && g=own; printf '%s %s %s' "$g" "$PWD" "$PATH""#,
    );

    let op = serde_json::to_string(&PrivilegedOp::SnapshotList).unwrap();
    assert_eq!(stdin, Some(op));
    assert_eq!(
        result,
        Ok(gate::Captured::Document("own / /usr/bin".to_owned()))
    );
}

#[test]
fn a_query_document_on_one_line_past_line_bytes_is_captured_whole() {
    let len = LINE_BYTES * 3 + 1;
    let (result, _) = capture_sh(&format!(
        "cat > /dev/null; head -c {len} /dev/zero | tr '\\0' x; echo"
    ));

    let expected = format!("{}\n", "x".repeat(len));
    assert_eq!(result, Ok(gate::Captured::Document(expected)));
}

#[test]
fn a_query_document_of_exactly_the_cap_is_captured_and_one_byte_more_is_an_error() {
    let cap = gate::QUERY_STDOUT_CAP;
    let script = |len: usize| format!("cat > /dev/null; head -c {len} /dev/zero | tr '\\0' x");

    let (at_cap, _) = capture_sh(&script(cap));
    assert!(
        matches!(&at_cap, Ok(gate::Captured::Document(doc)) if doc.len() == cap),
        "{:?}",
        at_cap.map(|_| ())
    );

    let (over, _) = capture_sh(&script(cap + 1));
    let error = over.unwrap_err();
    assert!(error.contains("more than"), "{error}");
}

#[test]
fn a_query_that_exits_126_or_127_is_skipped_by_polkit() {
    for (code, reason) in [
        (126, GateSkipReason::PolkitDismissed),
        (127, GateSkipReason::PolkitDenied),
    ] {
        let (result, stdin) = capture_sh(&format!("cat > \"$0\"; exit {code}"));

        assert_eq!(result, Ok(gate::Captured::Skipped(reason)), "{code}");
        assert!(stdin.is_some(), "{code}");
    }
}

#[test]
fn a_query_that_exits_5_or_6_is_an_error_with_its_stderr_tail() {
    for code in [5, 6] {
        let (result, _) = capture_sh(&format!(
            "cat > /dev/null; echo '{{}}'; echo refused >&2; exit {code}"
        ));

        let error = result.unwrap_err();
        assert!(error.contains(&format!("exited {code}")), "{error}");
        assert!(error.contains("refused"), "{error}");
    }
}

#[test]
fn a_query_killed_by_a_signal_is_an_error() {
    let (result, _) = capture_sh("cat > /dev/null; kill -KILL $$");

    let error = result.unwrap_err();
    assert!(error.contains("signal 9"), "{error}");
}

#[test]
fn a_query_whose_stdout_is_not_utf8_is_an_error() {
    let (result, _) = capture_sh(r"cat > /dev/null; printf '\377\376'; echo why >&2");

    let error = result.unwrap_err();
    assert_eq!(error, "the query's stdout is not UTF-8\nwhy");
}

#[test]
fn a_query_whose_left_behind_child_holds_stdout_open_past_the_grace_is_an_error() {
    // The background sleep keeps the query's stdout and stderr open after
    // the shell exits 0; it is never signalled.
    let (result, _) = capture_sh("cat > /dev/null; echo held >&2; sleep 3 & exit 0");

    let error = result.unwrap_err();
    assert_eq!(error, "the query's stdout did not close\nheld");
}

#[test]
fn a_query_with_far_more_stderr_than_the_tail_keeps_only_its_last_lines() {
    let (result, _) = capture_sh(
        "cat > /dev/null; i=0; while [ $i -lt 5000 ]; do echo \"line $i\" >&2; i=$((i+1)); done; exit 5",
    );

    let error = result.unwrap_err();
    let lines: Vec<&str> = error.lines().collect();
    let expected: Vec<String> = (4980..5000).map(|n| format!("line {n}")).collect();
    assert_eq!(lines[0], "the query exited 5");
    assert_eq!(lines[1..], expected);
}

#[test]
fn a_query_that_cannot_start_is_an_error() {
    let result = gate::capture_gate(
        &PrivilegedOp::SnapshotList,
        Command::new(fixture().join("missing")),
    );

    assert!(result.is_err(), "{result:?}");
}

/// Hands each event a Run on another thread sends on `events` to
/// `on_event`, as it comes, until the Run drops its sender; returns them in
/// order. With no event for 30 s the Run is stopped through `runs`, so a
/// Gate nobody answers fails its test rather than hanging it.
fn answer_events(
    runs: &RunSession,
    events: &Receiver<RunEvent>,
    mut on_event: impl FnMut(&RunEvent),
) -> Vec<RunEvent> {
    let mut seen = Vec::new();
    loop {
        match events.recv_timeout(Duration::from_secs(30)) {
            Ok(event) => {
                on_event(&event);
                seen.push(event);
            }
            Err(RecvTimeoutError::Timeout) => {
                runs.stop();
            }
            Err(RecvTimeoutError::Disconnected) => return seen,
        }
    }
}

/// Runs the reviewed Plan for `selection` in `session` on a new thread, as
/// [`start_selection`] does, answering Authenticate from this thread to
/// each Gate as it waits; a Gate launches [`gate_launcher`] ending
/// `exit=0`. Returns the report and the targets of each available-bytes
/// reading.
fn start_authenticating(
    session: &ScanSession,
    selection: Vec<PathBuf>,
) -> (RunReport, Vec<Vec<String>>) {
    let fingerprint = reviewed(session, &selection);
    let runs = RunSession::default();
    let run = runs.begin(session).unwrap();
    let session = session.clone();
    let stdin_file = fixture().join("stdin.json");
    let (sender, events) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut readings = Vec::new();
        let report = start_reading(
            run,
            &session,
            &selection,
            &[],
            fingerprint,
            &[],
            &mut |targets| {
                readings.push(targets.to_vec());
                vec![Some(df_of(1000)); targets.len()]
            },
            &mut || NOW,
            &mut read_mountinfo,
            &mut || true,
            &mut || fake_launch("exit=0", &stdin_file),
            &mut |_| Ok(()),
            no_settle(),
            &mut |event| {
                let _ = sender.send(event);
            },
        );
        (report.unwrap(), readings)
    });
    answer_events(&runs, &events, |event| {
        if let RunEvent::GateWaiting { step, .. } = event {
            assert!(runs.answer_gate(*step, GateDecision::Authenticate));
        }
    });
    worker.join().unwrap()
}

/// The Steps removing the Item at `root/coredump`, a coredump Gate, at
/// `root/journal`, a journal-vacuum Gate, and at `root/home/<name>` for
/// each other of `names`, a tree, in the order of `names`; the context they
/// run in; and their Items' paths.
fn gated_steps(root: &Path, names: &[&str]) -> (Vec<RunStep>, PreflightContext, Vec<PathBuf>) {
    let paths: Vec<PathBuf> = names
        .iter()
        .map(|&name| match name {
            "coredump" | "journal" => root.join(name),
            _ => root.join("home").join(name),
        })
        .collect();
    let items = (1..)
        .zip(&paths)
        .map(|(n, path)| {
            if path.ends_with("coredump") {
                fs::create_dir_all(path).unwrap();
                gate_item(path, 20)
            } else if path.ends_with("journal") {
                fs::create_dir_all(path).unwrap();
                Item {
                    clean: CleanMethod::Privileged {
                        op: PrivilegedOp::JournalVacuum {
                            max_size_bytes: MIN_JOURNAL_SIZE_BYTES,
                        },
                    },
                    ..item(path, 30)
                }
            } else {
                tree(path);
                item(path, n * 1024)
            }
        })
        .collect();
    let session = ScanSession::default();
    session.store(last_scan(root, vec![category("test", items)]));
    let (scan, plan) = plan_for_selection(&session, &paths, &[]).unwrap();
    let steps = paths
        .iter()
        .map(|path| {
            let step = plan
                .steps()
                .iter()
                .find(|step| step.item_paths() == std::slice::from_ref(path))
                .unwrap();
            RunStep::of(step, &scan)
        })
        .collect();
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    (steps, ctx, paths)
}

/// How a Run of [`execute_gated`] went.
struct GatedRun {
    results: Vec<StepResult>,
    /// Every event it sent, in order.
    events: Vec<RunEvent>,
    /// How many times it built a Gate's launch.
    launches: u32,
    /// The stdin a launch got, if one read it to its end.
    stdin: Option<String>,
}

/// Executes `steps` on a new thread with a fresh Run's stop handle and
/// Gate wait, the probe answering `installed`, and each Gate launching
/// [`gate_launcher`] ending as `end`. `on_event` gets the Run's session and
/// each event on this thread, as it comes, so it answers or stops the Run
/// from there.
fn execute_gated(
    steps: Vec<RunStep>,
    ctx: PreflightContext,
    installed: bool,
    end: &'static str,
    on_event: impl FnMut(&RunSession, &RunEvent),
) -> GatedRun {
    execute_probing(steps, ctx, move || installed, end, on_event)
}

/// [`execute_gated`] with `probe` as the probe.
fn execute_probing(
    steps: Vec<RunStep>,
    ctx: PreflightContext,
    probe: impl FnMut() -> bool + Send + 'static,
    end: &'static str,
    on_event: impl FnMut(&RunSession, &RunEvent),
) -> GatedRun {
    execute_launching(steps, ctx, probe, end, false, on_event)
}

/// [`execute_gated`] with the helper installed and every Gate approved
/// before the Run starts, as the Review sheet's approval does (D285).
fn execute_approved(
    steps: Vec<RunStep>,
    ctx: PreflightContext,
    end: &'static str,
    on_event: impl FnMut(&RunSession, &RunEvent),
) -> GatedRun {
    execute_launching(steps, ctx, || true, end, true, on_event)
}

/// [`execute_probing`], every Gate approved up front when `approved`.
fn execute_launching(
    steps: Vec<RunStep>,
    ctx: PreflightContext,
    mut probe: impl FnMut() -> bool + Send + 'static,
    end: &'static str,
    approved: bool,
    mut on_event: impl FnMut(&RunSession, &RunEvent),
) -> GatedRun {
    let runs = RunSession::default();
    let run = runs.begin(&ScanSession::default()).unwrap();
    if approved {
        run.gate().approve_all();
    }
    let stdin_file = fixture().join("stdin.json");
    let launch_file = stdin_file.clone();
    let launches = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&launches);
    let (sender, events) = mpsc::channel();
    let worker = thread::spawn(move || {
        execute(
            &steps,
            &ctx,
            run.stop_handle(),
            &mut Gates {
                wait: run.gate(),
                helper_installed: &mut probe,
                launch: &mut || {
                    counter.fetch_add(1, Ordering::Relaxed);
                    fake_launch(end, &launch_file)
                },
            },
            &mut read_mountinfo,
            &mut |_| None,
            &mut |event| {
                let _ = sender.send(event);
            },
        )
    });
    let events = answer_events(&runs, &events, |event| on_event(&runs, event));
    GatedRun {
        results: worker.join().unwrap(),
        events,
        launches: launches.load(Ordering::Relaxed),
        stdin: fs::read_to_string(&stdin_file).ok(),
    }
}

/// Answers `decision` to the Gate a [`RunEvent::GateWaiting`] is about, and
/// asserts it was accepted.
fn answering(decision: GateDecision) -> impl FnMut(&RunSession, &RunEvent) {
    move |runs, event| {
        if let RunEvent::GateWaiting { step, .. } = event {
            assert!(runs.answer_gate(*step, decision));
        }
    }
}

#[test]
fn approved_gates_launch_without_waiting_and_send_no_gate_waiting() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["x", "coredump", "journal"]);

    let run = execute_approved(steps, ctx, "exit=0", |_, event| {
        assert!(
            !matches!(event, RunEvent::GateWaiting { .. }),
            "an approved Gate waits on nobody: {event:?}"
        );
    });

    assert_eq!(
        outcomes(&run.results),
        [StepOutcome::Done, StepOutcome::Done, StepOutcome::Done]
    );
    assert_eq!(run.launches, 2);
    assert!(!paths[0].exists());
}

#[test]
fn a_dismissed_polkit_dialog_withdraws_the_approval_so_the_next_gate_waits() {
    let root = fixture();
    let (steps, ctx, _) = gated_steps(&root, &["coredump", "journal"]);
    let second = steps[1].id;
    let mut waited = Vec::new();

    let run = execute_approved(steps, ctx, "exit=126", |runs, event| {
        if let RunEvent::GateWaiting { step, .. } = event {
            waited.push(*step);
            assert!(runs.answer_gate(*step, GateDecision::Skip));
        }
    });

    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::GateSkipped {
                reason: GateSkipReason::PolkitDismissed
            },
            StepOutcome::GateSkipped {
                reason: GateSkipReason::ByYou
            },
        ]
    );
    assert_eq!(waited, [second]);
    assert_eq!(run.launches, 1);
}

#[test]
fn approved_gates_whose_helper_is_missing_still_skip_without_a_launch() {
    let root = fixture();
    let (steps, ctx, _) = gated_steps(&root, &["coredump"]);

    let run = execute_launching(steps, ctx, || false, "exit=0", true, |_, _| {});

    assert_eq!(
        outcomes(&run.results),
        [StepOutcome::GateSkipped {
            reason: GateSkipReason::HelperMissing
        }]
    );
    assert_eq!(run.launches, 0);
}

#[test]
fn a_skipped_gate_launches_nothing_and_the_steps_around_it_run() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["x", "coredump", "y"]);
    let [x, gate, _] = [0, 1, 2].map(|i| steps[i].id);

    let run = execute_gated(steps, ctx, true, "exit=0", answering(GateDecision::Skip));

    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::Done,
            StepOutcome::GateSkipped {
                reason: GateSkipReason::ByYou
            },
            StepOutcome::Done,
        ]
    );
    assert_eq!(run.results[1].deleted_bytes, 0);
    assert_eq!((run.launches, run.stdin), (0, None));
    assert!(!paths[0].exists() && !paths[2].exists());
    assert!(paths[1].is_dir());
    let waiting = RunEvent::GateWaiting {
        step: gate,
        launch: gate_launch(),
        commands: PrivilegedOp::CoredumpClean.commands(),
        timeout_secs: gate::GATE_WAIT_TIMEOUT.as_secs(),
    };
    // The card shows exactly the argv Authenticate spawns.
    let command = gate::gate_command();
    let spawned: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(spawned, gate_launch());
    let at = |wanted: &RunEvent| run.events.iter().position(|e| e == wanted).unwrap();
    let x_finished = run
        .events
        .iter()
        .position(|e| matches!(e, RunEvent::StepFinished { step, .. } if *step == x))
        .unwrap();
    assert!(x_finished < at(&waiting), "{:?}", run.events);
    assert!(!run.events.contains(&RunEvent::StepStarted { step: gate }));
}

#[test]
fn an_authenticated_gate_launches_once_and_is_done_with_its_expected_bytes() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["coredump", "x"]);
    let gate = steps[0].id;
    let expected = steps[0].expected_bytes;
    assert!(expected > 0);

    let run = execute_gated(
        steps,
        ctx,
        true,
        "exit=0",
        answering(GateDecision::Authenticate),
    );

    assert_eq!(
        outcomes(&run.results),
        [StepOutcome::Done, StepOutcome::Done]
    );
    assert_eq!(run.results[0].deleted_bytes, expected);
    assert_eq!(run.launches, 1);
    let op = serde_json::to_string(&PrivilegedOp::CoredumpClean).unwrap();
    assert_eq!(run.stdin, Some(op));
    assert!(!paths[1].exists());
    let of_gate: Vec<&RunEvent> = run
        .events
        .iter()
        .filter(|e| match e {
            RunEvent::GateWaiting { step, .. }
            | RunEvent::StepStarted { step }
            | RunEvent::Line { step, .. }
            | RunEvent::LinesOmitted { step, .. }
            | RunEvent::StepFinished { step, .. } => *step == gate,
            RunEvent::Settling { .. } => false,
        })
        .collect();
    let [waiting, started, lines @ .., finished] = of_gate.as_slice() else {
        panic!("{of_gate:?}");
    };
    assert!(
        matches!(waiting, RunEvent::GateWaiting { .. }),
        "{of_gate:?}"
    );
    assert_eq!(*started, &RunEvent::StepStarted { step: gate });
    assert!(!lines.is_empty(), "{of_gate:?}");
    assert!(
        lines.iter().all(|e| matches!(e, RunEvent::Line { .. })),
        "{of_gate:?}"
    );
    assert_eq!(
        *finished,
        &RunEvent::StepFinished {
            step: gate,
            outcome: StepOutcome::Done,
            deleted_bytes: expected,
        }
    );
}

#[test]
fn a_stop_while_a_gate_waits_skips_it_as_stopped_and_every_later_step_is_not_run() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["coredump", "x", "y"]);

    let run = execute_gated(steps, ctx, true, "exit=0", |runs, event| {
        if matches!(event, RunEvent::GateWaiting { .. }) {
            assert!(runs.stop());
        }
    });

    let stopped = StepOutcome::NotRun {
        reason: NotRunReason::Stopped,
    };
    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::GateSkipped {
                reason: GateSkipReason::Stopped
            },
            stopped.clone(),
            stopped
        ]
    );
    assert_eq!((run.launches, run.stdin), (0, None));
    assert!(!run
        .events
        .iter()
        .any(|e| matches!(e, RunEvent::StepStarted { .. })));
    assert!(paths[1].join("keep").exists() && paths[2].join("keep").exists());
}

#[test]
fn a_stop_and_an_authenticate_in_the_same_poll_launch_nothing() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["coredump", "x"]);

    let run = execute_gated(steps, ctx, true, "exit=0", |runs, event| {
        if let RunEvent::GateWaiting { step, .. } = event {
            assert!(runs.stop());
            assert!(!runs.answer_gate(*step, GateDecision::Authenticate));
        }
    });

    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::GateSkipped {
                reason: GateSkipReason::Stopped
            },
            StepOutcome::NotRun {
                reason: NotRunReason::Stopped,
            }
        ]
    );
    assert_eq!((run.launches, run.stdin), (0, None));
    assert!(!run
        .events
        .iter()
        .any(|e| matches!(e, RunEvent::StepStarted { .. })));
    assert!(paths[1].join("keep").exists());
}

#[test]
fn an_unanswered_gate_times_out_as_skipped_launches_nothing_and_the_run_goes_on() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["coredump", "x"]);
    let gate = steps[0].id;
    let wait = GateWait::with_timeout(Duration::from_millis(150));
    let mut events = Vec::new();

    let started = Instant::now();
    let results = execute(
        &steps,
        &ctx,
        &StopHandle::default(),
        &mut Gates {
            wait: &wait,
            helper_installed: &mut || true,
            // Panics if the Gate launches anything.
            launch: &mut no_launch,
        },
        &mut read_mountinfo,
        &mut |_| None,
        &mut |event| events.push(event),
    );

    assert!(started.elapsed() >= Duration::from_millis(150));
    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::GateSkipped {
                reason: GateSkipReason::TimedOut
            },
            StepOutcome::Done,
        ]
    );
    assert_eq!(results[0].deleted_bytes, 0);
    assert!(events.iter().any(|e| matches!(
        e,
        RunEvent::GateWaiting { step, timeout_secs: 0, .. } if *step == gate
    )));
    assert!(!events
        .iter()
        .any(|e| matches!(e, RunEvent::StepStarted { step } if *step == gate)));
    assert!(!paths[1].exists(), "the Step after the Gate ran");
    assert!(
        !wait.answer(gate, GateDecision::Authenticate),
        "a late answer reaches nothing"
    );
}

#[test]
fn a_stop_while_a_gate_runs_waits_for_it_and_keeps_its_real_outcome() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["coredump", "x"]);
    let gate = steps[0].id;
    let expected = steps[0].expected_bytes;
    let mut answer = answering(GateDecision::Authenticate);

    let run = execute_gated(steps, ctx, true, "late-exit=0", |runs, event| {
        answer(runs, event);
        if *event == (RunEvent::StepStarted { step: gate }) {
            assert!(runs.stop());
        }
    });

    // Signalled, the launch would have failed with that signal.
    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::Done,
            StepOutcome::NotRun {
                reason: NotRunReason::Stopped
            },
        ]
    );
    assert_eq!(run.results[0].deleted_bytes, expected);
    assert_eq!(run.launches, 1);
    assert!(paths[1].join("keep").exists());
}

/// A root-owned regular file on this machine, if one of a few common ones
/// is, to stand in for each file the helper probe checks.
fn root_file() -> Option<&'static Path> {
    ["/etc/passwd", "/etc/hostname", "/usr/bin/env", "/bin/sh"]
        .into_iter()
        .map(Path::new)
        .find(|path| {
            fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.uid() == 0)
        })
}

/// The production probe's composition, [`gate::helper_installed_in`], in an
/// AppImage, and with pkexec, the helper and the policy file all installed.
fn appimage_probe(root: &'static Path) -> impl FnMut() -> bool + Send + 'static {
    move || helper_installed_in(Some(OsStr::new("/tmp/Leteo.AppImage")), &[root, root, root])
}

/// The production probe's composition outside an AppImage, with pkexec and
/// the helper installed and the policy file missing.
fn no_policy_probe(root: &'static Path) -> impl FnMut() -> bool + Send + 'static {
    let missing = fixture().join("com.stvcloud.leteo.helper.policy");
    move || helper_installed_in(None, &[root, root, &missing])
}

/// Asserts no [`RunEvent::GateWaiting`] was sent, then answers nothing:
/// a Gate whose helper is missing never waits.
fn never_waiting(_: &RunSession, event: &RunEvent) {
    assert!(
        !matches!(event, RunEvent::GateWaiting { .. }),
        "a Gate whose helper is missing waited: {event:?}"
    );
}

/// Runs `[x, coredump, y]` with `probe` and nobody answering, and asserts
/// the Gate ends [`GateSkipReason::HelperMissing`] at once, without waiting
/// and with nothing launched, while both user-level Steps end Done.
fn assert_helper_missing_run(probe: impl FnMut() -> bool + Send + 'static) {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["x", "coredump", "y"]);

    let run = execute_probing(steps, ctx, probe, "exit=0", never_waiting);

    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::Done,
            StepOutcome::GateSkipped {
                reason: GateSkipReason::HelperMissing
            },
            StepOutcome::Done,
        ]
    );
    assert_eq!((run.launches, run.stdin), (0, None));
    assert!(!paths[0].exists());
    assert!(paths[1].is_dir());
    assert!(!paths[2].exists());
}

#[test]
fn with_the_helper_missing_a_gate_skips_as_helper_missing_without_waiting() {
    assert_helper_missing_run(|| false);
}

#[test]
fn with_the_helper_missing_a_run_of_two_gates_completes_unattended() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["x", "coredump", "y", "journal", "z"]);

    // Nobody answers: a Gate that waited would be Stopped after 30 s.
    let run = execute_gated(steps, ctx, false, "exit=0", never_waiting);

    let missing = StepOutcome::GateSkipped {
        reason: GateSkipReason::HelperMissing,
    };
    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::Done,
            missing.clone(),
            StepOutcome::Done,
            missing,
            StepOutcome::Done,
        ]
    );
    assert_eq!(run.launches, 0);
    assert!(paths[1].is_dir() && paths[3].is_dir());
    assert!(!paths[0].exists() && !paths[2].exists() && !paths[4].exists());
}

#[test]
fn a_helper_removed_while_the_gate_waits_skips_as_helper_missing_on_authenticate() {
    let root = fixture();
    let (steps, ctx, paths) = gated_steps(&root, &["x", "coredump", "y"]);
    let gate = steps[1].id;
    // Installed when the Gate starts waiting, gone once the user answers.
    let mut probes = 0;
    let probe = move || {
        probes += 1;
        probes == 1
    };

    let run = execute_probing(
        steps,
        ctx,
        probe,
        "exit=0",
        answering(GateDecision::Authenticate),
    );

    assert_eq!(
        outcomes(&run.results),
        [
            StepOutcome::Done,
            StepOutcome::GateSkipped {
                reason: GateSkipReason::HelperMissing
            },
            StepOutcome::Done,
        ]
    );
    assert_eq!((run.launches, run.stdin), (0, None));
    assert!(run
        .events
        .iter()
        .any(|e| matches!(e, RunEvent::GateWaiting { step, .. } if *step == gate)));
    assert!(!run.events.contains(&RunEvent::StepStarted { step: gate }));
    assert!(paths[1].is_dir());
    assert!(!paths[0].exists() && !paths[2].exists());
}

#[test]
fn in_an_appimage_a_gate_skips_as_helper_missing_and_the_user_steps_run() {
    let Some(root) = root_file() else {
        eprintln!("no root-owned regular file found; skipped");
        return;
    };
    assert_helper_missing_run(appimage_probe(root));
}

/// Set on the re-exec of the test binary that runs
/// [`with_appimage_set_in_the_env_a_gate_skips_as_helper_missing_and_the_user_steps_run`]
/// with `APPIMAGE` in its environment.
const APPIMAGE_CHILD: &str = "LETEO_APPIMAGE_CHILD";

#[test]
fn with_appimage_set_in_the_env_a_gate_skips_as_helper_missing_and_the_user_steps_run() {
    if std::env::var_os(APPIMAGE_CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "adapters::run::tests::with_appimage_set_in_the_env_a_gate_skips_as_helper_missing_and_the_user_steps_run",
                "--nocapture",
            ])
            .env(APPIMAGE_CHILD, "1")
            .env("APPIMAGE", "/tmp/Leteo.AppImage")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains("1 passed"), "{stdout}");
        return;
    }

    // The production probe, reading this process's `APPIMAGE`.
    assert!(
        std::env::var_os("APPIMAGE").is_some(),
        "APPIMAGE is not set"
    );
    let root = fixture();
    let (steps, ctx, _) = gated_steps(&root, &["coredump"]);
    assert_eq!(
        preflight_step(
            &steps[0],
            &ctx,
            &mut read_mountinfo,
            &mut gate::helper_installed
        ),
        PreflightResult::GateNeedsPackage
    );
    assert_helper_missing_run(gate::helper_installed);
}

#[test]
fn without_the_policy_file_a_gate_skips_as_helper_missing_and_the_user_steps_run() {
    let Some(root) = root_file() else {
        eprintln!("no root-owned regular file found; skipped");
        return;
    };
    assert_helper_missing_run(no_policy_probe(root));
}

#[test]
fn preflight_gives_a_gate_needs_package_in_an_appimage_or_without_the_policy_file() {
    let Some(root_owned) = root_file() else {
        eprintln!("no root-owned regular file found; skipped");
        return;
    };
    let root = fixture();
    let tree = root.join("home/a/target");
    fs::create_dir_all(&tree).unwrap();
    let dumps = root.join("coredump");
    fs::create_dir_all(&dumps).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&tree, 10), gate_item(&dumps, 20)],
        )],
    ));
    let selection = [tree.clone(), dumps.clone()];
    let (_, plan) = plan_for_selection(&session, &selection, &[]).unwrap();
    let expected: Vec<StepPreflight> = plan
        .steps()
        .iter()
        .map(|step| StepPreflight {
            step: step.id(),
            result: if step.needs_root() {
                PreflightResult::GateNeedsPackage
            } else {
                PreflightResult::Ok
            },
        })
        .collect();

    let probes: [&mut dyn FnMut() -> bool; 2] = [
        &mut appimage_probe(root_owned),
        &mut no_policy_probe(root_owned),
    ];
    for probe in probes {
        let results = preflight_selection_reading(
            &session,
            &selection,
            &[],
            plan.fingerprint(),
            &[],
            &mut read_mountinfo,
            probe,
        )
        .unwrap();
        assert_eq!(results, expected);
    }
}

#[test]
fn a_gate_whose_dependency_failed_never_waits() {
    let root = fixture();
    let (mut steps, ctx, _) = gated_steps(&root, &["x", "coredump"]);
    steps[0].argv = vec!["/usr/bin/false".to_owned()];
    let failed = steps[0].id;
    steps[1].depends_on = vec![failed];

    let run = execute_gated(steps, ctx, true, "exit=0", |_, _| {});

    assert!(
        matches!(
            outcomes(&run.results).as_slice(),
            [
                StepOutcome::Failed {
                    exit_code: Some(1),
                    ..
                },
                StepOutcome::NotRun {
                    reason: NotRunReason::DependsOn { step }
                },
            ] if *step == failed
        ),
        "{:?}",
        run.results
    );
    assert!(!run
        .events
        .iter()
        .any(|e| matches!(e, RunEvent::GateWaiting { .. })));
    assert_eq!(run.launches, 0);
}

/// A snapper `snapshot-list` document: config `root` of `/` listing
/// snapshots 0, 412 and 413, with nothing running or default.
fn snapper_document() -> String {
    snapper_document_of(Some("/"))
}

/// [`snapper_document`] with the `root` config's subvolume `subvolume`.
fn snapper_document_of(subvolume: Option<&str>) -> String {
    serde_json::to_string(&SnapshotListing::Snapper {
        configs: vec![ConfigListing {
            config: "root".into(),
            listing: Listing::Listed {
                output: "number,date,description,cleanup,type,pre-number\n\
                         0,,current,,single,\n\
                         412,2026-10-14 18:03:10,pacman -Syu,number,pre,\n\
                         413,2026-10-14 18:05:52,pacman -Syu,number,post,412\n"
                    .into(),
            },
            subvolume: subvolume.map(str::to_owned),
        }],
        protected: ProtectedSnapshots::Known {
            running: Vec::new(),
            default: None,
        },
    })
    .unwrap()
}

/// A btrfs `snapshot-list` document: one filesystem with one snapshot.
fn btrfs_document() -> String {
    serde_json::to_string(&SnapshotListing::Btrfs {
        filesystems: vec![FilesystemListing {
            mount: "/".into(),
            uuid: "0f1e2d3c-test".into(),
            listing: Listing::Listed {
                output: "ID 259 gen 1 cgen 1 top level 5 otime 2026-10-01 09:12:44 path snap\n"
                    .into(),
            },
        }],
    })
    .unwrap()
}

/// A Scan session holding a stored Scan with one build-output Category.
fn stored_scans() -> ScanSession {
    let root = fixture();
    let scans = ScanSession::default();
    scans.store(last_scan(
        &root,
        vec![category(
            "test",
            vec![item(&root.join("home/a/target"), 10)],
        )],
    ));
    scans
}

/// A Scan session holding a stored Scan of a btrfs Volume mounted at a
/// fixture root, and that root.
fn stored_btrfs_scans() -> (ScanSession, PathBuf) {
    let root = fixture();
    let mut last = last_scan(&root, Vec::new());
    last.volume.fs_type = "btrfs".into();
    last.report.volume.fs_type = "btrfs".into();
    let scans = ScanSession::default();
    scans.store(last);
    (scans, root)
}

/// A live mount table with `/` and each of `points` mounted from its own
/// filesystem.
fn mount_table(points: &[&Path]) -> String {
    let root = "22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/mapper/root rw\n".to_owned();
    (0..).zip(points).fold(root, |text, (n, point)| {
        text + &format!(
            "{} 22 0:{} / {} rw,relatime - btrfs /dev/sd{n} rw\n",
            60 + n,
            60 + n,
            point.display()
        )
    })
}

/// Lists the snapshots of `scans` with the helper installed when
/// `installed`, each launch answered by the next of `answers`, and a mount
/// table holding `/` alone; returns the outcome and the ops launched, in
/// order.
fn list_with(
    runs: &RunSession,
    scans: &ScanSession,
    installed: bool,
    answers: Vec<Result<gate::Captured, String>>,
) -> (Result<SnapshotsOutcome, String>, Vec<PrivilegedOp>) {
    list_on(runs, scans, installed, answers, Ok(mount_table(&[])))
}

/// [`list_with`], with `table` as what reading the mount table gives.
fn list_on(
    runs: &RunSession,
    scans: &ScanSession,
    installed: bool,
    answers: Vec<Result<gate::Captured, String>>,
    table: std::io::Result<String>,
) -> (Result<SnapshotsOutcome, String>, Vec<PrivilegedOp>) {
    let mut answers = answers.into_iter();
    let mut launched = Vec::new();
    let mut table = Some(table);
    let outcome = list_snapshots_with(
        runs,
        scans,
        &mut || installed,
        &mut || table.take().expect("the mount table is read at most once"),
        &mut |op| {
            launched.push(op.clone());
            answers
                .next()
                .unwrap_or_else(|| Err("no answer left".to_owned()))
        },
    );
    (outcome, launched)
}

/// Lists a snapper document whose `root` config has `subvolume` into
/// `scans`, with `table` as the mount table, and returns the snapshots of
/// the stored Scan's Category, by path, with why each is unavailable.
fn list_placed(
    scans: &ScanSession,
    subvolume: Option<&str>,
    table: std::io::Result<String>,
) -> Vec<(PathBuf, Option<&'static str>)> {
    let qgroups = serde_json::to_string(&QgroupReading {
        filesystems: Vec::new(),
    })
    .unwrap();
    let (outcome, _) = list_on(
        &RunSession::default(),
        scans,
        true,
        vec![
            Ok(gate::Captured::Document(snapper_document_of(subvolume))),
            Ok(gate::Captured::Document(qgroups)),
        ],
        table,
    );
    let Ok(SnapshotsOutcome::Listed {
        view: SnapshotsView::Snapper { configs, .. },
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        configs,
        [SnapperConfig {
            config: "root".into(),
            subvolume: subvolume.map(str::to_owned),
        }]
    );
    scans
        .read_last(|last| {
            let snapper = last.report.categories.iter().find(|c| c.id == "snapper");
            snapper
                .unwrap()
                .items
                .iter()
                .map(|i| (i.item.path.clone(), i.item.unavailable))
                .collect()
        })
        .unwrap()
}

/// The reasons of `rows` but snapshot 0's, which is never selectable.
fn reasons_but_live(rows: &[(PathBuf, Option<&'static str>)]) -> Vec<Option<&'static str>> {
    rows.iter()
        .filter(|(path, _)| path != Path::new("snapper:root/0"))
        .map(|(_, reason)| *reason)
        .collect()
}

/// The ids of the stored Scan's Categories, in report order.
fn category_ids(scans: &ScanSession) -> Vec<&'static str> {
    scans
        .read_last(|last| last.report.categories.iter().map(|c| c.id).collect())
        .unwrap()
}

#[test]
fn a_snapper_listing_is_listed_and_upserts_the_snapshots_category_into_the_stored_scan() {
    let runs = RunSession::default();
    let scans = stored_scans();
    scans.store(
        scans
            .read_last(|last| {
                let mut last = last.clone();
                last.volume.fs_type = "btrfs".into();
                last.volume.mounts.extend(volume(&[Path::new("/")]).mounts);
                last
            })
            .unwrap(),
    );
    let qgroups = serde_json::to_string(&QgroupReading {
        filesystems: Vec::new(),
    })
    .unwrap();

    let (outcome, launched) = list_with(
        &runs,
        &scans,
        true,
        vec![
            Ok(gate::Captured::Document(snapper_document())),
            Ok(gate::Captured::Document(qgroups)),
        ],
    );

    assert_eq!(
        launched,
        [PrivilegedOp::SnapshotList, PrivilegedOp::QgroupShow]
    );
    let Ok(SnapshotsOutcome::Listed {
        view: SnapshotsView::Snapper {
            category, configs, ..
        },
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(category.items.len(), 3);
    assert_eq!(
        configs,
        [SnapperConfig {
            config: "root".into(),
            subvolume: Some("/".into()),
        }]
    );
    assert_eq!(category_ids(&scans), ["test", "snapper"]);
    let stored = scans
        .read_last(|last| last.report.categories[1].clone())
        .unwrap();
    assert_eq!(stored, category);
    let selection = [PathBuf::from("snapper:root/412")];
    assert!(plan_for_selection(&scans, &selection, &[]).is_ok());
    assert!(runs.begin(&scans).is_ok(), "the listing freed its slots");
}

#[test]
fn the_listing_gate_shows_the_gate_command_and_the_ops_a_listing_launches_in_order() {
    let command = gate_command();
    let launch: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|part| part.to_str().unwrap().to_owned())
        .collect();
    let qgroups = serde_json::to_string(&QgroupReading {
        filesystems: Vec::new(),
    })
    .unwrap();

    let (outcome, launched) = list_with(
        &RunSession::default(),
        &stored_scans(),
        true,
        vec![
            Ok(gate::Captured::Document(snapper_document())),
            Ok(gate::Captured::Document(qgroups)),
        ],
    );

    let gate = listing_gate();
    assert_eq!(gate.launch, launch);
    assert_eq!(gate.launch, gate_launch());
    assert_eq!(
        gate.ops,
        [PrivilegedOp::SnapshotList, PrivilegedOp::QgroupShow]
    );
    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(launched, gate.ops);
}

#[test]
fn a_dismissed_qgroup_show_after_a_good_listing_is_listed_with_quotas_unread() {
    for answer in [
        Ok(gate::Captured::Skipped(GateSkipReason::PolkitDismissed)),
        Err("the query exited 5".to_owned()),
        Ok(gate::Captured::Document("not json".to_owned())),
    ] {
        let runs = RunSession::default();
        let scans = stored_scans();

        let (outcome, launched) = list_with(
            &runs,
            &scans,
            true,
            vec![Ok(gate::Captured::Document(snapper_document())), answer],
        );

        assert_eq!(launched.len(), 2, "QgroupShow is launched once");
        assert!(
            matches!(
                &outcome,
                Ok(SnapshotsOutcome::Listed {
                    view: SnapshotsView::Snapper {
                        quotas: QuotaState::Unread,
                        ..
                    },
                })
            ),
            "{outcome:?}"
        );
        assert_eq!(category_ids(&scans), ["test", "snapper"]);
    }
}

#[test]
fn a_missing_helper_is_skipped_without_a_launch() {
    let runs = RunSession::default();
    let scans = stored_scans();

    let (outcome, launched) = list_with(&runs, &scans, false, Vec::new());

    assert_eq!(
        outcome,
        Ok(SnapshotsOutcome::Skipped {
            reason: GateSkipReason::HelperMissing
        })
    );
    assert!(launched.is_empty());
    assert_eq!(category_ids(&scans), ["test"]);
}

#[test]
fn a_first_launch_polkit_skipped_is_skipped_and_launches_nothing_more() {
    for reason in [
        GateSkipReason::PolkitDismissed,
        GateSkipReason::PolkitDenied,
    ] {
        let runs = RunSession::default();
        let scans = stored_scans();

        let (outcome, launched) = list_with(
            &runs,
            &scans,
            true,
            vec![Ok(gate::Captured::Skipped(reason))],
        );

        assert_eq!(outcome, Ok(SnapshotsOutcome::Skipped { reason }));
        assert_eq!(launched, [PrivilegedOp::SnapshotList]);
        assert_eq!(category_ids(&scans), ["test"]);
    }
}

#[test]
fn a_first_launch_exit_126_through_the_capture_gate_is_skipped_polkit_dismissed() {
    let runs = RunSession::default();
    let scans = stored_scans();

    let outcome = list_snapshots_with(
        &runs,
        &scans,
        &mut || true,
        &mut || Ok(mount_table(&[])),
        &mut |op| {
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg("cat > /dev/null; exit 126");
            gate::capture_gate(op, command)
        },
    );

    assert_eq!(
        outcome,
        Ok(SnapshotsOutcome::Skipped {
            reason: GateSkipReason::PolkitDismissed
        })
    );
}

#[test]
fn a_first_launch_that_fails_or_does_not_parse_is_an_error() {
    for answer in [
        Err("the query exited 5\nrefused".to_owned()),
        Ok(gate::Captured::Document("{\"source\":\"zfs\"}".to_owned())),
    ] {
        let runs = RunSession::default();
        let scans = stored_scans();

        let (outcome, launched) = list_with(&runs, &scans, true, vec![answer]);

        assert!(outcome.is_err(), "{outcome:?}");
        assert_eq!(launched, [PrivilegedOp::SnapshotList]);
        assert_eq!(category_ids(&scans), ["test"]);
        assert!(runs.begin(&scans).is_ok(), "the listing freed its slots");
    }
}

#[test]
fn a_first_launch_exit_5_through_the_capture_gate_is_an_error() {
    let runs = RunSession::default();
    let scans = stored_scans();

    let outcome = list_snapshots_with(
        &runs,
        &scans,
        &mut || true,
        &mut || Ok(mount_table(&[])),
        &mut |op| {
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg("cat > /dev/null; exit 5");
            gate::capture_gate(op, command)
        },
    );

    let error = outcome.unwrap_err();
    assert!(error.contains("exited 5"), "{error}");
}

#[test]
fn a_btrfs_listing_is_listed_and_upserts_nothing() {
    let runs = RunSession::default();
    let scans = stored_scans();

    let (outcome, launched) = list_with(
        &runs,
        &scans,
        true,
        vec![Ok(gate::Captured::Document(btrfs_document()))],
    );

    assert!(
        matches!(
            &outcome,
            Ok(SnapshotsOutcome::Listed {
                view: SnapshotsView::Btrfs { filesystems },
            }) if filesystems.len() == 1
        ),
        "{outcome:?}"
    );
    assert_eq!(launched, [PrivilegedOp::SnapshotList], "no QgroupShow");
    assert_eq!(category_ids(&scans), ["test"]);
}

#[test]
fn a_relist_that_is_skipped_fails_or_is_btrfs_leaves_no_snapshots_category() {
    let qgroups = serde_json::to_string(&QgroupReading {
        filesystems: Vec::new(),
    })
    .unwrap();
    let relists: [(bool, Vec<Result<gate::Captured, String>>); 5] = [
        (false, Vec::new()),
        (
            true,
            vec![Ok(gate::Captured::Skipped(GateSkipReason::PolkitDismissed))],
        ),
        (true, vec![Err("the query exited 5".to_owned())]),
        (
            true,
            vec![Ok(gate::Captured::Document("not json".to_owned()))],
        ),
        (true, vec![Ok(gate::Captured::Document(btrfs_document()))]),
    ];
    for (installed, answers) in relists {
        let runs = RunSession::default();
        let scans = stored_scans();
        let (first, _) = list_with(
            &runs,
            &scans,
            true,
            vec![
                Ok(gate::Captured::Document(snapper_document())),
                Ok(gate::Captured::Document(qgroups.clone())),
            ],
        );
        assert!(first.is_ok(), "{first:?}");
        assert_eq!(category_ids(&scans), ["test", "snapper"]);

        let (_relist, _) = list_with(&runs, &scans, installed, answers);

        assert_eq!(category_ids(&scans), ["test"]);
        let selection = [PathBuf::from("snapper:root/412")];
        assert!(matches!(
            plan_for_selection(&scans, &selection, &[]),
            Err(RunError::Selection(SelectionError::UnknownPath(_))),
        ));
    }
}

#[test]
fn a_relist_through_the_capture_gate_exiting_126_leaves_no_snapshots_category() {
    let runs = RunSession::default();
    let scans = stored_scans();
    let (first, _) = list_with(
        &runs,
        &scans,
        true,
        vec![Ok(gate::Captured::Document(snapper_document()))],
    );
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(category_ids(&scans), ["test", "snapper"]);

    let outcome = list_snapshots_with(
        &runs,
        &scans,
        &mut || true,
        &mut || Ok(mount_table(&[])),
        &mut |op| {
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg("cat > /dev/null; exit 126");
            gate::capture_gate(op, command)
        },
    );

    assert_eq!(
        outcome,
        Ok(SnapshotsOutcome::Skipped {
            reason: GateSkipReason::PolkitDismissed
        })
    );
    assert_eq!(category_ids(&scans), ["test"]);
}

#[test]
fn a_listing_is_refused_while_a_run_a_scan_or_another_listing_holds_a_slot() {
    let runs = RunSession::default();
    let scans = stored_scans();

    let run = runs.begin(&scans).unwrap();
    let (outcome, launched) = list_with(&runs, &scans, true, Vec::new());
    assert!(outcome.is_err(), "{outcome:?}");
    assert!(launched.is_empty());
    drop(run);

    let scan = scans.begin().unwrap();
    let (outcome, launched) = list_with(&runs, &scans, true, Vec::new());
    let error = outcome.unwrap_err();
    assert!(error.contains("Scan"), "{error}");
    assert!(launched.is_empty());
    drop(scan);

    let listing = runs.begin_listing(&scans).unwrap();
    let (outcome, launched) = list_with(&runs, &scans, true, Vec::new());
    assert!(outcome.is_err(), "{outcome:?}");
    assert!(launched.is_empty());
    assert!(matches!(runs.begin(&scans), Err(RunError::Listing)));
    assert!(matches!(scans.begin(), Err(ScanError::Listing)));
    assert!(!runs.stop(), "a listing is not a Run to stop");
    drop(listing);

    assert!(runs.begin(&scans).is_ok());
}

#[test]
fn cancel_scan_returns_false_while_a_listing_or_a_run_holds_the_slots_and_true_for_a_scan() {
    let runs = RunSession::default();
    let scans = ScanSession::default();

    let listing = runs.begin_listing(&scans).unwrap();
    assert!(!scans.cancel(), "a listing is not a Scan to cancel");
    drop(listing);

    let run = runs.begin(&scans).unwrap();
    assert!(!scans.cancel(), "a Run is not a Scan to cancel");
    drop(run);

    let scan = scans.begin().unwrap();
    assert!(scans.cancel());
    assert!(scan.cancel_flag().load(Ordering::Relaxed));
}

#[test]
fn a_run_or_a_scan_refused_during_a_listing_names_the_listing_and_the_polkit_dialog() {
    let runs = RunSession::default();
    let scans = ScanSession::default();
    let _listing = runs.begin_listing(&scans).unwrap();
    let expected = "Snapshots are being listed; answer or dismiss the polkit dialog first.";

    let run = runs.begin(&scans).unwrap_err();
    assert!(matches!(run, RunError::Listing), "{run:?}");
    assert_eq!(run.to_string(), expected);
    assert_eq!(scans.begin().unwrap_err().to_string(), expected);
    let (outcome, _) = list_with(&runs, &scans, true, Vec::new());
    assert_eq!(outcome.unwrap_err(), expected);
}

#[test]
fn an_ext4_scanned_volume_upserts_every_snapshot_unavailable() {
    let scans = stored_scans();
    let root = scans.read_last(|last| last.roots[0].clone()).unwrap();

    let rows = list_placed(&scans, Some("/"), Ok(mount_table(&[&root])));

    assert_eq!(rows.len(), 3);
    for reason in reasons_but_live(&rows) {
        assert_eq!(
            reason,
            Some("The scanned Volume is not btrfs; scan the Volume this snapshot is on to delete it.")
        );
    }
    let selection = [PathBuf::from("snapper:root/412")];
    assert!(matches!(
        plan_for_selection(&scans, &selection, &[]),
        Err(RunError::Plan(PlanError::Unavailable { .. }))
    ));
}

#[test]
fn a_config_on_another_filesystem_or_of_an_unknown_one_upserts_unavailable_rows() {
    let (scans, root) = stored_btrfs_scans();
    let other = "Its config's subvolume is on another Volume; scan that Volume to delete it.";
    let unknown = "Leteo can't tell which Volume this config is on.";
    let unread = || Err(std::io::Error::other("no table"));
    let cases: [(Option<&str>, std::io::Result<String>, &str); 4] = [
        (Some("/"), Ok(mount_table(&[&root])), other),
        (None, Ok(mount_table(&[&root])), unknown),
        (Some("/"), unread(), unknown),
        (Some("/"), Ok("not a mount table".to_owned()), unknown),
    ];
    for (subvolume, table, reason) in cases {
        let rows = list_placed(&scans, subvolume, table);
        assert_eq!(rows.len(), 3);
        assert_eq!(reasons_but_live(&rows), [Some(reason), Some(reason)]);
    }
}

#[test]
fn a_config_whose_subvolume_mount_is_on_the_scanned_volume_plans_one_snapper_delete() {
    let (scans, root) = stored_btrfs_scans();
    let subvolume = root.display().to_string();

    let rows = list_placed(
        &scans,
        Some(&subvolume),
        Ok(mount_table(&[&root, &root.join("deeper")])),
    );

    assert_eq!(reasons_but_live(&rows), [None, None]);
    let selection = [
        PathBuf::from("snapper:root/412"),
        PathBuf::from("snapper:root/413"),
    ];
    let (_, plan) = plan_for_selection(&scans, &selection, &[]).unwrap();
    let [step] = plan.steps() else {
        panic!("expected one Step, got {:?}", plan.steps());
    };
    assert_eq!(
        step.kind(),
        &leteo_core::domain::StepKind::Privileged {
            op: PrivilegedOp::SnapperDelete {
                config: "root".into(),
                ids: vec![412, 413],
            },
        }
    );
}

#[test]
fn a_listing_with_no_stored_scan_is_refused_without_a_launch() {
    let runs = RunSession::default();
    let scans = ScanSession::default();

    let (outcome, launched) = list_with(&runs, &scans, true, Vec::new());

    assert!(outcome.is_err(), "{outcome:?}");
    assert!(launched.is_empty());
    assert!(runs.begin(&scans).is_ok(), "the listing freed its slots");
}

/// A btrfs Volume with UUID `uuid`, mounted at `/` and at `root`.
fn btrfs_volume(uuid: &str, root: &Path) -> Volume {
    Volume {
        uuid: uuid.into(),
        fs_type: "btrfs".into(),
        ..volume(&[Path::new("/"), root])
    }
}

/// Lists the snapshots of the Volume `volume_id` into `scans`, with
/// `detected` as the fresh Volume reading and each launch answered by the
/// next of `answers`; returns the outcome, the ops launched and how many
/// times the Volumes were read.
fn list_for(
    scans: &ScanSession,
    volume_id: &str,
    detected: Result<Vec<Volume>, String>,
    answers: Vec<Result<gate::Captured, String>>,
    table: String,
) -> (Result<SnapshotsOutcome, String>, Vec<PrivilegedOp>, usize) {
    let runs = RunSession::default();
    let mut answers = answers.into_iter();
    let mut launched = Vec::new();
    let mut reads = 0;
    let outcome = list_snapshots_for(
        &runs,
        scans,
        volume_id,
        &mut || {
            reads += 1;
            detected.clone()
        },
        &mut || true,
        &mut || Ok(table.clone()),
        &mut |op| {
            launched.push(op.clone());
            answers
                .next()
                .unwrap_or_else(|| Err("no answer left".to_owned()))
        },
    );
    assert!(runs.begin(scans).is_ok(), "the listing freed its slots");
    (outcome, launched, reads)
}

/// A snapper listing of a `root` config on `root`, then an empty qgroup reading.
fn snapper_answers(root: &Path) -> Vec<Result<gate::Captured, String>> {
    let qgroups = serde_json::to_string(&QgroupReading {
        filesystems: Vec::new(),
    })
    .unwrap();
    vec![
        Ok(gate::Captured::Document(snapper_document_of(Some(
            &root.display().to_string(),
        )))),
        Ok(gate::Captured::Document(qgroups)),
    ]
}

#[test]
fn a_listing_with_no_stored_scan_reads_the_volume_fresh_and_stores_the_snapshots_alone() {
    let root = fixture();
    let scans = ScanSession::default();
    let fresh = btrfs_volume("fresh-uuid", &root);

    let (outcome, launched, reads) = list_for(
        &scans,
        "fresh-uuid",
        Ok(vec![volume(&[Path::new("/x")]), fresh.clone()]),
        snapper_answers(&root),
        mount_table(&[&root]),
    );

    assert!(
        matches!(outcome, Ok(SnapshotsOutcome::Listed { .. })),
        "{outcome:?}"
    );
    assert_eq!(launched.len(), 2);
    assert_eq!(reads, 1);
    let last = scans.last_scan().unwrap();
    assert!(!last.walked, "a stand-in, not a Scan");
    assert_eq!(last.volume, fresh);
    assert!(last.roots.is_empty());
    assert!(last.report.snapper_configured);
    assert_eq!(category_ids(&scans), ["snapper"]);
    // The listed snapshots are Plan input; they are on the fresh Volume.
    let selection = [PathBuf::from("snapper:root/412")];
    assert!(plan_for_selection(&scans, &selection, &[]).is_ok());
    // No rescan builds on a stand-in that walked nothing.
    let rescan = crate::adapters::scan::run_rescan(
        &scans,
        scans.begin().unwrap(),
        "snapper",
        &leteo_core::domain::Settings::default(),
        &mut |_| {},
    );
    assert!(
        matches!(rescan, Err(ScanError::NoPreviousScan)),
        "{rescan:?}"
    );
}

#[test]
fn a_listing_of_the_stored_scans_volume_never_reads_the_volumes() {
    let (scans, root) = stored_btrfs_scans();
    let uuid = scans.read_last(|last| last.volume.uuid.clone()).unwrap();

    let (outcome, _, reads) = list_for(
        &scans,
        &uuid,
        Err("not read".into()),
        snapper_answers(&root),
        mount_table(&[&root]),
    );

    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(reads, 0);
    assert!(scans.last_scan().unwrap().walked, "still the Scan");
    assert_eq!(category_ids(&scans), ["snapper"]);
}

#[test]
fn a_listing_of_another_volume_keeps_the_stored_scan_until_snapper_lists() {
    let (scans, root) = stored_btrfs_scans();
    let before = scans.last_scan().unwrap().report;
    let other = btrfs_volume("other-uuid", &root);

    // Dismissed: nothing is stored, the Scan of the first Volume stays.
    let (outcome, _, _) = list_for(
        &scans,
        "other-uuid",
        Ok(vec![other.clone()]),
        vec![Ok(gate::Captured::Skipped(GateSkipReason::PolkitDismissed))],
        mount_table(&[&root]),
    );
    assert!(
        matches!(outcome, Ok(SnapshotsOutcome::Skipped { .. })),
        "{outcome:?}"
    );
    assert_eq!(scans.last_scan().unwrap().report, before);

    // Listed: the stand-in for the shown Volume replaces it.
    let (outcome, _, _) = list_for(
        &scans,
        "other-uuid",
        Ok(vec![other]),
        snapper_answers(&root),
        mount_table(&[&root]),
    );
    assert!(outcome.is_ok(), "{outcome:?}");
    let last = scans.last_scan().unwrap();
    assert_eq!(last.volume.uuid, "other-uuid");
    assert!(!last.walked);
}

#[test]
fn a_listing_of_a_volume_no_longer_mounted_is_refused_without_a_launch() {
    let scans = ScanSession::default();

    let (outcome, launched, _) = list_for(
        &scans,
        "gone-uuid",
        Ok(Vec::new()),
        Vec::new(),
        mount_table(&[]),
    );
    assert!(outcome.unwrap_err().contains("gone-uuid"));
    assert!(launched.is_empty());

    let (outcome, launched, _) = list_for(
        &scans,
        "gone-uuid",
        Err("findmnt failed".into()),
        Vec::new(),
        mount_table(&[]),
    );
    assert_eq!(outcome.unwrap_err(), "findmnt failed");
    assert!(launched.is_empty());
    assert!(scans.last_scan().is_none());
}

/// A directory at the relative path `path`, so under the working
/// directory, removed with its top component on drop.
struct CwdDir(PathBuf);

impl CwdDir {
    fn new(path: &Path) -> Self {
        fs::create_dir_all(path).unwrap();
        let top = path.components().next().unwrap();
        Self(PathBuf::from(top.as_os_str()))
    }
}

impl Drop for CwdDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn preflight_never_reads_a_snapshot_identifier_from_the_working_directory() {
    let root = fixture();
    let path = root.join("home/a/target");
    fs::create_dir_all(&path).unwrap();
    let (steps, ctx) = run_steps(&root, std::slice::from_ref(&path));
    let config = format!("leteo-preflight-{}", std::process::id());
    let identifier = PathBuf::from(format!("snapper:{config}/5"));
    // A directory named like the identifier, which an lstat or canonicalize
    // relative to the working directory would find.
    let _named = CwdDir::new(&identifier);
    let resolved = fs::canonicalize(&identifier).unwrap();
    let ctx = PreflightContext {
        item_devs: BTreeMap::from([(
            identifier.clone(),
            fs::symlink_metadata(&identifier).unwrap().dev(),
        )]),
        protected_paths: vec![resolved.clone()],
        ..ctx
    };
    let gated = RunStep {
        argv: Vec::new(),
        gated: true,
        op: Some(PrivilegedOp::SnapperDelete {
            config,
            ids: vec![5],
        }),
        item_paths: vec![identifier.clone()],
        occupied_paths: vec![identifier.clone()],
        removed_operands: Vec::new(),
        project_roots: Vec::new(),
        ..steps[0].clone()
    };
    let ungated = RunStep {
        gated: false,
        op: None,
        ..gated.clone()
    };
    let homes = homes(&ctx.home);
    let mounts = MountPoints::read(&ctx, &mut || Ok(live_table(&[])));

    // A user-level Step cannot show an identifier is unchanged, so it does
    // not run; nothing on disk is read for it.
    assert_eq!(
        preflight_paths(&ungated, &ctx, &homes, &mounts, &mut || true),
        PreflightResult::DeviceUnknown {
            path: identifier.clone()
        }
    );
    let sleeper = Sleeper::in_dir(&resolved);
    assert_eq!(
        in_use(&ungated, &ProcCwds::read(ctx.own_pid)),
        PreflightResult::Ok
    );
    drop(sleeper);
    // A Gate is not resolved through the working directory either: the
    // directory the identifier names there is protected, yet the Gate asks
    // polkit, and the helper re-checks the snapshot.
    assert_eq!(
        preflight_paths(&gated, &ctx, &homes, &mounts, &mut || true),
        PreflightResult::GateAsksPolkit
    );
    assert_eq!(
        preflight_paths(&gated, &ctx, &homes, &mounts, &mut || false),
        PreflightResult::GateNeedsPackage
    );
}

/// Runs the reviewed Plan for `selection` in `session` on an ext4-like
/// Volume that never settles, `df` reading `before` then `after` available
/// bytes, and `/proc` through `open_files`; returns the report and how often
/// `/proc` was read.
fn start_explaining(
    session: &ScanSession,
    selection: &[PathBuf],
    before: u64,
    after: u64,
    open_files: &mut dyn FnMut() -> OpenFdScan,
) -> (RunReport, u32) {
    let fingerprint = reviewed(session, selection);
    let runs = RunSession::default();
    let mut avail = [before, after].into_iter();
    let mut reads = 0;
    let report = start_reading(
        runs.begin(session).unwrap(),
        session,
        selection,
        &[],
        fingerprint,
        &[],
        &mut |_| vec![avail.next().map(df_of)],
        &mut || NOW,
        &mut read_mountinfo,
        &mut || true,
        &mut no_launch,
        &mut |_| Ok(()),
        Settle {
            elapsed: &mut || Duration::ZERO,
            sleep: &mut |_| panic!("an ext4 Run never settles"),
            open_files: &mut || {
                reads += 1;
                open_files()
            },
            snapper_subvolumes: &mut || None,
        },
        &mut |_| {},
    )
    .unwrap();
    (report, reads)
}

#[test]
fn a_file_the_run_deleted_but_a_process_holds_open_is_named_as_a_cause() {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let held_path = a.join("held.bin");
    fs::write(&held_path, vec![7u8; 64 * 1024]).unwrap();
    let held = fs::File::open(&held_path).unwrap();
    let session = ScanSession::default();
    session.store(last_scan(
        &root,
        vec![category("test", vec![item(&a, 100 * 1024)])],
    ));

    // Nothing comes back: the held file pins its bytes, the rest is not
    // explained. The real `/proc`, this process included.
    let (report, reads) =
        start_explaining(&session, std::slice::from_ref(&a), 1000, 1000, &mut || {
            open_files::read_from(
                Path::new("/proc"),
                0,
                Instant::now() + Duration::from_secs(10),
            )
        });

    assert_eq!(reads, 1);
    let r = &report.reconciliation;
    assert_eq!(r.not_yet_returned_bytes, Some(100 * 1024));
    let open = r
        .gap_causes
        .iter()
        .find_map(|cause| match &cause.kind {
            GapCauseKind::OpenFiles { processes, .. } => Some((cause, processes)),
            _ => None,
        })
        .expect("the held file is a cause");
    assert!(open.0.returns_on_its_own);
    assert!(
        open.0.bytes.is_some_and(|bytes| bytes >= 64 * 1024),
        "{open:?}"
    );
    assert_eq!(open.1.len(), 1, "{open:?}");
    assert_eq!(open.1[0].pid, std::process::id());
    assert!(matches!(
        r.gap_causes.last(),
        Some(GapCause {
            kind: GapCauseKind::Unexplained,
            ..
        })
    ));
    drop(held);
}

#[test]
fn proc_is_not_read_when_all_of_it_came_back() {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let session = ScanSession::default();
    session.store(last_scan(&root, vec![category("test", vec![item(&a, 30)])]));

    let (report, reads) = start_explaining(&session, &[a], 1000, 1030, &mut || {
        panic!("nothing to explain, so /proc is not read")
    });

    assert_eq!(reads, 0);
    assert_eq!(report.reconciliation.not_yet_returned_bytes, Some(0));
    assert!(report.reconciliation.gap_causes.is_empty());
}

#[test]
fn other_writes_during_the_run_clamp_not_yet_and_are_named() {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let session = ScanSession::default();
    session.store(last_scan(&root, vec![category("test", vec![item(&a, 30)])]));

    let (report, _) = start_explaining(&session, &[a], 1000, 990, &mut OpenFdScan::default);

    let r = &report.reconciliation;
    assert_eq!(r.gained_bytes, Some(-10));
    assert_eq!(r.not_yet_returned_bytes, Some(30));
    assert_eq!(r.other_writes_bytes, 10);
    let kinds: Vec<&GapCauseKind> = r.gap_causes.iter().map(|cause| &cause.kind).collect();
    assert_eq!(
        kinds,
        [
            &GapCauseKind::OtherWriters { written_bytes: 10 },
            &GapCauseKind::Unexplained
        ]
    );
}

#[test]
fn a_btrfs_volume_with_snapper_names_snapshots_and_one_without_does_not() {
    for snapper in [true, false] {
        let (session, a) = session_on("btrfs", &[]);
        let mut last = session.last_scan().unwrap();
        last.report.snapper_configured = snapper;
        session.store(last);

        let run = start_settling(&session, &[a], vec![Some(1000), Some(1000)], None);

        let kinds: Vec<GapCauseKind> = run
            .report
            .reconciliation
            .gap_causes
            .iter()
            .map(|cause| cause.kind.clone())
            .collect();
        let expected = if snapper {
            vec![
                GapCauseKind::Snapshots {
                    at_most_bytes: None,
                },
                GapCauseKind::Unexplained,
            ]
        } else {
            vec![GapCauseKind::Unexplained]
        };
        assert_eq!(kinds, expected, "snapper configured: {snapper}");
        // Interim figures are never attributed.
        assert!(settling(&run.events)
            .iter()
            .all(|(r, ..)| r.gap_causes.is_empty()));
    }
}

#[test]
fn snapshots_can_pin_at_most_what_was_deleted_from_a_snapshotted_subvolume() {
    let root = fixture();
    let paths: Vec<PathBuf> = ["a", "b", "c"]
        .iter()
        .map(|name| {
            let path = root.join(name);
            tree(&path);
            path
        })
        .collect();
    let (mut steps, _) = run_steps(&root, &paths);
    let on = |step: &mut RunStep, path: &str| {
        step.item_paths = vec![PathBuf::from(path)];
        step.removed_operands = vec![PathBuf::from(path)];
    };
    on(&mut steps[0], "/var/lib/systemd/coredump");
    on(&mut steps[1], "/home/ana/.cache/uv");
    on(&mut steps[2], "/var/cache/pacman/pkg");
    let results: Vec<StepResult> = steps
        .iter()
        .zip([660, 30_000, 9_000])
        .map(|(step, deleted_bytes)| StepResult {
            step: step.id,
            outcome: StepOutcome::Done,
            deleted_bytes,
        })
        .collect();
    let volume = volume(&[Path::new("/"), Path::new("/home"), Path::new("/var/cache")]);
    let df = |used_bytes| {
        Some(DfReading {
            avail_bytes: 0,
            used_bytes,
        })
    };
    let snapshots = |subvolumes: Option<Vec<String>>, may_pin: bool| {
        let mut reconciliation =
            reconcile(39_660, 0, &[df(100_000)], &[df(80_000)], 0, false, false);
        let mut reads = 0;
        explain_gap(
            &mut reconciliation,
            &steps,
            &results,
            &volume,
            may_pin,
            &mut Settle {
                elapsed: &mut || Duration::ZERO,
                sleep: &mut |_| {},
                open_files: &mut OpenFdScan::default,
                snapper_subvolumes: &mut || {
                    reads += 1;
                    subvolumes.clone()
                },
            },
        );
        let kinds: Vec<GapCauseKind> = reconciliation
            .gap_causes
            .into_iter()
            .map(|cause| cause.kind)
            .collect();
        (kinds, reads)
    };

    let (kinds, reads) = snapshots(Some(vec!["/".into()]), true);
    assert_eq!(reads, 1);
    assert_eq!(
        kinds[0],
        GapCauseKind::Snapshots {
            at_most_bytes: Some(660)
        }
    );
    let (kinds, _) = snapshots(Some(vec!["/srv".into()]), true);
    assert_eq!(kinds, [GapCauseKind::Unexplained]);
    let (kinds, _) = snapshots(None, true);
    assert_eq!(
        kinds[0],
        GapCauseKind::Snapshots {
            at_most_bytes: None
        }
    );
    let (kinds, reads) = snapshots(Some(vec!["/".into()]), false);
    assert_eq!((kinds, reads), (vec![GapCauseKind::Unexplained], 0));
}

#[test]
fn a_failed_removal_counts_what_it_removed_before_it_failed() {
    use std::os::unix::fs::PermissionsExt;

    let root = fixture();
    let cache = root.join("home/a");
    let gone = cache.join("gone");
    let stuck = cache.join("wt/src");
    fs::create_dir_all(&gone).unwrap();
    fs::write(gone.join("big"), vec![3u8; 256 * 1024]).unwrap();
    fs::create_dir_all(&stuck).unwrap();
    fs::write(stuck.join("main.rs"), b"fn main() {}\n").unwrap();
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o555)).unwrap();
    let before = left_behind::measure(std::slice::from_ref(&cache)).unwrap();
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&cache));
    steps[0].argv = rm(&cache);
    steps[0].expected_bytes = before;

    let mut measured = Vec::new();
    let results = execute(
        &steps,
        &ctx,
        &StopHandle::default(),
        &mut Gates {
            wait: &GateWait::default(),
            helper_installed: &mut || true,
            launch: &mut no_launch,
        },
        &mut root_on_disk,
        &mut |trees| {
            measured.push(trees.to_vec());
            left_behind::measure(trees)
        },
        &mut |_| {},
    );
    let left = left_behind::measure(std::slice::from_ref(&cache));
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o755)).unwrap();

    // Root removes inside a read-only directory, so the Step is done there.
    if results[0].outcome == StepOutcome::Done {
        return;
    }
    assert!(matches!(results[0].outcome, StepOutcome::Failed { .. }));
    assert_eq!(measured, [vec![cache]]);
    let left = left.unwrap();
    assert!(left > 0 && left < before, "left {left} of {before}");
    assert_eq!(results[0].deleted_bytes, before - left);
}

#[test]
fn only_an_ungated_removal_that_failed_or_stopped_is_measured() {
    let root = fixture();
    let a = root.join("home/a");
    tree(&a);
    let (mut steps, ctx) = run_steps(&root, std::slice::from_ref(&a));
    steps[0].argv = vec!["/usr/bin/false".to_owned()];
    let expected = steps[0].expected_bytes;

    let run = |steps: &[RunStep], left: Option<u64>| {
        let mut calls = 0;
        let results = execute(
            steps,
            &ctx,
            &StopHandle::default(),
            &mut Gates {
                wait: &GateWait::default(),
                helper_installed: &mut || true,
                launch: &mut no_launch,
            },
            &mut root_on_disk,
            &mut |_| {
                calls += 1;
                left
            },
            &mut |_| {},
        );
        (results[0].deleted_bytes, calls)
    };

    assert_eq!(run(&steps, Some(100)), (expected - 100, 1));
    assert_eq!(run(&steps, Some(expected * 2)), (0, 1));
    assert_eq!(run(&steps, None), (0, 1));
    let mut nothing_named = steps.clone();
    nothing_named[0].removed_operands.clear();
    assert_eq!(run(&nothing_named, Some(0)), (0, 0));
    steps[0].argv = rm(&a);
    assert_eq!(run(&steps, Some(0)), (expected, 0));
}

/// A Step whose command names no path, as `go clean -cache` does, for the
/// tree at `path`; its program is `/usr/bin/true`, so it deletes nothing.
fn step_naming_no_path(root: &Path, path: &Path) -> (RunStep, PreflightContext) {
    let (step, ctx) = step_and_context(root, path, Vec::new(), std::process::id());
    let step = RunStep {
        argv: vec!["/usr/bin/true".to_owned()],
        removed_operands: Vec::new(),
        ..step
    };
    (step, ctx)
}

#[test]
fn a_step_whose_tool_would_clean_another_directory_now_is_refused_and_never_starts() {
    let root = fixture();
    let path = root.join("home/a");
    tree(&path);
    let (step, ctx) = step_naming_no_path(&root, &path);
    let moved = PreflightContext {
        cleaned_dir: |_, _| Some(Ok(PathBuf::from("/data/moved"))),
        ..ctx.clone()
    };
    let silent = PreflightContext {
        cleaned_dir: |_, _| Some(Err("go exited with status 1".to_owned())),
        ..ctx
    };
    for (ctx, want) in [
        (
            moved,
            PreflightResult::ToolCleansElsewhere {
                path: path.clone(),
                cleans: PathBuf::from("/data/moved"),
            },
        ),
        (
            silent,
            PreflightResult::Unreadable {
                path: path.clone(),
                error: "go exited with status 1".to_owned(),
            },
        ),
    ] {
        let (results, events) = execute_all(std::slice::from_ref(&step), &ctx);
        assert_eq!(
            results[0].outcome,
            StepOutcome::Skipped { preflight: want },
            "{events:?}"
        );
        assert!(!events.contains(&RunEvent::StepStarted { step: step.id }));
    }
}

#[test]
fn a_step_whose_tool_still_cleans_the_path_shown_runs() {
    let root = fixture();
    // One path every test may name, since the seam captures nothing.
    let path = PathBuf::from(format!("/dev/shm/leteo-cleaned-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    let (step, ctx) = step_naming_no_path(&root, &path);
    let ctx = PreflightContext {
        cleaned_dir: |_, _| {
            Some(Ok(PathBuf::from(format!(
                "/dev/shm/leteo-cleaned-{}",
                std::process::id()
            ))))
        },
        ..ctx
    };
    let (results, _) = execute_all(&[step], &ctx);
    fs::remove_dir(&path).unwrap();
    assert_eq!(results[0].outcome, StepOutcome::Done);
}

#[test]
fn only_a_command_that_names_no_path_is_asked_about() {
    let argv = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();
    let home = Path::new("/nonexistent");
    let rm = argv(&["rm", "-rf", "--one-file-system", "--", "/nonexistent/x"]);
    assert_eq!(preflight::cleaned_dir(&rm, home), None);
    // go with arguments nothing here emits: refused without running it.
    let go = argv(&["go", "clean", "-testcache"]);
    assert!(matches!(preflight::cleaned_dir(&go, home), Some(Err(_))));
}
