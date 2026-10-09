//! The Run adapter on Scans stored by hand. Fixtures live under the temp
//! dir and are never deleted; `home` is always a fixture subdirectory,
//! never the real `$HOME`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use leteo_core::domain::{
    Category, CategoryResult, CleanMethod, Item, NotRunReason, OutputStream, PinIndex, PlanError,
    PreflightResult, PrivilegedOp, Protected, Safety, ScanItem, ScanReport, ScanResult,
    SelectionError, Staleness, StepId, StepOutcome, StepResult, UnsafePath, Volume, VolumeMount,
};

use super::exec::{execute, step_command, StopHandle, LINE_BYTES, STEP_LINE_LIMIT};
use super::preflight::{preflight_step, read_mountinfo, MountPoints, MOUNTINFO};
use super::*;
use crate::adapters::run_history;
use crate::adapters::scan::{item_devs, LastScan, ScanError};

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
    }
}

fn scan_item(item: Item) -> ScanItem {
    let command = item.clean.display();
    ScanItem {
        item,
        preselected: false,
        protected: false,
        size_complete: true,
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
        plan_for_selection(&session, &selection),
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
    match plan_for_selection(&session, std::slice::from_ref(&unknown)) {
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
        plan_for_selection(&session, &[]),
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

    let (scan, plan) = plan_for_selection(&session, std::slice::from_ref(&selected)).unwrap();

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
    plan_for_selection(session, selection)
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
    let results = preflight_selection(session, selection, fingerprint, protected_paths).unwrap();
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
        preflight_selection(&session, std::slice::from_ref(&path), fingerprint, &[]).unwrap();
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

#[test]
fn preflight_holds_a_gated_step_as_not_available_yet_and_checks_the_others() {
    let root = fixture();
    let tree = root.join("home/a/target");
    fs::create_dir_all(&tree).unwrap();
    let dumps = root.join("coredump");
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
        vec![category("test", vec![item(&tree, 10), gated])],
    ));
    let selection = [tree.clone(), dumps.clone()];
    let (_, plan) = plan_for_selection(&session, &selection).unwrap();

    let results = preflight_selection(&session, &selection, plan.fingerprint(), &[]).unwrap();

    let expected: Vec<StepPreflight> = plan
        .steps()
        .iter()
        .map(|step| StepPreflight {
            step: step.id(),
            result: if step.needs_root() {
                PreflightResult::GateNotAvailableYet
            } else {
                PreflightResult::Ok
            },
        })
        .collect();
    assert_eq!(results, expected);
    assert_eq!(
        plan.steps().iter().filter(|step| step.needs_root()).count(),
        1
    );
    assert!(tree.is_dir());
    assert!(dumps.is_dir());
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

    match preflight_selection(&session, std::slice::from_ref(&path), other, &[]) {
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
    let (_, plan) = plan_for_selection(&session, &paths).unwrap();
    let (plan, ctx, _) = reviewed_plan(&session, &paths, plan.fingerprint(), &[]).unwrap();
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
    let results = preflight_all(&plan, &ctx, &mounts, &procs);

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
    let (scan, plan) = plan_for_selection(&session, &[path.to_path_buf()]).unwrap();
    let step = RunStep {
        project_roots,
        ..RunStep::of(&plan.steps()[0])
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
        preflight_step(&step, &ctx, &mut read_mountinfo),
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
        preflight_step(&step, &ctx, &mut read_mountinfo),
        PreflightResult::Ok
    );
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
    let (_, ctx, _) = reviewed_plan(&session, &selection, fingerprint, &[]).unwrap();
    assert!(!ctx.mount_points.iter().any(|m| m.starts_with(&path)));
    let table = live_table(&[&path]);

    let results = preflight_selection_reading(&session, &selection, fingerprint, &[], &mut || {
        Ok(table.clone())
    })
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
        fingerprint,
        &[],
        &mut |_| unreachable!("a refused Run reads no available bytes"),
        &mut || unreachable!("a refused Run reads no clock"),
        &mut || Ok(table.clone()),
        &mut |_| unreachable!("a refused Run writes no history"),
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
        &mut || Ok(table.clone()),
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
        let results =
            preflight_selection_reading(&session, &selection, fingerprint, &[], &mut read).unwrap();
        let results: Vec<_> = results.into_iter().map(|r| r.result).collect();
        assert!(results.contains(&PreflightResult::GateNotAvailableYet));
        assert_eq!(
            results
                .into_iter()
                .filter(|r| *r != PreflightResult::GateNotAvailableYet)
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

    let results =
        preflight_selection_reading(&session, &paths, fingerprint, &[], &mut counted).unwrap();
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
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut counted,
        &mut |_| Ok(()),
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
    let (scan, plan) = plan_for_selection(&session, paths).unwrap();
    let steps = paths
        .iter()
        .map(|path| {
            let step = plan
                .steps()
                .iter()
                .find(|step| step.item_paths() == std::slice::from_ref(path))
                .unwrap();
            RunStep::of(step)
        })
        .collect();
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    (steps, ctx)
}

/// Executes `steps`, returning their results and every event sent.
fn execute_all(steps: &[RunStep], ctx: &PreflightContext) -> (Vec<StepResult>, Vec<RunEvent>) {
    let mut events = Vec::new();
    let results = execute(
        steps,
        ctx,
        &StopHandle::default(),
        &mut read_mountinfo,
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
        execute(&steps, &ctx, &handle, &mut read_mountinfo, &mut |event| {
            if matches!(event, RunEvent::Line { .. }) {
                lines += 1;
                // Every line it may send is sent; stop it past them.
                if lines == STEP_LINE_LIMIT {
                    stopper.request();
                }
            }
            let _ = sender.send(event);
        })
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
    let (scan, plan) = plan_for_selection(&session, std::slice::from_ref(&path)).unwrap();
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    let mut step = RunStep::of(&plan.steps()[0]);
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

#[test]
fn a_gated_step_is_not_run_or_spawned_and_the_steps_after_it_run() {
    let root = fixture();
    let tree_path = root.join("home/a/target");
    tree(&tree_path);
    let dumps = root.join("coredump");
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
        vec![category("test", vec![item(&tree_path, 10), gated])],
    ));
    let selection = [tree_path.clone(), dumps.clone()];
    let (scan, plan) = plan_for_selection(&session, &selection).unwrap();
    let ctx = PreflightContext::of(&session.last_scan().unwrap(), &scan);
    let mut steps: Vec<RunStep> = plan.steps().iter().map(RunStep::of).collect();
    steps.sort_by_key(|step| !step.gated);
    assert!(steps[0].gated && !steps[1].gated);
    // Were the Gate ever spawned, this would leave a trace.
    let trace = root.join("spawned");
    steps[0].argv = vec!["/usr/bin/mkdir".to_owned(), trace.display().to_string()];

    let (results, events) = execute_all(&steps, &ctx);

    assert_eq!(
        outcomes(&results),
        [
            StepOutcome::NotRun {
                reason: NotRunReason::GateNotAvailableYet,
            },
            StepOutcome::Done,
        ],
    );
    assert!(!trace.exists());
    assert!(dumps.is_dir());
    assert!(!tree_path.exists());
    assert!(!events.contains(&RunEvent::StepStarted { step: steps[0].id }));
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
    let (_, plan) = plan_for_selection(&session, &selection).unwrap();
    assert_eq!(
        plan.steps()[0].item_paths(),
        std::slice::from_ref(&ordinary)
    );
    let mut events = Vec::new();

    let refused = start(
        RunSession::default().begin(&session).unwrap(),
        &session,
        &selection,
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
    let (_, plan) = plan_for_selection(&session, &selection).unwrap();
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

/// Runs the reviewed Plan for `selection` in `session`, reading the
/// available bytes on the touched mount targets through `read_avail` and the
/// time as [`NOW`].
fn start_selection(
    session: &ScanSession,
    selection: &[PathBuf],
    read_avail: &mut dyn FnMut(&[String]) -> Vec<Option<u64>>,
) -> (RunReport, Vec<RunEvent>) {
    let fingerprint = reviewed(session, selection);
    let mut events = Vec::new();
    let report = start_reading(
        RunSession::default().begin(session).unwrap(),
        session,
        selection,
        fingerprint,
        &[],
        read_avail,
        &mut || NOW,
        &mut read_mountinfo,
        &mut |_| Ok(()),
        &mut |event| events.push(event),
    )
    .unwrap();
    (report, events)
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
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut |_| Ok(()),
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
fn a_plan_of_only_gates_reads_the_volumes_first_mount() {
    let root = fixture();
    let dumps = root.join("coredump");
    fs::create_dir_all(&dumps).unwrap();
    let gated = Item {
        clean: CleanMethod::Privileged {
            op: PrivilegedOp::CoredumpClean,
        },
        ..item(&dumps, 20)
    };
    let session = ScanSession::default();
    session.store(last_scan(&root, vec![category("test", vec![gated])]));
    let mut readings = Vec::new();
    let mut avail = [1000, 1000].into_iter();

    let (report, _) = start_selection(&session, std::slice::from_ref(&dumps), &mut |targets| {
        readings.push(targets.to_vec());
        vec![avail.next()]
    });

    assert_eq!(
        outcomes(&report.steps),
        [StepOutcome::NotRun {
            reason: NotRunReason::GateNotAvailableYet,
        }]
    );
    let targets = vec![root.display().to_string()];
    assert_eq!(readings, [targets.clone(), targets]);
    assert!(dumps.is_dir());
    let reconciliation = &report.reconciliation;
    assert_eq!(reconciliation.avail_before_bytes, Some(1000));
    assert_eq!(reconciliation.avail_after_bytes, Some(1000));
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
        &mut |_| panic!("read a target the Scan never recorded"),
    );

    assert_eq!(readings, [None]);
}

/// Runs one Item on a scanned Volume of `fs_type` mounted with a 120 s
/// commit interval, and returns the report and how often avail was read.
fn run_on(fs_type: &str) -> (RunReport, u32) {
    let root = fixture();
    let a = root.join("home/a/target");
    tree(&a);
    let session = ScanSession::default();
    let mut last = last_scan(&root, vec![category("test", vec![item(&a, 30)])]);
    for volume in [&mut last.volume, &mut last.report.volume] {
        volume.fs_type = fs_type.into();
        for mount in &mut volume.mounts {
            mount.options.push("commit=120".into());
        }
    }
    session.store(last);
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
fn a_run_on_btrfs_is_flagged_as_may_still_be_settling_without_waiting() {
    let started = Instant::now();

    let (report, calls) = run_on("btrfs");

    assert!(report.reconciliation.may_still_be_settling);
    assert_eq!(calls, 2, "read once before and once after, never re-read");
    assert_eq!(report.reconciliation.gained_bytes, Some(30));
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "the Run flags the commit interval rather than waiting it out"
    );
}

#[test]
fn a_run_on_ext4_is_not_flagged_as_may_still_be_settling() {
    let (report, calls) = run_on("ext4");

    assert!(!report.reconciliation.may_still_be_settling);
    assert_eq!(calls, 2);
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
    let first = steps[0].id;
    let (sender, events) = mpsc::channel();
    let started = Instant::now();
    let run = thread::spawn(move || {
        let results = execute(
            &steps,
            &ctx,
            handle.as_ref(),
            &mut read_mountinfo,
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
        &mut read_mountinfo,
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
        fingerprint,
        &[],
        &mut |targets| {
            readings.push((targets.to_vec(), big.exists(), small.exists()));
            vec![avail.next()]
        },
        &mut || NOW,
        &mut read_mountinfo,
        &mut |record| {
            recorded.push(record.clone());
            Ok(())
        },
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
        fingerprint,
        &[],
        &mut |_| vec![Some(1000)],
        &mut || clock.next().unwrap(),
        &mut read_mountinfo,
        &mut |record| record_in(Some(data_dir), record),
        &mut |_| {},
    )
    .unwrap()
}

#[test]
fn a_finished_run_appends_one_history_line() {
    let root = fixture();
    let data_dir = fixture();
    let (session, paths) = session_of(&root, &["a/target", "b/target"]);
    let (_, plan) = plan_for_selection(&session, &paths).unwrap();
    let runs = RunSession::default();
    let mut clock = [100, 200].into_iter();
    let mut avail = [1000, 4072].into_iter();

    let report = start_reading(
        runs.begin(&session).unwrap(),
        &session,
        &paths,
        plan.fingerprint(),
        &[],
        &mut |_| vec![avail.next()],
        &mut || clock.next().unwrap(),
        &mut read_mountinfo,
        &mut |record| {
            assert!(
                matches!(runs.begin(&session), Err(RunError::Busy)),
                "recorded while the Run still holds its slot"
            );
            run_history::append(&data_dir, record)
        },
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
        fingerprint,
        std::slice::from_ref(&protected),
        &mut |_| unreachable!("a refused Run reads no available bytes"),
        &mut || unreachable!("a refused Run reads no clock"),
        &mut read_mountinfo,
        &mut |_| unreachable!("a refused Run writes no history"),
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
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut |record| {
            recorded.push(record.steps.clone());
            Err(std::io::Error::other("disk full"))
        },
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
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut |record| record_in(None, record),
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
        fingerprint,
        &[],
        &mut |_| Vec::new(),
        &mut || NOW,
        &mut read_mountinfo,
        &mut |record| {
            recorded.push(record.clone());
            Ok(())
        },
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(recorded.len(), 1);
    assert!(record_in(None, &recorded[0]).is_ok());
}
