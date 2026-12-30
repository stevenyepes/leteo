//! The engine on real trees under `/dev/shm` or the temp dir. Fixtures are
//! never deleted, so a `chmod 000` directory needs no cleanup. `home` is
//! always a fixture subdirectory, never the real `$HOME`.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use leteo_core::detectors::{
    asdf, bun, cache_remainder, cachedir_tag, cargo_git, cargo_registry, cargo_shared_target,
    cargo_target, chromium, composer, conda_env, conda_pkgs, cpp, dart, detector_ids, docker,
    dotnet, elixir, firefox, go_build, go_mod, gradle, haskell, hugging_face, jetbrains,
    large_file, libvirt, lm_studio, maven, mise, node_modules, npm, nvm, ollama, paru, pip, pnpm,
    podman, poetry, pyenv, python_pycache, python_venv, python_venv_unmanaged, ruby, rustup,
    sdkman, steam, thumbnails, trash, uv, vm_image, vscode, yarn, yay, zen, zig, Candidate,
    Detector, ProbeRun, Signature, StalenessSignal, REGISTRY,
};
use leteo_core::domain::{
    Category, CategoryResult, CleanMethod, DeniedReason, FoundSoFar, HostContext, Item, ItemId,
    Owner as ItemOwner, OwnerKind, Pin, Plan, PlanError, PreflightResult, PrivilegedOp,
    ProbeReading, Safety, ScanItem, ScanReport, ScanResult, SelectionError, Staleness, StepKind,
    VolumeMount, UV_CACHE,
};

use super::*;

const CACHEDIR_TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55\n";

/// [`REGISTRY`] without its Probe detectors, in the same order. The engine
/// runs every Probe in the registry it is given, so a test handed the real
/// one would spawn a real tool, such as `/usr/bin/docker`. Kept in step by
/// `walk_registry_is_the_registry_without_its_probes`.
static WALK_REGISTRY: &[Detector] = &[
    thumbnails::DETECTOR,
    trash::DETECTOR,
    jetbrains::DETECTOR,
    vscode::DETECTOR,
    firefox::DETECTOR,
    zen::DETECTOR,
    chromium::DETECTOR,
    node_modules::DETECTOR,
    python_venv::DETECTOR,
    python_venv_unmanaged::DETECTOR,
    python_pycache::DETECTOR,
    npm::DETECTOR,
    pnpm::DETECTOR,
    yarn::DETECTOR,
    bun::DETECTOR,
    uv::DETECTOR,
    pip::DETECTOR,
    poetry::DETECTOR,
    conda_pkgs::DETECTOR,
    conda_env::DETECTOR,
    go_build::DETECTOR,
    go_mod::DETECTOR,
    hugging_face::DETECTOR,
    lm_studio::DETECTOR,
    cargo_registry::DETECTOR,
    cargo_git::DETECTOR,
    rustup::DETECTOR,
    nvm::DETECTOR,
    sdkman::DETECTOR,
    pyenv::DETECTOR,
    asdf::DETECTOR,
    mise::DETECTOR,
    cargo_shared_target::DETECTOR,
    cargo_target::DETECTOR,
    gradle::CACHE,
    gradle::BUILD,
    gradle::PROJECT_CACHE,
    maven::REPOSITORY,
    maven::TARGET,
    dotnet::NUGET,
    dotnet::BIN,
    dotnet::OBJ,
    cpp::CMAKE_BUILD,
    cpp::CMAKE_IN_SOURCE,
    cpp::CCACHE,
    ruby::GEMS,
    ruby::BUNDLE,
    composer::CACHE,
    composer::VENDOR,
    dart::PUB_CACHE,
    dart::DART_TOOL,
    dart::BUILD,
    zig::GLOBAL_CACHE,
    zig::ZIG_CACHE,
    zig::ZIG_CACHE_LEGACY,
    zig::ZIG_OUT,
    haskell::STACK_WORK,
    haskell::DIST_NEWSTYLE,
    haskell::STACK_PROGRAMS,
    haskell::STACK_CACHE,
    haskell::CABAL_STORE,
    elixir::BUILD,
    elixir::DEPS,
    elixir::HEX,
    elixir::MIX,
    paru::DETECTOR,
    yay::DETECTOR,
    steam::PREFIX,
    steam::SHADER_CACHE,
    cachedir_tag::DETECTOR,
];

#[test]
fn walk_registry_is_the_registry_without_its_probes() {
    let walk: Vec<&str> = WALK_REGISTRY.iter().map(|d| d.id).collect();
    let expected: Vec<&str> = REGISTRY
        .iter()
        .filter(|d| !matches!(d.signature, Signature::Probe { .. }))
        .map(|d| d.id)
        .collect();
    assert_eq!(walk, expected);
}

/// A new, empty directory under `/dev/shm` when it is a writable directory,
/// else under the temp dir.
fn fixture() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("leteo-scan-{}-{nanos}-{n}", std::process::id());
    // Compressed or delayed-allocation filesystems such as ZFS report
    // st_blocks lazily, and these tests compare on-disk bytes; tmpfs does not.
    let shm = Path::new("/dev/shm");
    if shm.is_dir() && fs::create_dir(shm.join(&name)).is_ok() {
        return shm.join(name);
    }
    let dir = std::env::temp_dir().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// Deterministic, incompressible bytes (SplitMix64), so a fixture's sizes
/// survive filesystems that compress.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bytes.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

/// Waits until each file's blocks cover its length. ZFS reports one block for
/// fresh data until its transaction group commits, a few seconds later.
fn settle(paths: &[PathBuf]) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline
        && paths
            .iter()
            .any(|p| disk(p) < fs::symlink_metadata(p).unwrap().len())
    {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn disk(path: &Path) -> u64 {
    fs::symlink_metadata(path).unwrap().blocks() * 512
}

/// The on-disk bytes under `root`, root included, as du counts them: every
/// entry lstat-ed, each `(dev, ino)` once, symlinks never followed.
fn du(root: &Path) -> u64 {
    fn walk(path: &Path, seen: &mut HashSet<(u64, u64)>) -> u64 {
        let meta = fs::symlink_metadata(path).unwrap();
        let mut bytes = 0;
        if seen.insert((meta.dev(), meta.ino())) {
            bytes += meta.blocks() * 512;
        }
        // An unreadable directory counts only its own inode.
        if meta.is_dir() {
            for entry in fs::read_dir(path).into_iter().flatten() {
                bytes += walk(&entry.unwrap().path(), seen);
            }
        }
        bytes
    }
    walk(root, &mut HashSet::new())
}

fn volume(root: &Path) -> Volume {
    Volume {
        uuid: "0f1e2d3c-test".into(),
        fs_type: "ext4".into(),
        encrypted: false,
        size_bytes: 1 << 40,
        used_bytes: 1 << 39,
        avail_bytes: 1 << 39,
        mounts: vec![VolumeMount {
            target: root.display().to_string(),
            fsroot: "/".into(),
            subvolume: None,
            options: vec!["rw".into()],
        }],
        contains_home: true,
    }
}

/// A Scan of `root` with `root/home` as home, an empty host, default
/// settings and the production file-pass thresholds.
struct Run {
    root: PathBuf,
    home: PathBuf,
    host: HostContext,
    settings: Settings,
    files: FileFloors,
}

impl Run {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            home: root.join("home"),
            host: HostContext::default(),
            settings: Settings::default(),
            files: FileFloors::SCAN,
        }
    }

    fn input(&self, registry: &'static [Detector]) -> ScanInput<'_> {
        ScanInput {
            volume: volume(&self.root),
            roots: vec![self.root.clone()],
            skip: BTreeSet::new(),
            home: &self.home,
            host: &self.host,
            settings: &self.settings,
            now: 1_800_000_000,
            registry,
            threads: NonZeroUsize::new(4).unwrap(),
            probe_timeout: Duration::from_secs(5),
            // Off, so a test's progress and probe runs stay deterministic;
            // the early pass has tests of its own.
            early_findings: false,
        }
    }

    fn report(&self, registry: &'static [Detector]) -> ScanReport {
        let outcome = scan_with_clock(
            &self.input(registry),
            self.files,
            &AtomicBool::new(false),
            &mut || 0,
            &mut |_| {},
        );
        match outcome.unwrap() {
            ScanOutcome::Completed { report } => *report,
            ScanOutcome::Cancelled => panic!("the Scan was cancelled"),
        }
    }
}

fn items(report: &ScanReport) -> Vec<&ScanItem> {
    report.categories.iter().flat_map(|c| &c.items).collect()
}

fn item_bytes(report: &ScanReport) -> u64 {
    items(report).iter().map(|i| i.item.size_bytes).sum()
}

fn locked_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
}

fn remove_tree(c: &Candidate<'_>) -> CleanMethod {
    CleanMethod::RemoveTree {
        path: c.dir.path.clone(),
    }
}

fn never_orphaned(_: &Candidate<'_>) -> bool {
    false
}

/// A one-detector registry claiming exactly `path`.
fn known_path_registry(path: &Path) -> &'static [Detector] {
    Box::leak(Box::new([known_path_detector(path)]))
}

/// A detector, `test-known`, claiming exactly `path`.
fn known_path_detector(path: &Path) -> Detector {
    let path: &'static str = Box::leak(path.display().to_string().into_boxed_str());
    test_detector("test-known", Signature::KnownPath { path })
}

/// A remove-tree detector with this id and signature, never pre-selected.
fn test_detector(id: &'static str, signature: Signature) -> Detector {
    Detector {
        id,
        label: "Test detector",
        signature,
        category: Category::SystemApps,
        safety: Safety::YourCall,
        staleness: StalenessSignal::Unknown,
        files_of_interest: &[],
        files_to_read: &[],
        recurrence_tip: None,
        clean: remove_tree,
        orphaned: never_orphaned,
        note: None,
    }
}

#[test]
fn scan_ignores_symlink_targets_and_counts_hard_links_once() {
    let root = fixture();
    let outside = fixture();
    write(&outside.join("big"), &noise(4 * 1024 * 1024 + 4096, 1));
    symlink(&outside, root.join("link")).unwrap();
    write(&root.join("dir/a"), &noise(64 * 1024, 2));
    fs::hard_link(root.join("dir/a"), root.join("dir/b")).unwrap();
    write(&root.join("home/proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&root.join("home/proj/cache/blob"), &noise(32 * 1024, 3));
    settle(&[
        outside.join("big"),
        root.join("dir/a"),
        root.join("home/proj/cache/blob"),
    ]);

    let report = Run::new(&root).report(WALK_REGISTRY);

    let expected = du(&root);
    assert!(disk(&root.join("dir/a")) > 0);
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), expected);
    assert!(expected < du(&outside), "{expected} >= {}", du(&outside));
    assert!(items(&report)
        .iter()
        .all(|i| !i.item.path.starts_with(&outside)));
}

#[test]
fn a_cachedir_tag_directory_is_one_item() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("blob"), &vec![b'c'; 16 * 1024]);
    // A tag inside the tagged directory is never classified.
    write(&tagged.join("inner/CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("inner/blob"), &vec![b'i'; 16 * 1024]);

    let report = Run::new(&root).report(WALK_REGISTRY);

    let all = items(&report);
    let at_tag: Vec<_> = all.iter().filter(|i| i.item.path == tagged).collect();
    assert_eq!(at_tag.len(), 1, "{all:?}");
    assert_eq!(at_tag[0].item.detector, "cachedir-tag");
    assert_eq!(at_tag[0].item.size_bytes, du(&tagged));
    assert!(at_tag[0].size_complete);
    assert!(
        !all.iter()
            .any(|i| i.item.path != tagged && i.item.path.starts_with(&tagged)),
        "{all:?}"
    );
}

/// A tagged directory outside home, such as a Flatpak runtime's fontconfig
/// cache, is the system's: no Item, and its bytes stay unclaimed (D195).
#[test]
fn a_cachedir_tag_directory_outside_home_is_not_an_item() {
    let root = fixture();
    let system = root.join("var/lib/flatpak/runtime/x/files/lib/fontconfig/cache");
    write(&system.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&system.join("blob"), &vec![b's'; 16 * 1024]);

    let report = Run::new(&root).report(WALK_REGISTRY);

    let all = items(&report);
    assert!(
        all.iter()
            .all(|i| !i.item.path.starts_with(root.join("var"))),
        "{all:?}"
    );
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn an_unreadable_directory_is_denied_and_the_scan_completes() {
    let root = fixture();
    write(&root.join("readable/file"), &[b'r'; 4096]);
    let locked = root.join("locked");
    locked_dir(&locked);

    let report = Run::new(&root).report(WALK_REGISTRY);

    let denied: Vec<_> = report
        .denied
        .iter()
        .filter(|d| d.path == locked.to_string_lossy())
        .collect();
    // Root bypasses mode bits: then the directory is readable and not denied.
    if fs::read_dir(&locked).is_err() {
        assert_eq!(denied.len(), 1, "{:?}", report.denied);
        let meta = fs::symlink_metadata(&locked).unwrap();
        assert_eq!(denied[0].reason, DeniedReason::PermissionDenied);
        assert_eq!(denied[0].uid, Some(meta.uid()));
        assert_eq!(denied[0].mode, Some(0));
    } else {
        assert!(denied.is_empty(), "{:?}", report.denied);
    }
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn an_unreadable_directory_claimed_by_known_path_is_an_item_not_denied() {
    let root = fixture();
    let locked = root.join("srv/docker");
    locked_dir(&locked);
    if fs::read_dir(&locked).is_ok() {
        return;
    }

    let report = Run::new(&root).report(known_path_registry(&locked));

    let all = items(&report);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].item.path, locked);
    assert_eq!(all[0].item.detector, "test-known");
    assert_eq!(all[0].item.size_bytes, disk(&locked));
    assert!(!all[0].size_complete);
    assert!(report.denied.is_empty(), "{:?}", report.denied);
}

#[test]
fn an_unreadable_directory_inside_an_item_is_not_denied() {
    let root = fixture();
    let claimed = root.join("srv/data");
    write(&claimed.join("file"), &[b'd'; 4096]);
    locked_dir(&claimed.join("locked"));
    if fs::read_dir(claimed.join("locked")).is_ok() {
        return;
    }

    let report = Run::new(&root).report(known_path_registry(&claimed));

    let all = items(&report);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].item.size_bytes, du(&claimed));
    assert!(!all[0].size_complete);
    assert!(report.denied.is_empty(), "{:?}", report.denied);
}

#[test]
fn a_scan_of_an_empty_directory_completes() {
    let root = fixture();

    let report = Run::new(&root).report(WALK_REGISTRY);

    assert!(items(&report).is_empty());
    assert!(report.denied.is_empty());
    assert_eq!(report.unclaimed_bytes, disk(&root));
}

#[test]
fn a_scan_of_a_whole_tree_reports_every_category() {
    let root = fixture();
    let run = Run::new(&root);
    write(&root.join("home/proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&root.join("home/proj/src/main.rs"), b"fn main() {}\n");
    let cache = run.home.join(".cache");
    write(
        &cache.join("mesa_shader_cache/blob"),
        &vec![b'p'; 24 * 1024],
    );
    write(&cache.join("fontconfig/x/obj"), &vec![b'g'; 8 * 1024]);
    write(&cache.join("loose-file"), b"not an entry");
    write(
        &run.home.join(".local/share/Trash/files/old"),
        &[b't'; 4096],
    );

    let started = Instant::now();
    let report = run.report(WALK_REGISTRY);
    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap();

    assert!(report.duration_ms <= elapsed);
    assert_eq!(report.volume, volume(&root));
    let ids: Vec<&str> = report.categories.iter().map(|c| c.id).collect();
    let mut expected: Vec<&str> = WALK_REGISTRY.iter().map(|d| d.id).collect();
    expected.extend([cache_remainder::ID, vm_image::ID, large_file::ID]);
    expected.extend([libvirt::SESSION_ID, libvirt::SYSTEM_ID, agent_worktree::ID]);
    assert_eq!(ids, expected);

    let trash = &report.categories[1];
    assert_eq!(trash.id, "trash");
    assert_eq!(trash.items.len(), 1);
    assert_eq!(
        trash.items[0].item.size_bytes,
        du(&run.home.join(".local/share/Trash"))
    );

    let remainder = result(&report, cache_remainder::ID);
    assert_eq!(remainder.items.len(), 1, "{remainder:?}");
    let group = &remainder.items[0];
    assert_eq!(group.item.path, cache);
    assert_eq!(
        group.item.size_bytes,
        du(&cache.join("mesa_shader_cache")) + du(&cache.join("fontconfig"))
    );
    assert!(group.size_complete);
    assert!(!group.preselected);
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn a_root_that_does_not_exist_is_unreadable() {
    let root = fixture().join("missing");
    let run = Run::new(&root);
    let outcome = scan(
        &run.input(WALK_REGISTRY),
        &AtomicBool::new(false),
        &mut |_| {},
    );
    match outcome {
        Err(ScanError::RootUnreadable { path, .. }) => assert_eq!(path, root),
        other => panic!("not RootUnreadable: {other:?}"),
    }
}

#[test]
fn a_cancelled_scan_has_no_report() {
    let root = fixture();
    write(&root.join("file"), b"x");
    let run = Run::new(&root);
    let outcome = scan(
        &run.input(WALK_REGISTRY),
        &AtomicBool::new(true),
        &mut |_| {},
    );
    assert_eq!(outcome.unwrap(), ScanOutcome::Cancelled);
}

#[test]
fn scan_reports_progress_with_files_bytes_and_current_path() {
    let root = fixture();
    write(&root.join("top"), &[b't'; 4096]);
    for i in 0..30 {
        write(&root.join(format!("d{i}/file")), &[b'f'; 4096]);
    }
    let run = Run::new(&root);
    // A fake engine clock that moves 30 ms per reading: the 31 directories
    // span 900 ms, so the throttle has to drop most of them. `now` is the
    // reading each emission was made at.
    let now = Cell::new(0);
    let mut ticks = 0;
    let mut clock = || {
        now.set(ticks);
        ticks += 30;
        now.get()
    };
    let mut seen = Vec::new();

    let outcome = scan_with_clock(
        &run.input(WALK_REGISTRY),
        FileFloors::SCAN,
        &AtomicBool::new(false),
        &mut clock,
        &mut |p| seen.push((now.get(), p)),
    );

    assert!(matches!(outcome.unwrap(), ScanOutcome::Completed { .. }));
    assert!(seen.len() >= 2, "{seen:?}");
    assert!(seen.len() < 31, "not throttled: {seen:?}");
    assert_eq!(seen[0].0, 0, "the first directory is always reported");
    for (_, p) in &seen {
        assert!(p.files > 0 && p.bytes > 0, "{p:?}");
        assert!(Path::new(&p.current_path).starts_with(&root), "{p:?}");
    }
    for pair in seen.windows(2) {
        assert!(pair[1].0 >= pair[0].0 + 100, "{pair:?}");
        assert!(pair[1].1.files > pair[0].1.files, "{pair:?}");
    }
}

#[test]
fn cancelling_during_a_scan_yields_cancelled() {
    let root = fixture();
    write(&root.join("file"), b"x");
    write(&root.join("sub/file"), b"y");
    let run = Run::new(&root);
    let cancel = AtomicBool::new(false);
    let mut calls = 0;

    let outcome = scan(&run.input(WALK_REGISTRY), &cancel, &mut |_| {
        calls += 1;
        cancel.store(true, Ordering::Relaxed);
    });

    // `Cancelled` has no field: there is no report to carry.
    assert_eq!(outcome.unwrap(), ScanOutcome::Cancelled);
    assert!(calls >= 1);
}

#[test]
fn scan_errors_read_as_the_spec_says() {
    assert_eq!(ScanError::Busy.to_string(), "a Scan is already running");
    assert_eq!(ScanError::NoPreviousScan.to_string(), "no Scan has run yet");
    assert_eq!(
        ScanError::UnknownCategory("nope".into()).to_string(),
        "unknown Category: nope"
    );
    assert_eq!(
        ScanError::VolumeNotFound("abcd".into()).to_string(),
        "no Volume with id abcd"
    );
    assert_eq!(
        ScanError::CategoryDisabled("trash".into()).to_string(),
        "trash is turned off in Settings"
    );
    assert_eq!(
        ScanError::CategoryNotInScan("trash".into()).to_string(),
        "trash was off when this Scan ran; run a new Scan to include it"
    );
    assert_eq!(
        ScanError::VolumeIgnored("abcd".into()).to_string(),
        "the Volume abcd is ignored in Settings"
    );
}

/// A one-detector registry whose probe runs `argv` and reads it with `read`.
fn probe_registry(
    argv: &'static [&'static str],
    read: fn(ProbeRun<'_>, Vec<(Item, bool)>, &HostContext) -> Findings,
) -> &'static [Detector] {
    probe_registry_claiming(argv, None, read)
}

/// A one-detector registry whose probe prints one `images 4096` reading and
/// claims `path`.
fn claiming_probe_registry(path: &Path) -> &'static [Detector] {
    let path: &'static str = Box::leak(path.display().to_string().into_boxed_str());
    probe_registry_claiming(
        &["/usr/bin/echo", "images 4096"],
        Some(path),
        label_and_bytes,
    )
}

fn probe_registry_claiming(
    argv: &'static [&'static str],
    claims: Option<&'static str>,
    read: fn(ProbeRun<'_>, Vec<(Item, bool)>, &HostContext) -> Findings,
) -> &'static [Detector] {
    Box::leak(Box::new([Detector {
        id: "test-probe",
        label: "Test probe",
        signature: Signature::Probe { argv, claims, read },
        category: Category::SystemApps,
        safety: Safety::YourCall,
        staleness: StalenessSignal::Unknown,
        files_of_interest: &[],
        files_to_read: &[],
        recurrence_tip: None,
        clean: remove_tree,
        orphaned: never_orphaned,
        note: None,
    }]))
}

/// One reading per printed line of `<label> <bytes>`; any other outcome
/// becomes the error. The walked Items are kept as they are.
fn label_and_bytes(run: ProbeRun<'_>, items: Vec<(Item, bool)>, _: &HostContext) -> Findings {
    let mut findings = Findings {
        items,
        ..Findings::default()
    };
    match run {
        ProbeRun::Printed { stdout } => {
            findings.readings = stdout
                .lines()
                .filter_map(|line| {
                    let (label, bytes) = line.split_once(' ')?;
                    Some(ProbeReading {
                        label: label.into(),
                        size_bytes: bytes.trim().parse().ok()?,
                    })
                })
                .collect();
        }
        ProbeRun::NotInstalled => findings.error = Some("not installed".into()),
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => {
            findings.error = Some(message.into());
        }
    }
    findings
}

fn probe_result(report: &ScanReport) -> &CategoryResult {
    report
        .categories
        .iter()
        .find(|c| c.id == "test-probe")
        .unwrap()
}

#[test]
fn probe_failure_becomes_the_category_error() {
    let root = fixture();

    let report = Run::new(&root).report(probe_registry(&["/usr/bin/false"], label_and_bytes));

    let result = probe_result(&report);
    let error = result.error.as_deref().unwrap();
    assert!(error.contains("false"), "{error}");
    assert!(result.readings.is_empty());
    assert_eq!(result.total_bytes, 0);
}

#[test]
fn a_probe_reading_lands_in_its_category() {
    let root = fixture();

    let report = Run::new(&root).report(probe_registry(
        &["/usr/bin/echo", "images 1048576"],
        label_and_bytes,
    ));

    let result = probe_result(&report);
    assert_eq!(result.error, None);
    assert_eq!(result.readings.len(), 1, "{:?}", result.readings);
    assert_eq!(result.readings[0].label, "images");
    assert_eq!(result.total_bytes, result.readings[0].size_bytes);
    assert!(result.items.is_empty());
    // A reading is not walked space: unclaimed bytes are left as counted.
    assert_eq!(report.unclaimed_bytes, disk(&root));
}

#[test]
fn a_probe_with_a_relative_program_is_an_error_not_a_spawn() {
    let root = fixture();

    let report = Run::new(&root).report(probe_registry(&["echo", "x 1"], label_and_bytes));

    let result = probe_result(&report);
    let error = result.error.as_deref().unwrap();
    assert!(error.contains("absolute"), "{error}");
    assert!(result.readings.is_empty());
}

#[test]
fn a_probe_that_misses_its_timeout_becomes_the_category_error() {
    let root = fixture();
    let run = Run::new(&root);
    let input = ScanInput {
        probe_timeout: Duration::from_millis(100),
        ..run.input(probe_registry(&["/usr/bin/sleep", "5"], label_and_bytes))
    };

    let outcome = scan(&input, &AtomicBool::new(false), &mut |_| {}).unwrap();

    let ScanOutcome::Completed { report } = outcome else {
        panic!("the Scan was cancelled");
    };
    let error = probe_result(&report).error.as_deref().unwrap();
    assert!(error.contains("did not finish"), "{error}");
}

/// Records which `ProbeRun` `read` was handed as the error, so a test can
/// assert how the engine routed the outcome.
fn which_run(run: ProbeRun<'_>, items: Vec<(Item, bool)>, _: &HostContext) -> Findings {
    let routed = match run {
        ProbeRun::Printed { stdout } => format!("printed:{stdout}"),
        ProbeRun::NotInstalled => "not-installed".into(),
        ProbeRun::Exited { stderr, .. } => format!("exited:{stderr}"),
        ProbeRun::Failed { message } => format!("failed:{message}"),
    };
    Findings {
        items,
        error: Some(routed),
        ..Findings::default()
    }
}

fn routed_run(argv: &'static [&'static str]) -> Option<String> {
    let report = Run::new(&fixture()).report(probe_registry(argv, which_run));
    probe_result(&report).error.clone()
}

/// Records the commands of the host `read` was handed as the error.
fn which_host(_: ProbeRun<'_>, items: Vec<(Item, bool)>, host: &HostContext) -> Findings {
    let commands: Vec<&str> = host.commands.iter().map(String::as_str).collect();
    Findings {
        items,
        error: Some(commands.join(",")),
        ..Findings::default()
    }
}

#[test]
fn a_probe_reaches_read_with_the_scans_host() {
    let mut run = Run::new(&fixture());
    run.host.commands = BTreeSet::from(["paccache".to_owned(), "pacman".to_owned()]);

    let report = run.report(probe_registry(&["/usr/bin/true"], which_host));

    assert_eq!(
        probe_result(&report).error.as_deref(),
        Some("paccache,pacman")
    );
}

#[test]
fn a_probe_that_exits_non_zero_reaches_read_as_exited_with_its_stderr() {
    // `cat` of a missing file writes its complaint, naming the operand, to
    // stderr and exits 1 — no shell needed.
    let routed = routed_run(&["/usr/bin/cat", "/nonexistent/leteo-probe-stderr"]).unwrap();
    let stderr = routed
        .strip_prefix("exited:")
        .unwrap_or_else(|| panic!("{routed}"));
    assert!(
        stderr.contains("/nonexistent/leteo-probe-stderr"),
        "{stderr}"
    );
    assert_eq!(stderr, stderr.trim(), "the stderr reaches read trimmed");
}

#[test]
fn a_probe_whose_program_does_not_exist_reaches_read_as_not_installed() {
    assert_eq!(
        routed_run(&["/nonexistent/leteo-probe"]).as_deref(),
        Some("not-installed")
    );
}

#[test]
fn a_probe_that_prints_reaches_read_as_printed_with_its_stdout() {
    assert_eq!(
        routed_run(&["/usr/bin/printf", "x 5"]).as_deref(),
        Some("printed:x 5")
    );
}

#[test]
fn a_claiming_probe_runs_when_the_walk_claimed_its_path() {
    let root = fixture();
    let claimed = root.join("var/lib/tool");
    write(&claimed.join("blob"), &[b'b'; 8192]);

    let report = Run::new(&root).report(claiming_probe_registry(&claimed));

    let result = probe_result(&report);
    assert_eq!(result.error, None);
    assert_eq!(
        result.readings,
        [ProbeReading {
            label: "images".into(),
            size_bytes: 4096,
        }]
    );
    let paths: Vec<_> = result.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, vec![&claimed]);
    assert_eq!(result.items[0].item.size_bytes, du(&claimed));
    assert!(result.items[0].size_complete);
    assert_eq!(result.total_bytes, du(&claimed) + 4096);
}

#[test]
fn a_claiming_probe_does_not_run_when_its_path_is_off_the_walk() {
    let root = fixture();
    let elsewhere = fixture().join("var/lib/tool");
    write(&elsewhere.join("blob"), &[b'b'; 8192]);

    let report = Run::new(&root).report(claiming_probe_registry(&elsewhere));

    let result = probe_result(&report);
    assert_eq!(result.error, None);
    assert_eq!(result.denied, None);
    assert!(result.readings.is_empty(), "{:?}", result.readings);
    assert!(result.items.is_empty(), "{:?}", result.items);
    assert_eq!(result.total_bytes, 0);
}

#[test]
fn the_production_probe_timeout_is_ten_seconds() {
    assert_eq!(PROBE_TIMEOUT, Duration::from_secs(10));
}

#[test]
fn cancelling_during_a_probe_yields_cancelled() {
    let root = fixture();
    let run = Run::new(&root);
    let input = run.input(probe_registry(&["/usr/bin/sleep", "5"], label_and_bytes));
    let cancel = AtomicBool::new(false);
    let started = Instant::now();

    let outcome = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            cancel.store(true, Ordering::Relaxed);
        });
        scan(&input, &cancel, &mut |_| {})
    });

    assert_eq!(outcome.unwrap(), ScanOutcome::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the probe ran on"
    );
}

#[test]
fn a_second_scan_while_one_runs_is_refused() {
    let session = ScanSession::default();
    let first = session.begin().unwrap();
    assert!(matches!(session.begin(), Err(ScanError::Busy)));

    drop(first);
    let second = session.begin().unwrap();
    drop(second);

    assert!(!session.cancel());
    let next = session.begin().unwrap();
    assert!(!next.cancel_flag().load(Ordering::Relaxed));
}

#[test]
fn cancelling_the_session_sets_the_running_scans_flag() {
    let session = ScanSession::default();
    let run = session.begin().unwrap();
    assert!(session.cancel());
    assert!(run.cancel_flag().load(Ordering::Relaxed));

    drop(run);
    // Each run gets a fresh flag: the last run's cancel does not carry over.
    let next = session.begin().unwrap();
    assert!(!next.cancel_flag().load(Ordering::Relaxed));
}

#[test]
fn cancel_returns_false_and_sets_no_flag_while_a_run_or_a_listing_holds_the_slot() {
    let session = ScanSession::default();
    for holder in [Holder::Run, Holder::Listing] {
        let held = session.begin_held(holder).unwrap();
        assert!(!session.cancel(), "{holder:?}");
        assert!(!held.cancel_flag().load(Ordering::Relaxed), "{holder:?}");
    }

    let scan = session.begin_held(Holder::Scan).unwrap();
    assert!(session.cancel());
    assert!(scan.cancel_flag().load(Ordering::Relaxed));
}

#[test]
fn a_scan_refused_during_a_listing_names_the_listing_and_the_polkit_dialog() {
    let session = ScanSession::default();
    let listing = session.begin_held(Holder::Listing).unwrap();

    let error = session.begin().unwrap_err();
    assert!(matches!(error, ScanError::Listing), "{error:?}");
    assert_eq!(
        error.to_string(),
        "Snapshots are being listed; answer or dismiss the polkit dialog first."
    );
    drop(listing);

    let _run = session.begin_held(Holder::Run).unwrap();
    assert!(matches!(session.begin(), Err(ScanError::Busy)));
}

#[test]
fn a_panicking_run_releases_the_session() {
    let session = ScanSession::default();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _run = session.begin().unwrap();
        panic!("the Scan failed");
    }));
    assert!(panicked.is_err());
    assert!(session.begin().is_ok());
}

#[test]
fn the_stored_scan_takes_a_rescanned_category() {
    let root = fixture();
    write(&root.join("home/proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&root.join("home/proj/cache/blob"), &[0; 8192]);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    let session = ScanSession::default();

    let tagged = report
        .categories
        .iter()
        .find(|c| c.id == "cachedir-tag")
        .unwrap();
    assert!(matches!(
        session.replace_category(tagged.clone()),
        Err(ScanError::NoPreviousScan)
    ));
    assert!(session.last_scan().is_none());

    session.store(LastScan::new(&run.input(WALK_REGISTRY), report.clone()));
    let last = session.last_scan().unwrap();
    assert_eq!(last.report, report);
    assert_eq!(last.roots, vec![root.clone()]);
    assert_eq!(last.home, run.home);
    assert_eq!(last.volume, report.volume);

    // The rescan found the Item gone, as after a Run: its bytes left the
    // disk, so unclaimed space is unchanged rather than taking them back.
    let emptied = CategoryResult {
        items: Vec::new(),
        total_bytes: 0,
        ..tagged.clone()
    };
    session.replace_category(emptied.clone()).unwrap();
    let after = session.last_scan().unwrap().report;
    assert_eq!(
        after.categories.iter().find(|c| c.id == "cachedir-tag"),
        Some(&emptied)
    );
    assert!(item_bytes(&after) < item_bytes(&report));
    assert_eq!(after.unclaimed_bytes, report.unclaimed_bytes);

    // Putting it back restores the original report, unclaimed space included.
    session.replace_category(tagged.clone()).unwrap();
    assert_eq!(session.last_scan().unwrap().report, report);

    let unknown = CategoryResult {
        id: "nope",
        ..tagged.clone()
    };
    assert!(matches!(
        session.replace_category(unknown),
        Err(ScanError::UnknownCategory(id)) if id == "nope"
    ));
}

#[test]
fn the_stored_scan_gives_the_size_of_the_one_item_at_a_path() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("blob"), &[0; 8192]);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    let category = report
        .categories
        .iter()
        .find(|c| c.id == "cachedir-tag")
        .unwrap()
        .clone();
    let size = category.items[0].item.size_bytes;
    assert!(size >= 8192);
    let last = LastScan::new(&run.input(WALK_REGISTRY), report);

    assert_eq!(last.item_size(&tagged), Ok(size));
    assert_eq!(
        last.item_size(&root.join("home/proj")),
        Err(SelectionError::UnknownPath(root.join("home/proj")))
    );

    let mut twice = last.clone();
    twice.report.categories.push(category);
    assert_eq!(
        twice.item_size(&tagged),
        Err(SelectionError::AmbiguousPath(tagged.clone()))
    );
}

#[test]
fn the_stored_scan_records_each_items_device_and_refreshes_a_rescanned_categorys() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let mut report = run.report(WALK_REGISTRY);
    let category = report
        .categories
        .iter_mut()
        .find(|c| c.id == "cachedir-tag")
        .unwrap();
    // An Item whose path is gone by the time the Scan is stored.
    let gone = root.join("gone");
    let mut missing = category.items[0].clone();
    missing.item.path = gone.clone();
    category.items.push(missing);
    let tagged_category = category.clone();
    let dev = |path: &Path| fs::symlink_metadata(path).unwrap().dev();

    let session = ScanSession::default();
    session.store(LastScan::new(&run.input(WALK_REGISTRY), report));
    assert_eq!(
        session.last_scan().unwrap().item_devs,
        BTreeMap::from([(tagged.clone(), dev(&tagged))]),
    );

    // The rescan found the Item moved: the old path's entry goes, the new
    // path's comes from a fresh lstat.
    let moved = root.join("moved/cache");
    fs::create_dir_all(&moved).unwrap();
    let mut rescanned = tagged_category.clone();
    rescanned.items.truncate(1);
    rescanned.items[0].item.path = moved.clone();
    session.replace_category(rescanned).unwrap();
    assert_eq!(
        session.last_scan().unwrap().item_devs,
        BTreeMap::from([(moved.clone(), dev(&moved))]),
    );

    // An unknown Category changes nothing.
    let unknown = CategoryResult {
        id: "nope",
        ..tagged_category.clone()
    };
    assert!(session.replace_category(unknown).is_err());
    assert_eq!(
        session.last_scan().unwrap().item_devs,
        BTreeMap::from([(moved.clone(), dev(&moved))]),
    );

    session.replace_category(tagged_category).unwrap();
    assert_eq!(
        session.last_scan().unwrap().item_devs,
        BTreeMap::from([(tagged.clone(), dev(&tagged))]),
    );
}

/// A snapper snapshot Item of `config` numbered `number`, as a listing
/// builds it.
fn snapshot(config: &str, number: u32) -> ScanItem {
    let item = Item {
        path: PathBuf::from(format!("snapper:{config}/{number}")),
        category: Category::Snapshots,
        safety: Safety::YourCall,
        clean: CleanMethod::Privileged {
            op: PrivilegedOp::SnapperDelete {
                config: config.into(),
                ids: vec![number],
            },
        },
        size_bytes: u64::from(number),
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: "snapper",
        label: "Snapper",
        recurrence_tip: None,
        note: None,
        owner: None,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    };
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

/// The Snapshots Category a listing of `items` adds to a Scan.
fn snapshots(items: Vec<ScanItem>) -> CategoryResult {
    CategoryResult {
        id: "snapper",
        category: Category::Snapshots,
        label: "Snapper",
        total_bytes: items.iter().map(|i| i.item.size_bytes).sum(),
        items,
        readings: Vec::new(),
        error: None,
        denied: None,
    }
}

#[test]
fn upserting_a_category_needs_a_stored_scan() {
    let session = ScanSession::default();
    assert!(matches!(
        session.upsert_category(snapshots(vec![snapshot("root", 412)])),
        Err(ScanError::NoPreviousScan)
    ));
    assert!(session.last_scan().is_none());
}

#[test]
fn the_stored_scan_takes_an_upserted_category_new_or_known() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    let session = ScanSession::default();
    session.store(LastScan::new(&run.input(WALK_REGISTRY), report.clone()));
    let devs = session.last_scan().unwrap().item_devs;
    assert!(devs.contains_key(&tagged));

    // A Category the Scan never had is appended; the rest stands, and a
    // snapshot's path has no device.
    let listed = snapshots(vec![snapshot("root", 412), snapshot("root", 413)]);
    session.upsert_category(listed.clone()).unwrap();
    let last = session.last_scan().unwrap();
    assert_eq!(last.report.categories.len(), report.categories.len() + 1);
    assert_eq!(last.report.categories.last(), Some(&listed));
    assert_eq!(
        last.report.categories[..report.categories.len()],
        report.categories[..]
    );
    assert_eq!(last.report.unclaimed_bytes, report.unclaimed_bytes);
    assert_eq!(last.item_devs, devs);

    // Upserting it again replaces it in place.
    let relisted = snapshots(vec![snapshot("root", 413)]);
    session.upsert_category(relisted.clone()).unwrap();
    let last = session.last_scan().unwrap();
    assert_eq!(last.report.categories.len(), report.categories.len() + 1);
    assert_eq!(last.report.categories.last(), Some(&relisted));

    // A known Category is replaced, and its Items' devices refreshed.
    let emptied = CategoryResult {
        items: Vec::new(),
        total_bytes: 0,
        ..report
            .categories
            .iter()
            .find(|c| c.id == "cachedir-tag")
            .unwrap()
            .clone()
    };
    session.upsert_category(emptied.clone()).unwrap();
    let last = session.last_scan().unwrap();
    assert_eq!(
        last.report
            .categories
            .iter()
            .find(|c| c.id == "cachedir-tag"),
        Some(&emptied)
    );
    assert!(!last.item_devs.contains_key(&tagged));
}

#[test]
fn upserted_snapshots_of_one_config_plan_as_one_snapper_delete_step() {
    let root = fixture();
    let run = Run::new(&root);
    let session = ScanSession::default();
    session.store(LastScan::new(
        &run.input(WALK_REGISTRY),
        run.report(WALK_REGISTRY),
    ));
    session
        .upsert_category(snapshots(vec![
            snapshot("root", 412),
            snapshot("root", 413),
        ]))
        .unwrap();

    let selection = [
        PathBuf::from("snapper:root/413"),
        PathBuf::from("snapper:root/412"),
    ];
    let (_, plan) = crate::adapters::run::plan_for_selection(&session, &selection, &[]).unwrap();
    let [step] = plan.steps() else {
        panic!("expected one Step, got {:?}", plan.steps());
    };
    assert_eq!(
        step.kind(),
        &StepKind::Privileged {
            op: PrivilegedOp::SnapperDelete {
                config: "root".into(),
                ids: vec![412, 413],
            },
        }
    );
    assert_eq!(
        step.item_paths(),
        [
            PathBuf::from("snapper:root/412"),
            PathBuf::from("snapper:root/413"),
        ]
    );
}

/// A fake engine clock a second apart per reading, so the throttle lets
/// every directory through and the last progress is the walk's total.
fn every_reading() -> impl FnMut() -> u64 {
    let mut now = 0;
    move || {
        now += 1000;
        now
    }
}

fn result<'r>(report: &'r ScanReport, id: &str) -> &'r CategoryResult {
    report.categories.iter().find(|c| c.id == id).unwrap()
}

/// A completed rescan's result.
fn rescanned(outcome: Result<RescanOutcome, ScanError>) -> CategoryResult {
    match outcome.unwrap() {
        RescanOutcome::Completed { category } => category,
        RescanOutcome::Cancelled => panic!("the rescan was cancelled"),
    }
}

#[test]
fn rescan_reruns_only_the_named_detector() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("blob"), &[b'c'; 8192]);
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 4096]);
    for i in 0..20 {
        write(&root.join(format!("src/f{i}")), b"x");
    }
    let registry: &'static [Detector] = Box::leak(Box::new([
        known_path_detector(&known),
        cachedir_tag::DETECTOR,
    ]));
    let run = Run::new(&root);
    let input = run.input(registry);

    let mut full = Vec::new();
    let outcome = scan_with_clock(
        &input,
        FileFloors::SCAN,
        &AtomicBool::new(false),
        &mut every_reading(),
        &mut |p| full.push(p),
    );
    let ScanOutcome::Completed { report } = outcome.unwrap() else {
        panic!("the Scan was cancelled");
    };
    let session = ScanSession::default();
    session.store(LastScan::new(&input, ScanReport::clone(&report)));
    let before = result(&report, "cachedir-tag").items[0].item.size_bytes;

    write(&tagged.join("more/blob"), &[b'm'; 64 * 1024]);
    write(&known.join("more"), &[b'k'; 64 * 1024]);
    let last = session.last_scan().unwrap().report;
    let mut seen = Vec::new();
    let category = rescanned(rescan_with_clock(
        &input,
        &last,
        "cachedir-tag",
        &AtomicBool::new(false),
        &mut every_reading(),
        &mut |p| seen.push(p),
    ));

    assert_eq!(category.id, "cachedir-tag");
    assert_eq!(category.items.len(), 1, "{category:?}");
    let item = &category.items[0];
    assert_eq!(item.item.path, tagged);
    assert!(item.item.size_bytes > before);
    assert_eq!(item.item.size_bytes, du(&tagged));
    assert!(item.size_complete);
    let (full, seen) = (full.last().unwrap(), seen.last().unwrap());
    assert!(seen.files < full.files, "{seen:?} vs {full:?}");

    session.replace_category(category.clone()).unwrap();
    let stored = session.last_scan().unwrap().report;
    assert_eq!(result(&stored, "cachedir-tag"), &category);
    assert_eq!(result(&stored, "test-known"), result(&report, "test-known"));

    let unknown = rescan(
        &input,
        &stored,
        "nope",
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(
        matches!(&unknown, Err(ScanError::UnknownCategory(id)) if id == "nope"),
        "{unknown:?}"
    );
}

/// A repository's `__pycache__` directories are one Item at its root, which
/// no detector wins. The rescan starts from the Item's operands instead, and
/// folds what it finds back into the same Item.
#[test]
fn rescan_of_the_pycache_category_folds_it_back_into_one_item() {
    let root = fixture();
    let run = Run::new(&root);
    let proj = run.home.join("proj");
    fs::create_dir_all(proj.join(".git")).unwrap();
    for (n, dir) in ["pkg", "pkg/sub", "tests"].iter().enumerate() {
        write(
            &proj.join(dir).join("__pycache__/m.pyc"),
            &noise(8 * 1024, 40 + n as u64),
        );
    }
    let report = run.report(WALK_REGISTRY);
    let scanned = result(&report, python_pycache::DETECTOR.id);
    assert_eq!(scanned.items.len(), 1, "{scanned:?}");

    let category = rescanned(rescan(
        &run.input(WALK_REGISTRY),
        &report,
        python_pycache::DETECTOR.id,
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert_eq!(category.items.len(), 1, "{category:?}");
    let (before, after) = (&scanned.items[0].item, &category.items[0].item);
    assert_eq!(after.path, proj);
    assert_eq!(after.clean, before.clean);
    let CleanMethod::ToolCommand { argv } = &after.clean else {
        panic!("not a ToolCommand: {after:?}");
    };
    assert_eq!(argv.len(), 4 + 3, "{argv:?}");
    assert!(argv[4..].is_sorted(), "{argv:?}");
    assert_eq!(after.size_bytes, before.size_bytes);
    assert!(category.items[0].size_complete);
}

/// A `vendor/bundle` is Bundler's only with a `Gemfile.lock` two levels up,
/// which the walk hands the detector as the grandparent. The rescan, which
/// starts at the Item itself, reads it from the disk instead.
#[test]
fn a_vendor_bundle_is_claimed_only_below_a_gemfile_lock_on_scan_and_rescan() {
    let root = fixture();
    let run = Run::new(&root);
    let rails = run.home.join("rails");
    write(&rails.join("Gemfile.lock"), b"GEM\n");
    write(
        &rails.join("vendor/bundle/ruby/3.3.0/gems/z.rb"),
        &noise(8 * 1024, 7),
    );
    write(&rails.join("vendor/javascript/hand.js"), b"x");
    // No lockfile: neither `vendor/` nor its `bundle/` is claimed.
    write(
        &run.home.join("lib/vendor/bundle/ruby/3.3.0/gems/z.rb"),
        &noise(8 * 1024, 8),
    );
    let bundle = rails.join("vendor/bundle");

    let report = run.report(WALK_REGISTRY);
    let scanned = result(&report, ruby::BUNDLE.id);
    let paths: Vec<_> = scanned.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, [&bundle], "{scanned:?}");
    assert!(
        !items(&report)
            .iter()
            .any(|i| i.item.path.starts_with(run.home.join("lib"))),
        "{report:?}"
    );

    let category = rescanned(rescan(
        &run.input(WALK_REGISTRY),
        &report,
        ruby::BUNDLE.id,
        &AtomicBool::new(false),
        &mut |_| {},
    ));
    assert_eq!(category.items.len(), 1, "{category:?}");
    assert_eq!(category.items[0].item.path, bundle);
    assert_eq!(category.items[0].item.size_bytes, du(&bundle));
}

#[test]
fn rescan_keeps_roots_under_a_skipped_walk_root_and_drops_a_nested_mount() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("blob"), &[b'c'; 8192]);
    let nested = root.join("home/mnt");
    let hidden = nested.join("proj/cache");
    write(&hidden.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    assert_eq!(result(&report, "cachedir-tag").items.len(), 2);

    // As `scan_target` builds it: every mount target, `/` and the walk root
    // included, plus a mount nested inside the walk root.
    let mut input = run.input(WALK_REGISTRY);
    input.skip = BTreeSet::from([PathBuf::from("/"), root.clone(), nested.clone()]);
    let category = rescanned(rescan(
        &input,
        &report,
        "cachedir-tag",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    let paths: Vec<_> = category.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, vec![&tagged]);
    assert_eq!(category.items[0].item.size_bytes, du(&tagged));
    assert!(category
        .items
        .iter()
        .all(|i| !i.item.path.starts_with(&nested)));
}

#[test]
fn rescan_finds_a_known_root_the_last_scan_did_not_claim() {
    let root = fixture();
    let run = Run::new(&root);
    let pattern = run.home.join(".cache/browser/*/cache2");
    let pattern: &'static str = Box::leak(pattern.display().to_string().into_boxed_str());
    let registry: &'static [Detector] = Box::leak(Box::new([test_detector(
        "test-pattern",
        Signature::PathPattern {
            patterns: Box::leak(Box::new([pattern])),
        },
    )]));
    let input = run.input(registry);
    let report = run.report(registry);
    assert!(result(&report, "test-pattern").items.is_empty());

    let profile = run.home.join(".cache/browser/abc.default/cache2");
    write(&profile.join("entry"), &[b'e'; 4096]);
    // A symlinked profile is never followed.
    symlink(
        run.home.join(".cache/browser/abc.default"),
        run.home.join(".cache/browser/linked"),
    )
    .unwrap();
    let category = rescanned(rescan(
        &input,
        &report,
        "test-pattern",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    let paths: Vec<_> = category.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, vec![&profile]);
    assert_eq!(category.items[0].item.size_bytes, du(&profile));
    assert_eq!(category.total_bytes, du(&profile));
}

#[test]
fn rescan_drops_an_item_the_detector_no_longer_wins() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let input = run.input(WALK_REGISTRY);
    let report = run.report(WALK_REGISTRY);
    assert_eq!(result(&report, "cachedir-tag").items.len(), 1);

    write(&tagged.join("CACHEDIR.TAG"), b"not a tag\n");
    let category = rescanned(rescan(
        &input,
        &report,
        "cachedir-tag",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert!(category.items.is_empty(), "{category:?}");
    assert_eq!(category.total_bytes, 0);
}

#[test]
fn rescan_of_the_cache_remainder_sizes_the_unclaimed_entries() {
    let root = fixture();
    let run = Run::new(&root);
    let cache = run.home.join(".cache");
    write(&cache.join("mesa_shader_cache/blob"), &[b'p'; 8192]);
    write(&cache.join("thumbnails/normal/x.png"), &[b't'; 4096]);
    let input = run.input(WALK_REGISTRY);
    let report = run.report(WALK_REGISTRY);
    assert!(!result(&report, "thumbnails").items.is_empty());

    write(&cache.join("fontconfig/obj"), &[b'g'; 8192]);
    let category = rescanned(rescan(
        &input,
        &report,
        cache_remainder::ID,
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert_eq!(category.id, cache_remainder::ID);
    assert_eq!(category.items.len(), 1, "{category:?}");
    assert_eq!(category.items[0].item.path, cache);
    assert_eq!(
        category.items[0].item.size_bytes,
        du(&cache.join("mesa_shader_cache")) + du(&cache.join("fontconfig"))
    );
}

/// Sets `dir`'s mode to `0o555` (owner-write off), and back to `0o755` when
/// dropped so the fixture stays removable.
struct ReadOnly(PathBuf);

impl ReadOnly {
    fn set(dir: &Path) -> Self {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        Self(dir.to_path_buf())
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn an_item_holding_a_read_only_folder_is_flagged() {
    let root = fixture();
    let run = Run::new(&root);
    let claimed = root.join("srv/data");
    write(&claimed.join("crate/src/main.rs"), b"fn main() {}\n");
    let cache = run.home.join(".cache");
    write(&cache.join("locked/src/lib.rs"), &[b'p'; 4096]);
    write(&cache.join("fontconfig/obj"), &[b'g'; 4096]);
    let _modes = [
        ReadOnly::set(&claimed.join("crate/src")),
        ReadOnly::set(&cache.join("locked/src")),
    ];
    let registry = known_path_registry(&claimed);
    let input = run.input(registry);

    let report = run.report(registry);

    let known = &result(&report, "test-known").items;
    assert_eq!(known.len(), 1, "{known:?}");
    assert!(known[0].read_only_dirs);
    assert!(known[0].size_complete);
    let group = &result(&report, cache_remainder::ID).items;
    assert_eq!(group.len(), 1, "{group:?}");
    assert!(group[0].read_only_dirs, "any grouped entry marks the group");

    let category = rescanned(rescan(
        &input,
        &report,
        cache_remainder::ID,
        &AtomicBool::new(false),
        &mut |_| {},
    ));
    assert!(category.items[0].read_only_dirs);
}

#[test]
fn an_item_without_read_only_folders_is_not_flagged() {
    let root = fixture();
    let run = Run::new(&root);
    let claimed = root.join("srv/data");
    write(&claimed.join("crate/src/main.rs"), b"fn main() {}\n");
    // An empty read-only folder is removable: its parent is writable.
    fs::create_dir(claimed.join("hollow")).unwrap();
    let _mode = ReadOnly::set(&claimed.join("hollow"));

    let report = run.report(known_path_registry(&claimed));

    assert!(!result(&report, "test-known").items[0].read_only_dirs);
}

#[test]
fn rescan_under_cache_is_not_blocked_by_the_grouped_remainder() {
    let root = fixture();
    let run = Run::new(&root);
    let cache = run.home.join(".cache");
    let small = cache.join("fontconfig");
    write(&small.join("cache"), b"small");
    let thumbs = cache.join("thumbnails");
    write(&thumbs.join("normal/x.png"), &[b't'; 4096]);
    let input = run.input(WALK_REGISTRY);
    let report = run.report(WALK_REGISTRY);
    let group = &result(&report, cache_remainder::ID).items;
    assert_eq!(group.len(), 1, "{group:?}");
    assert_eq!(group[0].item.path, cache);

    write(&thumbs.join("large/y.png"), &[b'u'; 64 * 1024]);
    let category = rescanned(rescan(
        &input,
        &report,
        "thumbnails",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    let paths: Vec<_> = category.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, vec![&thumbs]);
    assert_eq!(category.items[0].item.size_bytes, du(&thumbs));

    // A root at or under an entry the group lists is still another
    // Category's: the stored Scan's row for this detector is empty, so only
    // the grouped Item can reject it.
    write(&small.join("sub/blob"), b"x");
    let mut held = report.clone();
    held.categories.push(CategoryResult {
        id: "test-known",
        items: Vec::new(),
        total_bytes: 0,
        ..result(&report, "thumbnails").clone()
    });
    for path in [small.clone(), small.join("sub")] {
        let registry: &'static [Detector] =
            Box::leak(Box::new([thumbnails::DETECTOR, known_path_detector(&path)]));
        let category = rescanned(rescan(
            &run.input(registry),
            &held,
            "test-known",
            &AtomicBool::new(false),
            &mut |_| {},
        ));
        assert!(category.items.is_empty(), "{path:?}: {category:?}");
    }
}

#[test]
fn rescan_reruns_the_probe_of_a_probe_detector() {
    let root = fixture();
    let run = Run::new(&root);
    let registry = probe_registry(&["/usr/bin/echo", "images 4096"], label_and_bytes);
    let input = run.input(registry);
    let report = run.report(registry);

    let category = rescanned(rescan(
        &input,
        &report,
        "test-probe",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert_eq!(category.readings, probe_result(&report).readings);
    assert_eq!(category.total_bytes, 4096);
    assert_eq!(category.error, None);
}

#[test]
fn rescan_does_not_run_a_claiming_probe_whose_path_is_off_the_walk() {
    let root = fixture();
    let elsewhere = fixture().join("var/lib/tool");
    write(&elsewhere.join("blob"), &[b'b'; 8192]);
    let run = Run::new(&root);
    let registry = claiming_probe_registry(&elsewhere);
    let input = run.input(registry);
    let report = run.report(registry);

    let category = rescanned(rescan(
        &input,
        &report,
        "test-probe",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert_eq!(category.error, None);
    assert_eq!(category.denied, None);
    assert!(category.readings.is_empty(), "{:?}", category.readings);
    assert!(category.items.is_empty(), "{:?}", category.items);
    assert_eq!(category.total_bytes, 0);
}

/// A native Steam install: the library under `~/.local/share/Steam`, which
/// `~/.steam/steam` links to, with a prefix and a shader cache for app 570.
fn steam_library(run: &Run) -> (PathBuf, PathBuf) {
    let library = run.home.join(".local/share/Steam/steamapps");
    let prefix = library.join("compatdata/570");
    let shaders = library.join("shadercache/570");
    write(&prefix.join("pfx/user.reg"), &[b'r'; 8192]);
    write(&shaders.join("fozpipelinesv6/cache.foz"), &[b's'; 8192]);
    fs::create_dir_all(run.home.join(".steam")).unwrap();
    symlink(
        run.home.join(".local/share/Steam"),
        run.home.join(".steam/steam"),
    )
    .unwrap();
    (prefix, shaders)
}

#[test]
fn steam_prefix_and_shader_cache_are_listed_once_through_the_link() {
    let root = fixture();
    let run = Run::new(&root);
    let (prefix, shaders) = steam_library(&run);

    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, steam::PREFIX.id), [prefix.as_path()]);
    assert_eq!(
        paths_in(&report, steam::SHADER_CACHE.id),
        [shaders.as_path()]
    );
    assert_eq!(result(&report, steam::PREFIX.id).total_bytes, du(&prefix));
}

/// A rescan builds `~/.steam/steam/steamapps/...` by name, so it must refuse
/// what lies behind the link as the walk does.
#[test]
fn steam_rescan_does_not_follow_the_steam_link() {
    let root = fixture();
    let run = Run::new(&root);
    let (prefix, shaders) = steam_library(&run);
    let input = run.input(WALK_REGISTRY);
    let report = run.report(WALK_REGISTRY);

    for (id, path) in [
        (steam::PREFIX.id, &prefix),
        (steam::SHADER_CACHE.id, &shaders),
    ] {
        let category = rescanned(rescan(
            &input,
            &report,
            id,
            &AtomicBool::new(false),
            &mut |_| {},
        ));
        let paths: Vec<_> = category.items.iter().map(|i| &i.item.path).collect();
        assert_eq!(paths, [path], "{id}");
        assert_eq!(category.total_bytes, du(path), "{id}");
    }
}

#[test]
fn rescan_refuses_a_root_below_a_symlinked_directory() {
    let root = fixture();
    let run = Run::new(&root);
    let pattern = run.home.join("linked/cache/*");
    let pattern: &'static str = Box::leak(pattern.display().to_string().into_boxed_str());
    let registry: &'static [Detector] = Box::leak(Box::new([test_detector(
        "test-pattern",
        Signature::PathPattern {
            patterns: Box::leak(Box::new([pattern])),
        },
    )]));
    let input = run.input(registry);
    let report = run.report(registry);
    write(&run.home.join("real/cache/entry/blob"), &[b'e'; 4096]);
    symlink(run.home.join("real"), run.home.join("linked")).unwrap();

    let category = rescanned(rescan(
        &input,
        &report,
        "test-pattern",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert!(category.items.is_empty(), "{:?}", category.items);
}

#[test]
fn a_cancelled_rescan_has_no_result() {
    let root = fixture();
    write(&root.join("home/proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let input = run.input(WALK_REGISTRY);
    let report = run.report(WALK_REGISTRY);

    let outcome = rescan(
        &input,
        &report,
        "cachedir-tag",
        &AtomicBool::new(true),
        &mut |_| {},
    );

    assert_eq!(outcome.unwrap(), RescanOutcome::Cancelled);
}

fn mount(target: &str, fsroot: &str) -> VolumeMount {
    VolumeMount {
        target: target.into(),
        fsroot: fsroot.into(),
        subvolume: None,
        options: vec!["rw".into()],
    }
}

#[test]
fn the_scan_target_walks_the_kept_mounts_and_skips_every_mount_target() {
    let root = fixture();
    let mut scanned = volume(&root);
    scanned.mounts = vec![
        mount("/", "/@"),
        mount("/home", "/@home"),
        mount("/.snapshots", "/@/.snapshots"),
    ];
    let mut other = volume(&root);
    other.uuid = "other".into();
    other.mounts = vec![mount("/boot", "/")];

    let (volume, roots, skip) = scan_target(vec![other, scanned.clone()], &scanned.uuid).unwrap();

    assert_eq!(volume, scanned);
    assert_eq!(roots, vec![PathBuf::from("/"), PathBuf::from("/home")]);
    assert_eq!(
        skip,
        BTreeSet::from(["/", "/home", "/.snapshots", "/boot"].map(PathBuf::from))
    );
}

#[test]
fn a_scan_of_an_ignored_volume_is_refused() {
    let settings = Settings {
        ignored_volumes: vec!["1234-ABCD".into()],
        ..Settings::default()
    };

    let outcome = refuse_ignored("1234-ABCD", &settings);

    assert!(
        matches!(&outcome, Err(ScanError::VolumeIgnored(id)) if id == "1234-ABCD"),
        "{outcome:?}"
    );
    assert!(refuse_ignored("other", &settings).is_ok());
    assert!(refuse_ignored("1234-ABCD", &Settings::default()).is_ok());
}

#[test]
fn an_ignored_volume_still_bounds_a_scan_of_another() {
    let root = fixture();
    let mut scanned = volume(&root);
    scanned.mounts = vec![mount("/", "/")];
    let mut ignored = volume(&root);
    ignored.uuid = "1234-ABCD".into();
    ignored.mounts = vec![mount("/home", "/")];
    let settings = Settings {
        ignored_volumes: vec![ignored.uuid.clone()],
        ..Settings::default()
    };

    refuse_ignored(&scanned.uuid, &settings).unwrap();
    let (_, roots, skip) = scan_target(vec![scanned.clone(), ignored], &scanned.uuid).unwrap();

    assert_eq!(roots, vec![PathBuf::from("/")]);
    assert!(skip.contains(Path::new("/home")), "{skip:?}");
}

#[test]
fn a_scan_of_an_unknown_volume_is_volume_not_found() {
    let root = fixture();
    let outcome = scan_target(vec![volume(&root)], "nope");
    assert!(
        matches!(&outcome, Err(ScanError::VolumeNotFound(id)) if id == "nope"),
        "{outcome:?}"
    );
}

#[test]
fn a_scan_walks_with_one_to_eight_threads() {
    assert!((1..=MAX_THREADS).contains(&threads().get()));
    assert_eq!(MAX_THREADS, 8);
}

#[test]
fn an_app_scan_or_rescan_is_refused_while_another_runs() {
    let root = fixture();
    write(&root.join("home/proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let session = ScanSession::default();
    session.store(LastScan::new(
        &run.input(WALK_REGISTRY),
        run.report(WALK_REGISTRY),
    ));

    let mut refused = Vec::new();
    let outcome = run_rescan(
        &session,
        session.begin().unwrap(),
        "cachedir-tag",
        &run.settings,
        &mut |_| refused.push(matches!(session.begin(), Err(ScanError::Busy))),
    );

    assert!(matches!(outcome, Ok(RescanOutcome::Completed { .. })));
    assert!(!refused.is_empty() && refused.iter().all(|&busy| busy));
    assert!(session.begin().is_ok(), "the rescan kept the session busy");
}

#[test]
fn an_app_scan_cancelled_before_its_walk_starts_is_cancelled() {
    let session = ScanSession::default();
    let run = session.begin().unwrap();

    // The window a command leaves between taking the slot and the walk.
    assert!(session.cancel());
    let outcome = run_scan(
        &session,
        run,
        "no-such-volume",
        &Settings::default(),
        &mut |_| {},
    );

    assert_eq!(outcome.unwrap(), ScanOutcome::Cancelled);
    assert!(session.last_scan().is_none());
    assert!(session.begin().is_ok(), "the Scan kept the session busy");
}

#[test]
fn an_app_rescan_cancelled_before_its_walk_starts_is_cancelled() {
    let root = fixture();
    write(&root.join("home/proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    let session = ScanSession::default();
    session.store(LastScan::new(&run.input(WALK_REGISTRY), report.clone()));
    let guard = session.begin().unwrap();

    assert!(session.cancel());
    let outcome = run_rescan(&session, guard, "cachedir-tag", &run.settings, &mut |_| {});

    assert_eq!(outcome.unwrap(), RescanOutcome::Cancelled);
    assert_eq!(session.last_scan().unwrap().report, report);
    assert!(session.begin().is_ok(), "the rescan kept the session busy");
}

#[test]
fn an_app_rescan_before_any_scan_is_refused_and_frees_the_session() {
    let session = ScanSession::default();
    assert!(matches!(
        run_rescan(
            &session,
            session.begin().unwrap(),
            "cachedir-tag",
            &Settings::default(),
            &mut |_| {}
        ),
        Err(ScanError::NoPreviousScan)
    ));
    assert!(session.begin().is_ok());
}

#[test]
fn an_app_rescan_swaps_its_result_into_the_stored_scan() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    let session = ScanSession::default();
    session.store(LastScan::new(&run.input(WALK_REGISTRY), report));
    write(&tagged.join("blob"), &[b'c'; 64 * 1024]);

    let mut seen = Vec::new();
    let category = rescanned(run_rescan(
        &session,
        session.begin().unwrap(),
        "cachedir-tag",
        &run.settings,
        &mut |p| {
            seen.push(p);
        },
    ));

    assert_eq!(category.items[0].item.path, tagged);
    assert_eq!(category.items[0].item.size_bytes, du(&tagged));
    assert!(!seen.is_empty());
    let stored = session.last_scan().unwrap().report;
    assert_eq!(result(&stored, "cachedir-tag"), &category);
    assert!(session.begin().is_ok(), "the rescan kept the session busy");
}

fn always(_: &Candidate<'_>) -> bool {
    true
}

#[test]
fn a_scan_marks_the_items_under_a_protected_path_and_never_preselects_them() {
    let root = fixture();
    let work = root.join("home/work");
    let kept = work.join("app/orphan-cache");
    let free = root.join("home/other/orphan-cache");
    write(&kept.join("blob"), &noise(8 * 1024, 3));
    write(&free.join("blob"), &noise(8 * 1024, 4));
    // Safe and orphaned: pre-selected unless something forbids it.
    let registry: &'static [Detector] = Box::leak(Box::new([Detector {
        safety: Safety::Regenerates,
        orphaned: always,
        ..test_detector(
            "test-orphan",
            Signature::DirNamed {
                dir_name: "orphan-cache",
                accept: always,
            },
        )
    }]));
    let mut run = Run::new(&root);
    run.settings.protected_paths = vec![work];

    let report = run.report(registry);

    let found = items(&report);
    let item = |path: &Path| *found.iter().find(|i| i.item.path == path).unwrap();
    assert!(item(&kept).protected);
    assert!(!item(&kept).preselected);
    assert!(!item(&free).protected);
    assert!(item(&free).preselected);
}

#[test]
fn an_app_rescan_marks_items_with_the_settings_it_is_given() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    let run = Run::new(&root);
    let session = ScanSession::default();
    session.store(LastScan::new(
        &run.input(WALK_REGISTRY),
        run.report(WALK_REGISTRY),
    ));
    let settings = Settings {
        protected_paths: vec![root.join("home/proj")],
        ..Settings::default()
    };

    let category = rescanned(run_rescan(
        &session,
        session.begin().unwrap(),
        "cachedir-tag",
        &settings,
        &mut |_| {},
    ));

    assert_eq!(category.items[0].item.path, tagged);
    assert!(category.items[0].protected);
    assert!(!category.items[0].preselected);
}

fn pinned(tool: &str, version: &str) -> Pin {
    Pin::Version {
        tool: tool.to_owned(),
        version: version.to_owned(),
    }
}

/// Pin files in four projects and six formats under `root/home`, one more
/// under a claimed Item and one in a `~/.cache` entry.
fn pin_tree(root: &Path) {
    let home = root.join("home");
    write(
        &home.join("a/.tool-versions"),
        b"# the team's toolchain\nnodejs 20.11.0\npython 3.12.1 # lts\n",
    );
    write(&home.join("a/.nvmrc"), b"20.11.0\n");
    write(
        &home.join("b/mise.toml"),
        b"[tools]\nnode = [\"20.11.0\", \"18.19.0\"]\n",
    );
    write(
        &home.join("b/rust-toolchain.toml"),
        b"[toolchain]\nchannel = \"1.82.0\"\n",
    );
    write(&home.join("c/.python-version"), b"3.12.1\n");
    write(&home.join("c/.sdkmanrc"), b"java=21.0.2-tem\n");
    fs::create_dir_all(home.join("d")).unwrap();
    symlink(home.join("a/.tool-versions"), home.join("d/.tool-versions")).unwrap();
    write(&home.join("e/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&home.join("e/cache/debug/.nvmrc"), b"22.0.0\n");
    write(&home.join(".cache/x/.nvmrc"), b"16.20.2\n");
}

#[test]
fn the_scan_indexes_the_pins_of_every_offered_directory() {
    let root = fixture();
    pin_tree(&root);
    let run = Run::new(&root);
    let home = &run.home;

    let report = run.report(WALK_REGISTRY);

    let mut want = PinIndex::default();
    want.insert(
        &home.join("a"),
        [
            pinned("node", "20.11.0"),
            pinned("python", "3.12.1"),
            pinned("node", "20.11.0"),
        ],
    );
    want.insert(
        &home.join("b"),
        [
            pinned("node", "20.11.0"),
            pinned("node", "18.19.0"),
            pinned("rust", "1.82.0"),
        ],
    );
    want.insert(
        &home.join("c"),
        [pinned("python", "3.12.1"), pinned("java", "21.0.2-tem")],
    );
    want.insert(&home.join("d"), [Pin::Unknown { tool: None }]);
    want.insert(&home.join(".cache/x"), [pinned("node", "16.20.2")]);
    assert_eq!(report.pins, want);

    let path = |rel: &str| home.join(rel).display().to_string();
    assert_eq!(
        report.pins.pinned()["node"]["20.11.0"],
        BTreeSet::from([path("a"), path("b")])
    );
    assert_eq!(report.pins.unknown_any_tool(), &BTreeSet::from([path("d")]));
    assert!(
        !report.pins.pinned()["node"].contains_key("22.0.0"),
        "under a claimed Item"
    );
    assert_eq!(
        result(&report, "cachedir-tag").items[0].item.path,
        home.join("e/cache")
    );
    let cache_entries: Vec<&Path> = result(&report, cache_remainder::ID)
        .items
        .iter()
        .flat_map(|i| cache_remainder::occupied(&i.item))
        .collect();
    assert_eq!(cache_entries, [home.join(".cache/x")]);
}

#[test]
fn a_rescan_keeps_the_stored_scans_pins() {
    let root = fixture();
    pin_tree(&root);
    let run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    assert!(!report.pins.pinned().is_empty());
    let session = ScanSession::default();
    session.store(LastScan::new(&run.input(WALK_REGISTRY), report.clone()));
    write(&run.home.join("e/cache/.nvmrc"), b"23.0.0\n");
    write(&run.home.join("f/.nvmrc"), b"23.0.0\n");

    let category = rescanned(run_rescan(
        &session,
        session.begin().unwrap(),
        "cachedir-tag",
        &run.settings,
        &mut |_| {},
    ));

    let stored = session.last_scan().unwrap().report;
    assert_eq!(result(&stored, "cachedir-tag"), &category);
    assert_eq!(stored.pins, report.pins);
}

/// Every directory path `pins` names, whatever it says of it.
fn indexed_paths(pins: &PinIndex) -> BTreeSet<&str> {
    let pinned = pins.pinned().values().flat_map(|v| v.values()).flatten();
    let unknown = pins.unknown().values().flatten();
    pinned
        .chain(unknown)
        .chain(pins.unknown_any_tool())
        .map(String::as_str)
        .collect()
}

#[test]
fn the_scan_skips_pins_in_third_party_trees_and_claimed_dirs() {
    let root = fixture();
    pin_tree(&root);
    let run = Run::new(&root);
    let home = &run.home;
    let before = run.report(WALK_REGISTRY);
    write(&home.join("proj/.nvmrc"), b"18.19.0\n");
    write(&home.join("proj/node_modules/dep/.nvmrc"), b"16\n");
    fs::create_dir_all(home.join("proj/node_modules/dep2")).unwrap();
    symlink(
        home.join("a/.tool-versions"),
        home.join("proj/node_modules/dep2/.tool-versions"),
    )
    .unwrap();
    write(&home.join(".nvm/versions/node/v18/.nvmrc"), b"18\n");
    write(&home.join("e/cache/.nvmrc"), b"23.0.0\n");

    let report = run.report(WALK_REGISTRY);

    let path = |rel: &str| home.join(rel).display().to_string();
    let mut want = indexed_paths(&before.pins);
    let proj = path("proj");
    want.insert(&proj);
    assert_eq!(indexed_paths(&report.pins), want);
    assert_eq!(
        report.pins.pinned()["node"]["18.19.0"],
        BTreeSet::from([path("b"), path("proj")])
    );
    let any_tool = report.pins.unknown_any_tool();
    assert!(!any_tool.contains(&path("proj/node_modules/dep2")));
    assert_eq!(any_tool, before.pins.unknown_any_tool());
    for version in ["16", "18", "23.0.0"] {
        assert!(
            !report.pins.pinned()["node"].contains_key(version),
            "{version}"
        );
    }
    assert_eq!(
        result(&report, "cachedir-tag").items[0].item.path,
        home.join("e/cache")
    );
}

/// A project a detector claims (`node_modules`) and plain files, under `dir`.
/// The project is a repository, so it is claimed outside home too.
fn claimable_tree(dir: &Path) {
    write(&dir.join("proj/.git/HEAD"), b"ref: refs/heads/main\n");
    write(&dir.join("proj/package.json"), b"{}");
    write(
        &dir.join("proj/node_modules/dep/index.js"),
        &noise(16 * 1024, 7),
    );
    write(&dir.join("notes.txt"), &noise(8 * 1024, 8));
    write(&dir.join("deep/big.bin"), &noise(64 * 1024, 9));
    settle(&[
        dir.join("proj/node_modules/dep/index.js"),
        dir.join("notes.txt"),
        dir.join("deep/big.bin"),
    ]);
}

/// The Items of `report` at or under `path`, in any Category.
fn items_under<'r>(report: &'r ScanReport, path: &Path) -> Vec<&'r ScanItem> {
    items(report)
        .into_iter()
        .filter(|i| i.item.path.starts_with(path))
        .collect()
}

#[test]
fn an_excluded_subtree_has_no_items_and_none_of_its_bytes_is_counted() {
    let root = fixture();
    let work = root.join("home/work");
    claimable_tree(&work);
    write(&root.join("home/.cache/app/blob"), &noise(8 * 1024, 10));
    write(&root.join("other/file"), &noise(8 * 1024, 11));
    let mut run = Run::new(&root);
    let open = run.report(WALK_REGISTRY);
    assert_eq!(
        result(&open, "node-modules").items[0].item.path,
        work.join("proj/node_modules")
    );

    run.settings.excluded_paths = vec![work.clone()];
    let report = run.report(WALK_REGISTRY);

    assert_eq!(items_under(&report, &work), Vec::<&ScanItem>::new());
    assert_eq!(result(&report, "node-modules").items, []);
    assert_eq!(
        result(&report, cache_remainder::ID).items[0].item.path,
        root.join("home/.cache")
    );
    assert_eq!(
        report.unclaimed_bytes + item_bytes(&report),
        du(&root) - du(&work)
    );
    // The same fixture without the subtree, scanned with nothing excluded.
    let moved = fixture().join("work");
    fs::rename(&work, &moved).unwrap();
    run.settings.excluded_paths = Vec::new();
    let without = run.report(WALK_REGISTRY);
    assert_eq!(report.unclaimed_bytes, without.unclaimed_bytes);
    assert_eq!(items(&report), items(&without));
}

#[test]
fn an_excluded_cache_entry_is_not_part_of_the_remainder() {
    let root = fixture();
    let cache = root.join("home/.cache");
    let kept = cache.join("kept");
    let hidden = cache.join("hidden");
    write(&kept.join("blob"), &noise(8 * 1024, 12));
    write(&hidden.join("blob"), &noise(32 * 1024, 13));
    settle(&[kept.join("blob"), hidden.join("blob")]);
    let mut run = Run::new(&root);
    run.settings.excluded_paths = vec![hidden.clone()];

    let report = run.report(WALK_REGISTRY);

    let remainder = result(&report, cache_remainder::ID);
    assert_eq!(remainder.total_bytes, du(&kept), "{remainder:?}");
    assert_eq!(items_under(&report, &hidden), Vec::<&ScanItem>::new());
}

/// A repository outside home whose `node_modules` is claimed only because
/// the project holds `.git`, with a reflog and a large object store.
fn repo_tree(proj: &Path) {
    write(&proj.join(".git/HEAD"), b"ref: refs/heads/main\n");
    write(
        &proj.join(".git/logs/HEAD"),
        b"0000 1111 A U Thor <a@example.com> 1700000000 +0000\tcommit: one\n",
    );
    write(&proj.join(".git/objects/pack/big"), &noise(64 * 1024, 20));
    write(&proj.join("package.json"), b"{}");
    write(
        &proj.join("node_modules/dep/index.js"),
        &noise(16 * 1024, 21),
    );
    settle(&[
        proj.join(".git/objects/pack/big"),
        proj.join("node_modules/dep/index.js"),
    ]);
}

#[test]
fn excluding_a_projects_git_directory_keeps_its_items_as_they_were() {
    let root = fixture();
    let proj = root.join("work/proj");
    repo_tree(&proj);
    let mut run = Run::new(&root);
    let open = run.report(WALK_REGISTRY);
    let claimed = items_under(&open, &proj);
    assert_eq!(claimed.len(), 1, "{claimed:?}");
    assert_eq!(claimed[0].item.path, proj.join("node_modules"));
    assert!(claimed[0].item.project.is_some());

    run.settings.excluded_paths = vec![proj.join(".git")];
    let report = run.report(WALK_REGISTRY);

    // Same Category, project, staleness and pre-selection: only bytes go.
    assert_eq!(items_under(&report, &proj), claimed);
    assert_eq!(
        report.unclaimed_bytes + item_bytes(&report),
        du(&root) - du(&proj.join(".git"))
    );
}

#[test]
fn excluding_a_marker_file_keeps_the_items_beside_it_as_they_were() {
    let root = fixture();
    let rs = root.join("home/rs");
    let manifest = rs.join("Cargo.toml");
    write(&manifest, &noise(8 * 1024, 22));
    write(
        &rs.join("target/CACHEDIR.TAG"),
        b"Signature: 8a477f597d28d172789f06886806bc55\n# created by cargo\n",
    );
    write(&rs.join("target/debug/blob"), &noise(16 * 1024, 23));
    settle(&[manifest.clone(), rs.join("target/debug/blob")]);
    let mut run = Run::new(&root);
    let open = run.report(WALK_REGISTRY);
    let claimed = items_under(&open, &rs);
    assert_eq!(claimed.len(), 1, "{claimed:?}");
    assert_eq!(claimed[0].item.detector, "cargo-target");
    assert!(!claimed[0].item.orphaned);

    run.settings.excluded_paths = vec![manifest.clone()];
    let report = run.report(WALK_REGISTRY);

    // The manifest still names the owner and how it is cleaned.
    assert_eq!(items_under(&report, &rs), claimed);
    assert_eq!(
        report.unclaimed_bytes + item_bytes(&report),
        du(&root) - disk(&manifest)
    );
}

#[test]
fn excluding_a_repos_git_directory_never_lets_a_tag_claim_the_repo_root() {
    let root = fixture();
    let repo = root.join("home/work/repo");
    write(&repo.join(".git/HEAD"), b"ref: refs/heads/main\n");
    write(&repo.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&repo.join("cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&repo.join("cache/blob"), &noise(8 * 1024, 24));
    let mut run = Run::new(&root);
    run.settings.excluded_paths = vec![repo.join(".git")];

    let report = run.report(WALK_REGISTRY);

    // D35: the repo root is refused, so the walk descends to the real cache.
    let found: Vec<&Path> = items_under(&report, &repo)
        .iter()
        .map(|i| i.item.path.as_path())
        .collect();
    assert_eq!(found, [repo.join("cache")]);
}

/// `run`'s Scan with `extra` as a second walk root, each root skipped as
/// `scan_target` skips every mount target.
fn with_root<'a>(run: &'a Run, extra: &Path) -> ScanInput<'a> {
    let roots = vec![run.root.clone(), extra.to_path_buf()];
    ScanInput {
        skip: roots.iter().cloned().collect(),
        roots,
        ..run.input(WALK_REGISTRY)
    }
}

/// The report of a Scan of `input` that completes.
fn completed(input: &ScanInput<'_>) -> ScanReport {
    match scan(input, &AtomicBool::new(false), &mut |_| {}).unwrap() {
        ScanOutcome::Completed { report } => *report,
        ScanOutcome::Cancelled => panic!("the Scan was cancelled"),
    }
}

#[test]
fn an_excluded_walk_root_is_not_walked_and_the_mount_points_are_unchanged() {
    let root = fixture();
    write(&root.join("file"), &noise(8 * 1024, 14));
    let extra = fixture();
    claimable_tree(&extra);
    let mut run = Run::new(&root);
    let alone = run.report(WALK_REGISTRY);
    let open = completed(&with_root(&run, &extra));
    assert_eq!(items_under(&open, &extra).len(), 1, "{open:?}");
    let open_points = LastScan::new(&with_root(&run, &extra), open)
        .scan_result()
        .mount_points()
        .to_vec();

    run.settings.excluded_paths = vec![extra.clone()];
    let input = with_root(&run, &extra);
    let report = completed(&input);

    assert_eq!(items_under(&report, &extra), Vec::<&ScanItem>::new());
    assert_eq!(report.unclaimed_bytes, alone.unclaimed_bytes);
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
    let last = LastScan::new(&input, report);
    assert_eq!(last.roots, vec![root.clone(), extra.clone()]);
    assert_eq!(last.scan_result().mount_points(), open_points);
}

#[test]
fn an_excluded_path_that_does_not_exist_leaves_the_scan_unchanged() {
    let root = fixture();
    claimable_tree(&root.join("home/work"));
    let mut run = Run::new(&root);
    let before = run.report(WALK_REGISTRY);

    run.settings.excluded_paths = vec![root.join("home/nope"), root.join("gone/too")];
    let report = run.report(WALK_REGISTRY);

    assert_eq!(report.categories, before.categories);
    assert_eq!(report.unclaimed_bytes, before.unclaimed_bytes);
    assert_eq!(report.denied, before.denied);
}

#[test]
fn a_rescan_drops_an_excluded_root_with_the_settings_it_is_given() {
    let root = fixture();
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("blob"), &noise(8 * 1024, 15));
    let inner = tagged.join("inner");
    write(&inner.join("blob"), &noise(32 * 1024, 16));
    // Under home, where a tag is claimed (D195).
    let extra = root.join("home/mnt");
    let hidden = extra.join("proj/cache");
    write(&hidden.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    settle(&[tagged.join("blob"), inner.join("blob")]);
    let run = Run::new(&root);
    let input = with_root(&run, &extra);
    let report = completed(&input);
    assert_eq!(result(&report, "cachedir-tag").items.len(), 2);
    // Stored with nothing excluded: the rescan reads only its own settings.
    let session = ScanSession::default();
    session.store(LastScan::new(&input, report));
    let settings = Settings {
        excluded_paths: vec![extra.clone(), inner.clone()],
        ..Settings::default()
    };

    let category = rescanned(run_rescan(
        &session,
        session.begin().unwrap(),
        "cachedir-tag",
        &settings,
        &mut |_| {},
    ));

    let paths: Vec<_> = category.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, vec![&tagged]);
    assert_eq!(category.items[0].item.size_bytes, du(&tagged) - du(&inner));
    let dev = fs::symlink_metadata(&extra).unwrap().dev();
    let walk_roots = [(extra.as_path(), dev)];
    let skip = BTreeSet::new();
    assert_eq!(
        walk_root_of(&hidden, &walk_roots, &skip, &[]),
        Some((extra.as_path(), dev))
    );
    assert_eq!(
        walk_root_of(&hidden, &walk_roots, &skip, std::slice::from_ref(&extra)),
        None
    );
}

/// One Item per printed line, each at the path the line names, and one
/// `listed 4096` reading.
fn item_per_line(run: ProbeRun<'_>, _: Vec<(Item, bool)>, _: &HostContext) -> Findings {
    let ProbeRun::Printed { stdout } = run else {
        return Findings::default();
    };
    let items = stdout
        .lines()
        .map(|line| {
            let item = Item {
                path: PathBuf::from(line),
                category: Category::SystemApps,
                safety: Safety::YourCall,
                clean: CleanMethod::RemoveTree {
                    path: PathBuf::from(line),
                },
                size_bytes: 1024,
                staleness: Staleness::Unknown,
                orphaned: false,
                project: None,
                detector: "test-probe",
                label: "Test probe",
                recurrence_tip: None,
                note: None,
                owner: None,
                unavailable: None,
                toolchain: None,
                snapshot: None,
                game: None,
                agent_worktree: None,
            };
            (item, true)
        })
        .collect();
    Findings {
        items,
        readings: vec![ProbeReading {
            label: "listed".into(),
            size_bytes: 4096,
        }],
        ..Findings::default()
    }
}

#[test]
fn a_probe_item_under_an_excluded_path_is_dropped() {
    let root = fixture();
    let mut run = Run::new(&root);
    run.settings.excluded_paths = vec![PathBuf::from("/var/lib/excluded")];
    let registry = probe_registry(
        &[
            "/usr/bin/printf",
            "/var/lib/kept\n/var/lib/excluded\n/var/lib/excluded/inner\n",
        ],
        item_per_line,
    );

    let report = run.report(registry);

    let result = probe_result(&report);
    let paths: Vec<_> = result.items.iter().map(|i| &i.item.path).collect();
    assert_eq!(paths, vec![Path::new("/var/lib/kept")]);
    // A claim-less probe's reading measures no excluded tree: it is kept.
    assert_eq!(result.readings.len(), 1);

    let rescanned = rescanned(rescan(
        &run.input(registry),
        &report,
        "test-probe",
        &AtomicBool::new(false),
        &mut |_| {},
    ));
    assert_eq!(rescanned.items, result.items);
}

#[test]
fn a_claiming_probe_whose_path_is_excluded_finds_nothing() {
    let root = fixture();
    let claimed = root.join("var/lib/tool");
    write(&claimed.join("blob"), &[b'b'; 8192]);
    let mut run = Run::new(&root);
    run.settings.excluded_paths = vec![root.join("var/lib")];

    let report = run.report(claiming_probe_registry(&claimed));

    let result = probe_result(&report);
    assert!(result.items.is_empty(), "{:?}", result.items);
    assert!(result.readings.is_empty(), "{:?}", result.readings);
    assert_eq!(result.total_bytes, 0);
}

/// Detector ids as `Settings::disabled_detectors` stores them.
fn disabling(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn ids(report: &ScanReport) -> Vec<&str> {
    report.categories.iter().map(|c| c.id).collect()
}

#[test]
fn a_disabled_detector_has_no_category_and_its_bytes_are_unclaimed() {
    let root = fixture();
    let mut run = Run::new(&root);
    let trash = run.home.join(".local/share/Trash");
    write(&trash.join("files/old"), &noise(16 * 1024, 17));
    write(&root.join("other/file"), &noise(8 * 1024, 18));
    settle(&[trash.join("files/old"), root.join("other/file")]);
    let enabled = run.report(WALK_REGISTRY);
    let found = &result(&enabled, "trash").items;
    assert_eq!(found.len(), 1, "{found:?}");

    run.settings.disabled_detectors = disabling(&["trash"]);
    let report = run.report(WALK_REGISTRY);

    assert!(!ids(&report).contains(&"trash"), "{:?}", ids(&report));
    let others: Vec<&CategoryResult> = enabled
        .categories
        .iter()
        .filter(|c| c.id != "trash")
        .collect();
    assert_eq!(report.categories.iter().collect::<Vec<_>>(), others);
    assert_eq!(
        report.unclaimed_bytes,
        enabled.unclaimed_bytes + found[0].item.size_bytes
    );
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn a_disabled_thumbnails_directory_is_not_a_cache_remainder_entry() {
    let root = fixture();
    let mut run = Run::new(&root);
    let cache = run.home.join(".cache");
    let thumbs = cache.join("thumbnails");
    let shaders = cache.join("mesa_shader_cache");
    write(&thumbs.join("normal/x.png"), &noise(16 * 1024, 19));
    write(&shaders.join("blob"), &noise(8 * 1024, 21));
    settle(&[thumbs.join("normal/x.png"), shaders.join("blob")]);
    let enabled = run.report(WALK_REGISTRY);
    let paths: Vec<_> = result(&enabled, "thumbnails")
        .items
        .iter()
        .map(|i| &i.item.path)
        .collect();
    assert_eq!(paths, vec![&thumbs]);

    run.settings.disabled_detectors = disabling(&["thumbnails"]);
    let report = run.report(WALK_REGISTRY);

    let remainder = result(&report, cache_remainder::ID);
    let occupied: Vec<&Path> = remainder
        .items
        .iter()
        .flat_map(|i| cache_remainder::occupied(&i.item))
        .collect();
    assert_eq!(occupied, vec![shaders.as_path()], "{remainder:?}");
    assert_eq!(remainder.total_bytes, du(&shaders));
    assert_eq!(
        report.unclaimed_bytes,
        enabled.unclaimed_bytes + du(&thumbs)
    );

    // A rescan of the remainder does not offer it either.
    let category = rescanned(rescan(
        &run.input(WALK_REGISTRY),
        &report,
        cache_remainder::ID,
        &AtomicBool::new(false),
        &mut |_| {},
    ));
    assert_eq!(category.items, remainder.items);
}

#[test]
fn a_disabled_cache_remainder_has_no_category_and_its_bytes_are_unclaimed() {
    let root = fixture();
    let mut run = Run::new(&root);
    let shaders = run.home.join(".cache/mesa_shader_cache");
    write(&shaders.join("blob"), &noise(8 * 1024, 22));
    settle(&[shaders.join("blob")]);
    let enabled = run.report(WALK_REGISTRY);
    assert_eq!(
        result(&enabled, cache_remainder::ID).total_bytes,
        du(&shaders)
    );

    run.settings.disabled_detectors = disabling(&[cache_remainder::ID]);
    let report = run.report(WALK_REGISTRY);

    assert!(!ids(&report).contains(&cache_remainder::ID));
    assert_eq!(report.unclaimed_bytes, du(&root));
}

#[test]
fn a_rescan_of_a_disabled_category_is_refused() {
    let root = fixture();
    write(
        &root.join("home/.local/share/Trash/files/old"),
        &noise(4096, 23),
    );
    write(
        &root.join("home/.cache/mesa_shader_cache/blob"),
        &noise(4096, 24),
    );
    let mut run = Run::new(&root);
    let report = run.report(WALK_REGISTRY);
    for id in ["trash", cache_remainder::ID] {
        run.settings.disabled_detectors = disabling(&[id]);
        let outcome = rescan(
            &run.input(WALK_REGISTRY),
            &report,
            id,
            &AtomicBool::new(false),
            &mut |_| {},
        );
        assert!(
            matches!(&outcome, Err(ScanError::CategoryDisabled(got)) if got == id),
            "{id}: {outcome:?}"
        );
    }

    // The app's rescan reads the settings it is given, not the Scan's.
    let session = ScanSession::default();
    session.store(LastScan::new(&run.input(WALK_REGISTRY), report.clone()));
    let settings = Settings {
        disabled_detectors: disabling(&["trash"]),
        ..Settings::default()
    };
    let outcome = run_rescan(
        &session,
        session.begin().unwrap(),
        "trash",
        &settings,
        &mut |_| {},
    );
    assert!(
        matches!(&outcome, Err(ScanError::CategoryDisabled(id)) if id == "trash"),
        "{outcome:?}"
    );
    assert_eq!(session.last_scan().unwrap().report, report);
    drop(session.begin().unwrap());
}

#[test]
fn a_rescan_of_a_category_off_at_scan_time_is_refused_before_any_walk() {
    let root = fixture();
    claimable_tree(&root.join("home"));
    // `trash` rescans its known root, so a late refusal would walk it.
    write(
        &root.join("home/.local/share/Trash/files/old"),
        &noise(4096, 25),
    );
    let mut run = Run::new(&root);
    for id in ["node-modules", "trash"] {
        run.settings.disabled_detectors = disabling(&[id]);
        let report = run.report(WALK_REGISTRY);
        assert!(!ids(&report).contains(&id), "{id}");

        run.settings.disabled_detectors.clear();
        let mut calls = 0;
        let outcome = rescan(
            &run.input(WALK_REGISTRY),
            &report,
            id,
            &AtomicBool::new(false),
            &mut |_| calls += 1,
        );

        assert!(
            matches!(&outcome, Err(ScanError::CategoryNotInScan(got)) if got == id),
            "{id}: {outcome:?}"
        );
        assert_eq!(
            outcome.unwrap_err().to_string(),
            format!("{id} was off when this Scan ran; run a new Scan to include it")
        );
        assert_eq!(calls, 0, "{id}: the rescan walked");
    }
}

#[test]
fn a_disabled_probe_detector_is_not_run() {
    // A `docker` whose probe leaves a marker file behind when it runs.
    let marker = fixture().join("probe-ran");
    let path: &'static str = Box::leak(marker.display().to_string().into_boxed_str());
    let argv: &'static [&'static str] = Box::leak(Box::new(["/usr/bin/touch", path]));
    let registry: &'static [Detector] = Box::leak(Box::new([Detector {
        signature: Signature::Probe {
            argv,
            claims: None,
            read: label_and_bytes,
        },
        ..docker::DETECTOR
    }]));
    let mut run = Run::new(&fixture());
    run.settings.disabled_detectors = disabling(&["docker"]);

    let report = run.report(registry);

    assert!(!marker.exists(), "the disabled probe ran");
    assert_eq!(
        ids(&report),
        [
            cache_remainder::ID,
            vm_image::ID,
            large_file::ID,
            libvirt::SESSION_ID,
            libvirt::SYSTEM_ID,
            agent_worktree::ID
        ]
    );

    run.settings.disabled_detectors = Vec::new();
    let report = run.report(registry);
    assert!(marker.exists(), "the enabled probe did not run");
    assert_eq!(
        ids(&report),
        [
            "docker",
            cache_remainder::ID,
            vm_image::ID,
            large_file::ID,
            libvirt::SESSION_ID,
            libvirt::SYSTEM_ID,
            agent_worktree::ID
        ]
    );
}

#[test]
fn a_scan_with_every_detector_disabled_has_only_unclaimed_bytes() {
    let root = fixture();
    write(&root.join("proj/cache/CACHEDIR.TAG"), CACHEDIR_TAG);
    claimable_tree(&root.join("home/work"));
    write(
        &root.join("home/.local/share/Trash/files/old"),
        &noise(4096, 25),
    );
    write(&root.join("home/.cache/thumbnails/x.png"), &noise(4096, 26));
    write(&root.join("home/.cache/pip/wheel"), &noise(4096, 27));
    let mut run = Run::new(&root);
    run.settings.disabled_detectors = detector_ids().into_iter().map(str::to_owned).collect();

    // The real registry: with every detector off, no probe may run.
    let report = run.report(REGISTRY);

    assert_eq!(report.categories, []);
    assert_eq!(report.denied, []);
    assert_eq!(report.unclaimed_bytes, du(&root));
}

#[test]
fn a_rescan_lets_an_enabled_detector_win_what_a_disabled_one_would() {
    let root = fixture();
    let mut run = Run::new(&root);
    let thumbs = run.home.join(".cache/thumbnails");
    write(&thumbs.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&thumbs.join("normal/x.png"), &noise(8 * 1024, 28));
    run.settings.disabled_detectors = disabling(&["thumbnails"]);
    let report = run.report(WALK_REGISTRY);
    let tagged = &result(&report, "cachedir-tag").items;
    assert_eq!(tagged.len(), 1, "{tagged:?}");
    assert_eq!(tagged[0].item.path, thumbs);

    let category = rescanned(rescan(
        &run.input(WALK_REGISTRY),
        &report,
        "cachedir-tag",
        &AtomicBool::new(false),
        &mut |_| {},
    ));

    assert_eq!(category.items, *tagged);
}

/// A non-UTF-8 `__pycache__` would reach `rm` in its repository's aggregate
/// only as a lossy operand it silently skips. The walk never claims one, and
/// [`python_pycache::aggregate`] leaves one it is handed as its own
/// RemoveTree Item, which the Plan refuses. leteo-core cannot build such a
/// path, so this is tested here.
#[test]
fn a_non_utf8_pycache_stays_out_of_its_repositorys_aggregate() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let root = fixture();
    let run = Run::new(&root);
    let proj = run.home.join("proj");
    fs::create_dir_all(proj.join(".git")).unwrap();
    let plain = proj.join("pkg/__pycache__");
    write(&plain.join("a.pyc"), &noise(8 * 1024, 31));
    let odd = proj.join(OsStr::from_bytes(b"\xff")).join("__pycache__");
    write(&odd.join("b.pyc"), &noise(16 * 1024, 32));

    let report = run.report(WALK_REGISTRY);
    let found = &result(&report, python_pycache::DETECTOR.id).items;
    assert_eq!(found.len(), 1, "{found:?}");
    let scanned = &found[0].item;
    assert_eq!(scanned.path, proj);
    assert!(items(&report)
        .iter()
        .all(|i| i.item.path.to_str().is_some()));

    let member = |path: &Path, size_bytes| Item {
        path: path.to_path_buf(),
        clean: CleanMethod::RemoveTree {
            path: path.to_path_buf(),
        },
        size_bytes,
        ..scanned.clone()
    };
    let loose = (member(&odd, 100), true);
    let out = python_pycache::aggregate(vec![loose.clone(), (member(&plain, 1), true)]);
    assert_eq!(out.len(), 2, "{out:?}");
    assert_eq!(out[0], loose);
    let folded = &out[1].0;
    assert_eq!(folded.path, proj);
    assert_eq!(folded.size_bytes, 1);
    let CleanMethod::ToolCommand { argv } = &folded.clean else {
        panic!("not a ToolCommand: {folded:?}");
    };
    assert!(argv.iter().all(|arg| !arg.contains('\u{FFFD}')), "{argv:?}");
    assert_eq!(argv[4..], [plain.to_str().unwrap()]);

    let scan = ScanResult::new(
        run.home.clone(),
        vec![root.clone()],
        out.into_iter().map(|(item, _)| item).collect(),
    );
    let ids: Vec<ItemId> = scan.items().map(|(id, _)| id).collect();
    assert_eq!(
        Plan::from_selection(&scan, &ids[..1], &[]),
        Err(PlanError::NonUtf8ItemPath(ids[0]))
    );
    assert!(Plan::from_selection(&scan, &ids[1..], &[]).is_ok());
}

/// [`large_file::largest`] never lists a non-UTF-8 path, whose `rm` operand
/// could only be shown lossily. leteo-core cannot build such a path, so this
/// is tested here.
#[test]
fn a_non_utf8_large_file_is_not_listed() {
    use leteo_core::detectors::{large_file, FileEntry};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let entry = |path: PathBuf| FileEntry {
        path,
        size_bytes: 2 << 30,
        modified: None,
    };
    let home = PathBuf::from("/home/ana");
    let files = [
        entry(home.join(OsStr::from_bytes(b"\xff.bin"))),
        entry(home.join("plain.bin")),
    ];
    let paths: Vec<_> = large_file::largest(&home, &files, &[])
        .into_iter()
        .map(|item| item.path)
        .collect();
    assert_eq!(paths, [home.join("plain.bin")]);
}

#[test]
fn a_snapshot_path_has_no_device_even_when_the_working_directory_holds_one_named_like_it() {
    let config = format!("leteo-item-devs-{}", std::process::id());
    let identifier = PathBuf::from(format!("snapper:{config}/5"));
    fs::create_dir_all(&identifier).unwrap();
    let devs = item_devs(&[snapshot(&config, 5)]);
    let _ = fs::remove_dir_all(format!("snapper:{config}"));
    assert_eq!(devs, BTreeMap::new());
}

/// File-pass thresholds small enough for a fixture: a large file above
/// 64 KiB on disk, an image above 128 KiB, the production limit.
const SMALL_FILES: FileFloors = FileFloors {
    large: 64 * 1024,
    image: 128 * 1024,
    cap: large_file::LIMIT,
    uid: None,
};

/// A Scan of `root` with the [`SMALL_FILES`] thresholds.
fn small_files_run(root: &Path) -> Run {
    Run {
        files: SMALL_FILES,
        ..Run::new(root)
    }
}

/// The paths of the Items in the result `id`.
fn paths_in<'r>(report: &'r ScanReport, id: &str) -> Vec<&'r Path> {
    result(report, id)
        .items
        .iter()
        .map(|i| i.item.path.as_path())
        .collect()
}

#[test]
fn large_file_lists_an_unclaimed_file_with_on_disk_size() {
    let root = fixture();
    let run = small_files_run(&root);
    let big = run.home.join("videos/big.bin");
    let small = run.home.join("videos/notes.txt");
    write(&big, &noise(96 * 1024, 41));
    write(&small, &noise(8 * 1024, 42));
    settle(&[big.clone(), small]);

    let report = run.report(WALK_REGISTRY);

    let found = &result(&report, large_file::ID).items;
    assert_eq!(found.len(), 1, "{found:?}");
    let listed = &found[0];
    assert_eq!(listed.item.path, big);
    assert_eq!(listed.item.size_bytes, disk(&big));
    assert_eq!(listed.item.safety, Safety::YourCall);
    assert!(!listed.preselected);
    assert!(listed.size_complete);
    let mtime = fs::symlink_metadata(&big).unwrap().mtime();
    assert_eq!(
        listed.item.staleness,
        Staleness::EvidenceMtime {
            file: "big.bin".into(),
            at: mtime,
        }
    );
}

#[test]
fn large_file_lists_only_a_file_the_owner_of_home_owns() {
    let root = fixture();
    let run = small_files_run(&root);
    let big = run.home.join("videos/big.bin");
    write(&big, &noise(96 * 1024, 45));
    settle(std::slice::from_ref(&big));
    let owner = |path: &Path| fs::symlink_metadata(path).unwrap().uid();
    assert_eq!(owner(&run.home), owner(&big));

    let report = run.report(WALK_REGISTRY);
    assert_eq!(paths_in(&report, large_file::ID), [big.as_path()]);

    // A home another user owns, as `/` is unless the test runs as root: the
    // file is no candidate, though its bytes stay unclaimed.
    let other = PathBuf::from("/");
    if owner(&other) == owner(&big) {
        return;
    }
    let foreign = Run {
        home: other,
        ..small_files_run(&root)
    };
    let report = foreign.report(WALK_REGISTRY);
    assert_eq!(result(&report, large_file::ID).items, []);
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn large_file_skips_a_file_inside_a_claimed_item() {
    let root = fixture();
    let run = small_files_run(&root);
    let proj = run.home.join("proj");
    write(&proj.join(".git/HEAD"), b"ref: refs/heads/main\n");
    write(&proj.join("package.json"), b"{}");
    let big = proj.join("node_modules/dep/big.bin");
    write(&big, &noise(96 * 1024, 43));
    settle(std::slice::from_ref(&big));

    let report = run.report(WALK_REGISTRY);

    assert_eq!(
        paths_in(&report, node_modules::DETECTOR.id),
        [proj.join("node_modules")]
    );
    assert_eq!(result(&report, large_file::ID).items, []);
    assert!(disk(&big) > SMALL_FILES.large);
}

/// Steam owns its library's files, which Leteo never edits (D17).
#[test]
fn large_file_skips_a_file_in_a_steam_library() {
    let root = fixture();
    let run = small_files_run(&root);
    let game = run
        .home
        .join(".local/share/Steam/steamapps/common/Game/big.bin");
    let kept = run.home.join("videos/big.bin");
    write(&game, &noise(96 * 1024, 79));
    write(&kept, &noise(96 * 1024, 80));
    settle(&[game.clone(), kept.clone()]);

    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    assert!(disk(&game) > SMALL_FILES.large);
}

#[test]
fn large_file_skips_a_hard_linked_file() {
    let root = fixture();
    let run = small_files_run(&root);
    let kept = run.home.join("videos/kept.bin");
    let linked = run.home.join("videos/linked.bin");
    let second = run.home.join("backup/linked.bin");
    write(&kept, &noise(96 * 1024, 51));
    write(&linked, &noise(96 * 1024, 52));
    fs::create_dir_all(second.parent().unwrap()).unwrap();
    fs::hard_link(&linked, &second).unwrap();
    settle(&[kept.clone(), linked.clone()]);

    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    assert_eq!(fs::symlink_metadata(&linked).unwrap().nlink(), 2);
    assert!(disk(&linked) > SMALL_FILES.large);
}

#[test]
fn large_file_skips_an_excluded_path() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let kept = run.home.join("videos/kept.bin");
    let excluded_dir = run.home.join("work");
    let inside = excluded_dir.join("deep/big.bin");
    let excluded_file = run.home.join("videos/excluded.bin");
    write(&kept, &noise(96 * 1024, 53));
    write(&inside, &noise(96 * 1024, 54));
    write(&excluded_file, &noise(96 * 1024, 55));
    settle(&[kept.clone(), inside.clone(), excluded_file.clone()]);
    run.settings.excluded_paths = vec![excluded_dir, excluded_file.clone()];

    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    assert!(disk(&inside) > SMALL_FILES.large);
    assert!(disk(&excluded_file) > SMALL_FILES.large);
}

#[test]
fn large_file_does_not_follow_a_symlink() {
    let root = fixture();
    let outside = fixture();
    let run = small_files_run(&root);
    let kept = run.home.join("videos/kept.bin");
    let target = outside.join("big.bin");
    let file_link = run.home.join("videos/link.bin");
    let dir_link = run.home.join("linked-dir");
    write(&kept, &noise(96 * 1024, 56));
    write(&target, &noise(192 * 1024, 57));
    symlink(&target, &file_link).unwrap();
    symlink(&outside, &dir_link).unwrap();
    settle(&[kept.clone(), target.clone()]);

    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    assert!(items(&report).iter().all(|i| {
        let path = &i.item.path;
        !path.starts_with(&outside) && *path != file_link && !path.starts_with(&dir_link)
    }));
    assert!(disk(&target) > SMALL_FILES.large);
}

#[test]
fn large_file_lists_exactly_the_limit_largest_first() {
    let root = fixture();
    let limit = 3;
    let run = Run {
        files: FileFloors {
            cap: limit,
            ..SMALL_FILES
        },
        ..Run::new(&root)
    };
    // Distinct sizes, written smallest first. `many` holds more than the
    // limit, so its own top-N drops `f0`; `one` holds the second largest, so
    // the merge across directories must keep it and drop `f1`.
    let files: Vec<PathBuf> = (0..limit as u64 + 2)
        .map(|i| {
            let dir = if i == limit as u64 { "one" } else { "many" };
            run.home.join(format!("{dir}/f{i}.bin"))
        })
        .collect();
    for (i, path) in files.iter().enumerate() {
        write(path, &noise((72 + 16 * i) * 1024, 60 + i as u64));
    }
    settle(&files);

    let report = run.report(WALK_REGISTRY);

    let found = &result(&report, large_file::ID).items;
    let listed: Vec<(&Path, u64)> = found
        .iter()
        .map(|i| (i.item.path.as_path(), i.item.size_bytes))
        .collect();
    let expected: Vec<(&Path, u64)> = files
        .iter()
        .rev()
        .take(limit)
        .map(|p| (p.as_path(), disk(p)))
        .collect();
    assert_eq!(listed, expected);
    assert!(expected.windows(2).all(|w| w[0].1 > w[1].1), "{expected:?}");
    assert!(files.iter().all(|p| disk(p) > SMALL_FILES.large));
}

#[test]
fn vm_image_over_threshold_is_listed_once_not_as_large_file() {
    let root = fixture();
    let run = small_files_run(&root);
    let image = run.home.join("vms/disk.qcow2");
    let between = run.home.join("vms/small.qcow2");
    write(&image, &noise(192 * 1024, 44));
    write(&between, &noise(96 * 1024, 45));
    settle(&[image.clone(), between.clone()]);

    let report = run.report(WALK_REGISTRY);

    let found = &result(&report, vm_image::ID).items;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].item.path, image);
    assert_eq!(found[0].item.size_bytes, disk(&image));
    // An image under the image threshold is still a large file.
    assert_eq!(paths_in(&report, large_file::ID), [between.as_path()]);
    let listed: Vec<&Path> = items(&report)
        .iter()
        .map(|i| i.item.path.as_path())
        .filter(|p| *p == image)
        .collect();
    assert_eq!(listed.len(), 1);
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn a_disabled_vm_image_does_not_hand_its_image_to_large_file() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let image = run.home.join("vms/disk.qcow2");
    write(&image, &noise(192 * 1024, 46));
    settle(std::slice::from_ref(&image));
    run.settings.disabled_detectors = disabling(&[vm_image::ID]);

    let report = run.report(WALK_REGISTRY);

    assert!(!ids(&report).contains(&vm_image::ID), "{:?}", ids(&report));
    assert_eq!(result(&report, large_file::ID).items, []);
    assert_eq!(report.unclaimed_bytes, du(&root));
}

#[test]
fn a_disabled_detectors_directory_offers_no_file_to_the_file_passes() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let model = run.home.join(".lmstudio/models/acme/tiny-7b");
    let weights = model.join("tiny-7b.gguf");
    let nested = model.join("shards/q4/part.bin");
    let image = model.join("disk.qcow2");
    let kept = run.home.join("videos/big.bin");
    write(&weights, &noise(96 * 1024, 70));
    write(&nested, &noise(96 * 1024, 71));
    write(&image, &noise(192 * 1024, 72));
    write(&kept, &noise(96 * 1024, 73));
    settle(&[weights.clone(), nested.clone(), image.clone(), kept.clone()]);
    let enabled = run.report(WALK_REGISTRY);
    assert_eq!(
        paths_in(&enabled, lm_studio::DETECTOR.id),
        [model.as_path()]
    );

    run.settings.disabled_detectors = disabling(&[lm_studio::DETECTOR.id]);
    let report = run.report(WALK_REGISTRY);

    // Only the file outside the model is listed, so the pass still runs.
    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    assert_eq!(result(&report, vm_image::ID).items, []);
    // Its bytes stay unclaimed (D197); only the listed file is an Item.
    assert_eq!(report.unclaimed_bytes, du(&root) - disk(&kept));
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
    assert!([&weights, &nested]
        .iter()
        .all(|p| disk(p) > SMALL_FILES.large));
    assert!(disk(&image) > SMALL_FILES.image);
}

#[test]
fn a_disabled_ollama_does_not_hand_its_blobs_to_large_file() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let blob = run.home.join(".ollama/models/blobs/sha256-0123");
    write(&blob, &noise(96 * 1024, 74));
    settle(std::slice::from_ref(&blob));
    run.settings.disabled_detectors = disabling(&[ollama::DETECTOR.id]);

    let report = run.report(Box::leak(Box::new([ollama::DETECTOR])));

    assert_eq!(result(&report, large_file::ID).items, []);
    assert_eq!(report.unclaimed_bytes, du(&root));
    assert!(disk(&blob) > SMALL_FILES.large);
}

#[test]
fn a_disabled_cache_remainder_offers_no_cache_entry_file_to_large_file() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let big = run.home.join(".cache/some-app/nested/big.bin");
    let kept = run.home.join("videos/big.bin");
    write(&big, &noise(96 * 1024, 75));
    write(&kept, &noise(96 * 1024, 76));
    settle(&[big.clone(), kept.clone()]);
    run.settings.disabled_detectors = disabling(&[cache_remainder::ID]);
    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    // The entry's bytes stay unclaimed; only the listed file is an Item.
    assert_eq!(report.unclaimed_bytes, du(&root) - disk(&kept));
    assert!(disk(&big) > SMALL_FILES.large);
}

#[test]
fn a_cache_entry_a_disabled_detector_would_claim_offers_no_file_to_large_file() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let thumbs = run.home.join(".cache/thumbnails");
    let big = thumbs.join("large/big.png");
    let kept = run.home.join("videos/big.bin");
    write(&big, &noise(96 * 1024, 77));
    write(&kept, &noise(96 * 1024, 78));
    settle(&[big.clone(), kept.clone()]);
    run.settings.disabled_detectors = disabling(&[thumbnails::DETECTOR.id]);

    let report = run.report(WALK_REGISTRY);

    assert_eq!(paths_in(&report, large_file::ID), [kept.as_path()]);
    assert_eq!(result(&report, cache_remainder::ID).items, []);
    assert_eq!(report.unclaimed_bytes, du(&root) - disk(&kept));
    assert!(disk(&big) > SMALL_FILES.large);
}

#[test]
fn disabled_large_file_has_no_result_and_keeps_unclaimed_bytes() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let big = run.home.join("videos/big.bin");
    write(&big, &noise(96 * 1024, 47));
    settle(std::slice::from_ref(&big));
    let enabled = run.report(WALK_REGISTRY);
    assert_eq!(paths_in(&enabled, large_file::ID), [big.as_path()]);

    run.settings.disabled_detectors = disabling(&[large_file::ID]);
    let report = run.report(WALK_REGISTRY);

    assert!(
        !ids(&report).contains(&large_file::ID),
        "{:?}",
        ids(&report)
    );
    assert_eq!(report.unclaimed_bytes, enabled.unclaimed_bytes + disk(&big));
    assert_eq!(report.unclaimed_bytes, du(&root));
}

#[test]
fn enabled_large_file_reduces_unclaimed_bytes() {
    let root = fixture();
    let run = small_files_run(&root);
    let big = run.home.join("videos/big.bin");
    write(&big, &noise(96 * 1024, 48));
    settle(std::slice::from_ref(&big));

    let report = run.report(WALK_REGISTRY);

    assert_eq!(result(&report, large_file::ID).total_bytes, disk(&big));
    assert_eq!(report.unclaimed_bytes, du(&root) - disk(&big));
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn rescan_of_large_file_is_unknown_category() {
    let root = fixture();
    let run = small_files_run(&root);
    write(&run.home.join("vms/disk.qcow2"), &noise(192 * 1024, 49));
    write(&run.home.join("videos/big.bin"), &noise(96 * 1024, 50));
    let report = run.report(WALK_REGISTRY);
    assert_eq!(result(&report, vm_image::ID).items.len(), 1);
    assert_eq!(result(&report, large_file::ID).items.len(), 1);

    for id in [large_file::ID, vm_image::ID] {
        let outcome = rescan(
            &run.input(WALK_REGISTRY),
            &report,
            id,
            &AtomicBool::new(false),
            &mut |_| {},
        );
        assert!(
            matches!(&outcome, Err(ScanError::UnknownCategory(got)) if got == id),
            "{id}: {outcome:?}"
        );
    }
}

/// Everything the early pass emits for `input`, with nothing stopping it.
fn early(input: &ScanInput<'_>) -> Vec<FoundSoFar> {
    let mut found = Vec::new();
    early_findings(input, &AtomicBool::new(false), &mut |f| found.push(f));
    found
}

#[test]
fn early_findings_size_each_known_location_whole() {
    let root = fixture();
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 8192]);
    write(&known.join("deep/more"), &[b'e'; 4096]);
    // Found only by the full walk: a tagged directory is no known location.
    let tagged = root.join("home/proj/cache");
    write(&tagged.join("CACHEDIR.TAG"), CACHEDIR_TAG);
    write(&tagged.join("blob"), &[b'c'; 8192]);
    let registry: &'static [Detector] = Box::leak(Box::new([
        known_path_detector(&known),
        cachedir_tag::DETECTOR,
    ]));
    let run = Run::new(&root);

    let found = early(&run.input(registry));

    assert_eq!(
        found,
        [FoundSoFar {
            id: "test-known",
            category: Category::SystemApps,
            label: "Test detector",
            total_bytes: du(&known),
            size_complete: true,
        }]
    );
}

#[test]
fn early_findings_never_follow_a_symlink_or_enter_an_excluded_path() {
    let root = fixture();
    let real = root.join("elsewhere/data");
    write(&real.join("file"), &[b'd'; 8192]);
    // The known location is a symlink to a real tree: the walk never follows
    // it, so neither does the early pass.
    let linked = root.join("srv/data");
    fs::create_dir_all(root.join("srv")).unwrap();
    symlink(&real, &linked).unwrap();
    // Reached through a symlinked parent.
    let through = root.join("via/data");
    symlink(root.join("elsewhere"), root.join("via")).unwrap();
    let registry: &'static [Detector] = Box::leak(Box::new([
        known_path_detector(&linked),
        test_detector(
            "test-through",
            Signature::KnownPath {
                path: Box::leak(through.display().to_string().into_boxed_str()),
            },
        ),
    ]));
    let run = Run::new(&root);
    assert_eq!(early(&run.input(registry)), []);

    let excluded = root.join("srv/excluded");
    write(&excluded.join("file"), &[b'x'; 8192]);
    let mut run = Run::new(&root);
    run.settings.excluded_paths = vec![excluded.clone()];
    let registry: &'static [Detector] = Box::leak(Box::new([known_path_detector(&excluded)]));
    assert_eq!(early(&run.input(registry)), []);

    // An excluded path inside a known location is left out of its size.
    let known = root.join("srv/known");
    write(&known.join("kept"), &[b'k'; 4096]);
    write(&known.join("skip/file"), &[b's'; 65536]);
    let mut run = Run::new(&root);
    run.settings.excluded_paths = vec![known.join("skip")];
    let registry: &'static [Detector] = Box::leak(Box::new([known_path_detector(&known)]));
    let found = early(&run.input(registry));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].total_bytes, du(&known) - du(&known.join("skip")));
}

#[test]
fn early_findings_stay_on_the_known_locations_device() {
    let root = fixture();
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 4096]);
    let run = Run::new(&root);
    let registry: &'static [Detector] = Box::leak(Box::new([known_path_detector(&known)]));
    // Walked from `/`, the location lies under the root by path, but on the
    // fixture's own tmpfs: `-xdev` keeps the walk off it, so the early pass
    // does not size it either.
    let input = ScanInput {
        roots: vec![PathBuf::from("/")],
        ..run.input(registry)
    };
    let fixture_dev = fs::symlink_metadata(&root).unwrap().dev();
    if fixture_dev != fs::symlink_metadata("/").unwrap().dev() {
        assert_eq!(early(&input), []);
    }
    // Walked from its own root, it is sized.
    assert_eq!(early(&run.input(registry)).len(), 1);
}

#[test]
fn early_findings_skip_a_disabled_detector_and_an_empty_category() {
    let root = fixture();
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 4096]);
    let missing = root.join("srv/missing");
    let registry: &'static [Detector] = Box::leak(Box::new([
        known_path_detector(&known),
        test_detector(
            "test-missing",
            Signature::KnownPath {
                path: Box::leak(missing.display().to_string().into_boxed_str()),
            },
        ),
    ]));
    let mut run = Run::new(&root);
    run.settings.disabled_detectors = vec!["test-known".into()];
    assert_eq!(early(&run.input(registry)), []);
}

#[test]
fn early_findings_size_the_cache_remainder_after_the_detectors() {
    let root = fixture();
    let home = root.join("home");
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 4096]);
    let entry = home.join(".cache/someapp");
    write(&entry.join("blob"), &noise(8192, 7));
    let registry: &'static [Detector] = Box::leak(Box::new([known_path_detector(&known)]));
    let run = Run::new(&root);

    let found = early(&run.input(registry));

    let ids: Vec<&str> = found.iter().map(|f| f.id).collect();
    assert_eq!(ids, ["test-known", cache_remainder::ID]);
    assert_eq!(found[1].total_bytes, du(&entry));
}

#[test]
fn early_findings_run_a_probe_last() {
    let root = fixture();
    let run = Run::new(&root);
    let found = early(&run.input(probe_registry(
        &["/usr/bin/echo", "images 4096"],
        label_and_bytes,
    )));
    assert_eq!(
        found,
        [FoundSoFar {
            id: "test-probe",
            category: Category::SystemApps,
            label: "Test probe",
            total_bytes: 4096,
            size_complete: true,
        }]
    );
}

#[test]
fn a_stopped_early_pass_emits_nothing() {
    let root = fixture();
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 4096]);
    let run = Run::new(&root);
    let mut found = Vec::new();
    early_findings(
        &run.input(Box::leak(Box::new([known_path_detector(&known)]))),
        &AtomicBool::new(true),
        &mut |f| found.push(f),
    );
    assert_eq!(found, []);
}

#[test]
fn a_scan_with_early_findings_reports_what_one_without_them_does() {
    let root = fixture();
    let known = root.join("srv/data");
    write(&known.join("file"), &[b'd'; 8192]);
    for i in 0..40 {
        write(&root.join(format!("src/d{i}/f")), &[b'x'; 4096]);
    }
    let registry: &'static [Detector] = Box::leak(Box::new([known_path_detector(&known)]));
    let run = Run::new(&root);
    let without = run.report(registry);
    let input = ScanInput {
        early_findings: true,
        ..run.input(registry)
    };
    let mut seen = Vec::new();

    let outcome = scan_with_clock(
        &input,
        FileFloors::SCAN,
        &AtomicBool::new(false),
        &mut every_reading(),
        &mut |p| seen.push(p),
    );

    let ScanOutcome::Completed { report } = outcome.unwrap() else {
        panic!("the Scan was cancelled");
    };
    assert_eq!(
        ScanReport {
            duration_ms: 0,
            ..*report
        },
        ScanReport {
            duration_ms: 0,
            ..without
        }
    );
    assert!(!seen.is_empty());
    for (n, p) in seen.iter().enumerate() {
        assert_eq!(p.used_bytes, 1 << 39, "{p:?}");
        assert_eq!(p.elapsed_ms, (n as u64 + 1) * 1000, "{p:?}");
        // Whatever arrived in time is the known location, whole.
        for f in &p.found {
            assert_eq!((f.id, f.total_bytes), ("test-known", du(&known)), "{f:?}");
        }
    }
}

#[test]
fn a_cancelled_scan_with_early_findings_still_ends_cancelled() {
    let root = fixture();
    for i in 0..20 {
        write(&root.join(format!("src/d{i}/f")), b"x");
    }
    let run = Run::new(&root);
    let input = ScanInput {
        early_findings: true,
        ..run.input(probe_registry(&["/usr/bin/sleep", "5"], label_and_bytes))
    };
    let cancel = AtomicBool::new(false);
    let started = Instant::now();

    let outcome = scan(&input, &cancel, &mut |_| {
        cancel.store(true, Ordering::Relaxed)
    });

    assert_eq!(outcome.unwrap(), ScanOutcome::Cancelled);
    // The early pass's probe was killed, not waited for.
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
}

/// A Scan of `root` on a host whose uv keeps its cache at `cache`.
fn run_with_uv_at(root: &Path, cache: &Path) -> Run {
    let mut run = Run::new(root);
    run.host
        .tool_paths
        .insert(UV_CACHE.to_owned(), cache.to_path_buf());
    run
}

/// Where the uv Items of `report` are.
fn uv_paths(report: &ScanReport) -> Vec<PathBuf> {
    items(report)
        .iter()
        .filter(|i| i.item.detector == "uv")
        .map(|i| i.item.path.clone())
        .collect()
}

#[test]
fn a_moved_cache_is_claimed_inside_dot_cache_and_inside_another_detectors_root() {
    // In `~/.cache` below an entry of its own, under poetry's cache dir,
    // whose children alone are claimed, and outside home.
    for rel in ["home/.cache/tools/uv", "home/.cache/pypoetry/uv", "srv/uv"] {
        let root = fixture();
        let cache = root.join(rel);
        write(&cache.join("wheels/a"), &[1; 8192]);
        write(
            &root.join("home/.cache/pypoetry/cache/repositories/x"),
            &[1; 4096],
        );
        let run = run_with_uv_at(&root, &cache);
        let report = run.report(WALK_REGISTRY);

        assert_eq!(uv_paths(&report), [cache.as_path()], "{rel}");
        // Nothing around it is offered as a tree that holds it.
        for other in items(&report) {
            for path in cache_remainder::occupied(&other.item) {
                assert!(
                    other.item.detector == "uv" || !cache.starts_with(path),
                    "{rel}: {}",
                    path.display()
                );
            }
        }

        let again = rescanned(rescan(
            &run.input(WALK_REGISTRY),
            &report,
            "uv",
            &AtomicBool::new(false),
            &mut |_| {},
        ));
        assert_eq!(again.items.len(), 1, "{rel}");
        assert_eq!(again.items[0].item.path, cache, "{rel}");
    }
}

#[test]
fn a_moved_cache_inside_a_claimed_item_stays_part_of_that_item() {
    let root = fixture();
    let cache = root.join("home/.npm/_cacache/uv");
    write(&cache.join("wheels/a"), &[1; 8192]);
    let report = run_with_uv_at(&root, &cache).report(WALK_REGISTRY);
    assert!(uv_paths(&report).is_empty());
    assert!(items(&report).iter().any(|i| i.item.detector == "npm"));
}

#[test]
fn a_moved_cache_on_another_volume_is_not_claimed() {
    let root = fixture();
    let elsewhere = fixture();
    let mounted = root.join("mnt/uv");
    write(&elsewhere.join("uv/wheels/a"), &[1; 8192]);
    write(&mounted.join("wheels/a"), &[1; 8192]);

    let outside = run_with_uv_at(&root, &elsewhere.join("uv"));
    assert!(uv_paths(&outside.report(WALK_REGISTRY)).is_empty());

    let run = run_with_uv_at(&root, &mounted);
    let input = ScanInput {
        skip: BTreeSet::from([root.join("mnt")]),
        ..run.input(WALK_REGISTRY)
    };
    let outcome = scan(&input, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let ScanOutcome::Completed { report } = outcome else {
        panic!("the Scan was cancelled");
    };
    assert!(uv_paths(&report).is_empty());
}

/// Two pyenv versions and one nvm version under `run`'s home, `3.11.9`
/// pyenv's default and `3.12.1` pinned by a project.
fn toolchain_tree(run: &Run) {
    for version in ["3.11.9", "3.12.1", "3.13.0"] {
        let bin = run.home.join(".pyenv/versions").join(version);
        write(&bin.join("bin/python"), &noise(4096, 80));
    }
    write(&run.home.join(".nvm/versions/node/v20.11.0/bin/node"), b"x");
    write(&run.home.join(".pyenv/version"), b"3.11.9\n");
    write(&run.home.join("proj/.python-version"), b"3.12\n");
}

/// The versions of the Category `id` flagged unpinned.
fn unpinned(category: &CategoryResult) -> Vec<&str> {
    let mut versions: Vec<&str> = category
        .items
        .iter()
        .filter_map(|i| i.item.toolchain.as_ref())
        .filter(|t| t.unpinned)
        .map(|t| t.version.as_str())
        .collect();
    versions.sort_unstable();
    versions
}

fn rescan_of(run: &Run, last: &ScanReport, id: &str) -> CategoryResult {
    rescanned(rescan(
        &run.input(WALK_REGISTRY),
        last,
        id,
        &AtomicBool::new(false),
        &mut |_| {},
    ))
}

#[test]
fn a_scan_flags_the_versions_no_project_or_default_keeps() {
    let root = fixture();
    let run = Run::new(&root);
    toolchain_tree(&run);

    let report = run.report(WALK_REGISTRY);

    assert_eq!(unpinned(result(&report, "pyenv-version")), ["3.13.0"]);
    // nvm has no default alias, so nothing keeps its one version.
    assert_eq!(unpinned(result(&report, "nvm-node")), ["v20.11.0"]);
    for i in &result(&report, "pyenv-version").items {
        let installed = i.item.toolchain.as_ref().unwrap().installed_at;
        let mtime = fs::symlink_metadata(&i.item.path).unwrap().mtime();
        assert_eq!(installed, Some(mtime));
        assert!(!i.preselected);
    }
}

#[test]
fn a_default_that_cannot_be_read_flags_none_of_its_managers_versions() {
    let root = fixture();
    let run = Run::new(&root);
    toolchain_tree(&run);
    let default = run.home.join(".pyenv/version");
    fs::rename(&default, run.home.join("dotfile")).unwrap();
    symlink(run.home.join("dotfile"), &default).unwrap();

    let report = run.report(WALK_REGISTRY);

    assert_eq!(unpinned(result(&report, "pyenv-version")), [""; 0]);
    assert_eq!(unpinned(result(&report, "nvm-node")), ["v20.11.0"]);
}

#[test]
fn a_rescan_flags_as_the_scan_did_with_its_pins_and_denied_paths() {
    let root = fixture();
    let run = Run::new(&root);
    toolchain_tree(&run);
    let mut last = run.report(WALK_REGISTRY);

    let category = rescan_of(&run, &last, "pyenv-version");
    assert_eq!(&category, result(&last, "pyenv-version"));
    assert_eq!(unpinned(&category), ["3.13.0"]);

    // A denied project may have pinned anything, on the rescan too.
    last.denied.push(DeniedPath {
        path: run.home.join("locked").display().to_string(),
        reason: DeniedReason::PermissionDenied,
        uid: None,
        mode: None,
    });
    assert_eq!(unpinned(&rescan_of(&run, &last, "pyenv-version")), [""; 0]);
}

#[test]
fn a_rescan_resolves_an_alias_against_another_managers_version() {
    let root = fixture();
    let run = Run::new(&root);
    toolchain_tree(&run);
    // `work` is a version only asdf has, so pyenv's versions are known unkept.
    let work = run.home.join(".asdf/installs/python/work/bin/python");
    write(&work, b"x");
    write(&run.home.join("proj/.python-version"), b"work\n");
    let mut last = run.report(WALK_REGISTRY);
    let pyenv = |last: &ScanReport| rescan_of(&run, last, "pyenv-version");

    assert_eq!(unpinned(&pyenv(&last)), ["3.12.1", "3.13.0"]);

    let asdf = last.categories.iter_mut().find(|c| c.id == "asdf-install");
    asdf.unwrap().items.clear();
    assert_eq!(unpinned(&pyenv(&last)), [""; 0]);
}

/// Only installed versions have a directory mtime recorded: the build output
/// detectors read the same map, and it would decide what is pre-selected.
#[test]
fn a_scan_records_no_child_directory_mtime_for_build_output() {
    let root = fixture();
    let run = Run::new(&root);
    write(&run.home.join("app/pom.xml"), b"<project/>");
    write(&run.home.join("app/target/classes/A.class"), b"x");

    let report = run.report(WALK_REGISTRY);

    let found = &result(&report, maven::TARGET.id).items;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].item.staleness, Staleness::Unknown);
}

/// The owner a Scan of `run` gives the Item at `path`, and checks that a
/// rescan of its Category gives the same Item.
fn owner_at(run: &Run, path: &Path) -> Option<ItemOwner> {
    let report = run.report(WALK_REGISTRY);
    let (category, item) = report
        .categories
        .iter()
        .flat_map(|c| c.items.iter().map(move |i| (c, i)))
        .find(|(_, i)| i.item.path == path)
        .unwrap_or_else(|| panic!("no Item at {}", path.display()));
    let rescanned = rescan_of(run, &report, category.id);
    assert!(rescanned.items.contains(item), "{rescanned:?}");
    item.item.owner.clone()
}

/// A cargo target directory at `path`.
fn cargo_target_at(path: &Path) {
    let tag = b"Signature: 8a477f597d28d172789f06886806bc55\n\
        # This file is a cache directory tag created by cargo.\n";
    write(&path.join("CACHEDIR.TAG"), tag);
}

#[test]
fn output_below_a_pkgbuilds_src_is_a_build_leftover() {
    let root = fixture();
    let run = Run::new(&root);
    let pkg = run.home.join("aur/foo");
    write(&pkg.join("PKGBUILD"), b"pkgname=foo\n");
    // Plain sources, and a source makepkg checked out as a repository.
    let plain = pkg.join("src/foo-1.0/crates/a/target");
    let cloned = pkg.join("src/foo-git/target");
    cargo_target_at(&plain);
    cargo_target_at(&cloned);
    fs::create_dir_all(pkg.join("src/foo-git/.git")).unwrap();
    // Beside `src/`, so not makepkg's.
    let beside = pkg.join("tools/target");
    cargo_target_at(&beside);

    for path in [&plain, &cloned] {
        let owner = owner_at(&run, path).expect("it has an owner");
        assert_eq!(owner.kind, OwnerKind::BuildLeftover);
        assert_eq!(owner.group.as_deref(), Some(pkg.as_path()));
    }
    assert_eq!(owner_at(&run, &beside), None);
}

#[test]
fn a_pkgbuild_in_a_repository_keeps_the_repository() {
    let root = fixture();
    let run = Run::new(&root);
    let repo = run.home.join("pkgs");
    fs::create_dir_all(repo.join(".git")).unwrap();
    write(&repo.join("foo/PKGBUILD"), b"pkgname=foo\n");
    let leftover = repo.join("foo/src/foo/target");
    let tools = repo.join("foo/tools/target");
    // A PKGBUILD beside the `.git` itself, as in an AUR clone.
    let aur = run.home.join("bar");
    fs::create_dir_all(aur.join(".git")).unwrap();
    write(&aur.join("PKGBUILD"), b"pkgname=bar\n");
    let in_aur = aur.join("src/bar/target");
    for target in [&leftover, &tools, &in_aur] {
        cargo_target_at(target);
    }

    let kind_and_group = |path: &Path| owner_at(&run, path).map(|o| (o.kind, o.group));
    assert_eq!(
        kind_and_group(&leftover),
        Some((OwnerKind::BuildLeftover, Some(repo.join("foo"))))
    );
    assert_eq!(
        kind_and_group(&tools),
        Some((OwnerKind::Repo, Some(repo.clone())))
    );
    assert_eq!(
        kind_and_group(&in_aur),
        Some((OwnerKind::BuildLeftover, Some(aur)))
    );
}

#[test]
fn only_a_regular_file_named_pkgbuild_marks_a_build_directory() {
    let root = fixture();
    let run = Run::new(&root);
    let linked = run.home.join("a");
    let dir = run.home.join("b");
    fs::create_dir_all(&linked).unwrap();
    symlink("elsewhere", linked.join("PKGBUILD")).unwrap();
    fs::create_dir_all(dir.join("PKGBUILD")).unwrap();
    for project in [linked, dir] {
        let target = project.join("src/x/target");
        cargo_target_at(&target);
        assert_eq!(owner_at(&run, &target), None);
    }
}

/// Leaks `argv` for a probe.
fn leak_argv(argv: &[&str]) -> &'static [&'static str] {
    let leaked: Vec<&'static str> = argv
        .iter()
        .map(|a| &*Box::leak(a.to_string().into_boxed_str()))
        .collect();
    Box::leak(leaked.into_boxed_slice())
}

/// A small-files Scan with `root/var/images` as the system's images directory
/// and `vol_list` in place of `virsh`.
fn libvirt_report(run: &Run, vol_list: &[&str]) -> ScanReport {
    let system_dir = run.root.join("var/images").display().to_string();
    let host = LibvirtHost {
        system_dir: Box::leak(system_dir.into_boxed_str()),
        vol_list: leak_argv(vol_list),
    };
    let outcome = scan_with(
        &run.input(WALK_REGISTRY),
        run.files,
        &host,
        &AtomicBool::new(false),
        &mut || 0,
        &mut |_| {},
    );
    match outcome.unwrap() {
        ScanOutcome::Completed { report } => *report,
        ScanOutcome::Cancelled => panic!("the Scan was cancelled"),
    }
}

/// A command that leaves `marker` behind when it runs.
fn marking(marker: &Path) -> [String; 2] {
    ["/usr/bin/touch".into(), marker.display().to_string()]
}

#[test]
fn session_images_of_any_size_are_listed_once_with_what_virsh_says_of_them() {
    let root = fixture();
    let run = small_files_run(&root);
    let images = libvirt::session_dir(&run.home);
    let (volume, big, tiny) = (
        images.join("arch.qcow2"),
        images.join("big.img"),
        images.join("tiny.raw"),
    );
    write(&volume, &noise(192 * 1024, 90));
    write(&big, &noise(96 * 1024, 91));
    write(&tiny, &noise(4096, 92));
    settle(&[volume.clone(), big.clone(), tiny.clone()]);
    symlink(&volume, images.join("link.qcow2")).unwrap();
    let row = format!(" arch.qcow2   {}\n", volume.display());

    let report = libvirt_report(&run, &["/usr/bin/printf", "%s", &row]);

    let session = result(&report, libvirt::SESSION_ID);
    assert_eq!(session.error, None);
    assert_eq!(
        paths_in(&report, libvirt::SESSION_ID),
        [volume.as_path(), &big, &tiny]
    );
    let as_file: Vec<bool> = session
        .items
        .iter()
        .map(|i| matches!(i.item.clean, CleanMethod::RemoveTree { .. }))
        .collect();
    assert_eq!(as_file, [false, true, true]);
    assert!(session
        .items
        .iter()
        .all(|i| !i.preselected && i.item.unavailable.is_none()));
    assert_eq!(session.items[0].item.size_bytes, disk(&volume));
    // Each file is one Item in the whole report.
    assert_eq!(items(&report).len(), 3);
    assert_eq!(report.unclaimed_bytes + item_bytes(&report), du(&root));
}

#[test]
fn a_failed_volume_listing_leaves_the_images_unavailable_and_the_scan_whole() {
    let root = fixture();
    let run = small_files_run(&root);
    write(
        &libvirt::session_dir(&run.home).join("a.qcow2"),
        &noise(192 * 1024, 93),
    );
    let other = run.home.join("videos/big.bin");
    write(&other, &noise(96 * 1024, 94));
    settle(std::slice::from_ref(&other));

    let report = libvirt_report(&run, &["/usr/bin/false"]);

    let session = result(&report, libvirt::SESSION_ID);
    assert!(session.error.is_some());
    assert_eq!(session.items.len(), 1);
    assert!(session.items[0].item.unavailable.is_some());
    assert_eq!(paths_in(&report, large_file::ID), [other.as_path()]);
    assert_eq!(items(&report).len(), 2);

    // Not installed is no failure: there is no libvirt client to tell.
    let report = libvirt_report(&run, &["/nonexistent/virsh"]);
    let session = result(&report, libvirt::SESSION_ID);
    assert_eq!(session.error, None);
    assert_eq!(session.items[0].item.unavailable, None);
}

#[test]
fn virsh_runs_only_when_the_session_directory_holds_a_file_to_ask_about() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let images = libvirt::session_dir(&run.home);
    fs::create_dir_all(images.join("sub")).unwrap();
    write(&root.join("var/images/sys.qcow2"), &noise(4096, 95));
    let marker = fixture().join("ran");
    let argv = marking(&marker);
    let argv = [argv[0].as_str(), &argv[1]];

    libvirt_report(&run, &argv);
    assert!(!marker.exists(), "an empty directory was asked about");

    write(&images.join("a.qcow2"), &noise(4096, 96));
    run.settings.excluded_paths = vec![images.join("a.qcow2")];
    let report = libvirt_report(&run, &argv);
    assert_eq!(result(&report, libvirt::SESSION_ID).items, []);
    run.settings.excluded_paths = vec![images];
    let report = libvirt_report(&run, &argv);
    assert_eq!(result(&report, libvirt::SESSION_ID).items, []);
    run.settings.excluded_paths = Vec::new();
    run.settings.disabled_detectors = disabling(&[libvirt::SESSION_ID]);
    libvirt_report(&run, &argv);
    assert!(
        !marker.exists(),
        "an excluded or disabled one was asked about"
    );

    run.settings.disabled_detectors = Vec::new();
    libvirt_report(&run, &argv);
    assert!(marker.exists(), "the listing did not run");
}

#[test]
fn a_disabled_libvirt_pass_hands_its_files_to_no_other_category() {
    let root = fixture();
    let mut run = small_files_run(&root);
    let session = libvirt::session_dir(&run.home);
    let system = root.join("var/images");
    for dir in [&session, &system] {
        write(&dir.join("a.qcow2"), &noise(192 * 1024, 97));
        write(&dir.join("b.raw"), &noise(96 * 1024, 98));
        write(&dir.join("sub/c.raw"), &noise(96 * 1024, 99));
    }
    run.settings.disabled_detectors = disabling(&[libvirt::SESSION_ID, libvirt::SYSTEM_ID]);

    let report = libvirt_report(&run, &["/usr/bin/false"]);

    assert!(!ids(&report).iter().any(|id| id.starts_with("libvirt")));
    assert_eq!(items(&report).len(), 0, "{:?}", items(&report));
    assert_eq!(report.unclaimed_bytes, du(&root));
}

#[test]
fn a_system_image_another_user_owns_is_listed_and_never_available() {
    let root = fixture();
    let image = root.join("var/images/small.qcow2");
    write(&image, &noise(4096, 100));
    // A home another user owns, so the image is not the user's own.
    let run = Run {
        home: PathBuf::from("/"),
        ..small_files_run(&root)
    };

    let report = libvirt_report(&run, &["/usr/bin/false"]);

    let system = result(&report, libvirt::SYSTEM_ID);
    assert_eq!(paths_in(&report, libvirt::SYSTEM_ID), [image.as_path()]);
    assert!(system.items[0].item.unavailable.is_some());
    assert_eq!(system.error, None);
    assert_eq!(system.denied, Some(DeniedReason::PermissionDenied));
}

#[test]
fn an_unreadable_system_images_directory_is_a_denial_not_an_error() {
    let root = fixture();
    let run = small_files_run(&root);
    let dir = root.join("var/images");
    locked_dir(&dir);
    if fs::read_dir(&dir).is_ok() {
        return; // Running as root.
    }

    let report = libvirt_report(&run, &["/usr/bin/false"]);

    let system = result(&report, libvirt::SYSTEM_ID);
    assert_eq!(system.denied, Some(DeniedReason::PermissionDenied));
    assert_eq!((system.error.as_ref(), system.items.len()), (None, 0));
    let session = result(&report, libvirt::SESSION_ID);
    assert_eq!((session.error.as_ref(), session.denied), (None, None));
}

#[test]
fn a_scan_lists_podmans_reclaimable_kinds_from_its_probe() {
    let root = fixture();
    let run = Run::new(&root);
    let storage = run.home.join(".local/share/containers/storage");
    write(&storage.join("overlay/x"), &noise(4096, 101));
    let Signature::Probe { read, claims, .. } = podman::DETECTOR.signature else {
        panic!("podman is a Probe");
    };
    let rows = "Images\t2\t0\t2GB\t1GB (50%)\n\
        Containers\t0\t0\t0B\t0B (0%)\n\
        Local Volumes\t0\t0\t0B\t0B (0%)\n";
    let registry: &'static [Detector] = Box::leak(Box::new([Detector {
        signature: Signature::Probe {
            argv: leak_argv(&["/usr/bin/printf", "%s", rows]),
            claims,
            read,
        },
        ..podman::DETECTOR
    }]));

    let report = run.report(registry);

    let found = result(&report, podman::DETECTOR.id);
    assert_eq!(found.error, None);
    let labels: Vec<&str> = found.items.iter().map(|i| i.item.label).collect();
    assert_eq!(labels, ["Unused images", "Dangling images and build cache"]);
}

/// Runs git in `dir`, away from the user's config, and fails on an error.
fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("/usr/bin/git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

/// `root/home/app`, a repository ignoring `target/` and `.env`.
fn agent_repo(root: &Path) -> PathBuf {
    let app = root.join("home/app");
    write(&app.join("Cargo.toml"), b"[package]");
    write(&app.join(".gitignore"), b"target/\n.env\n.claude/\n");
    git(&app, &["init", "-q", "-b", "main"]);
    git(&app, &["add", "."]);
    git(&app, &["commit", "-q", "-m", "init"]);
    app
}

fn agent_worktree(app: &Path, name: &str) -> PathBuf {
    let path = app.join(".claude/worktrees").join(name);
    let at = path.display().to_string();
    git(app, &["worktree", "add", "-q", "-b", name, &at]);
    path
}

fn worktree_items(report: &ScanReport) -> Vec<&ScanItem> {
    items(report)
        .into_iter()
        .filter(|i| i.item.detector == agent_worktree::ID)
        .collect()
}

#[test]
fn a_scan_lists_agent_worktrees_beside_the_build_output_inside_them() {
    let root = fixture();
    let app = agent_repo(&root);
    let clean = agent_worktree(&app, "clean");
    let target = clean.join("target");
    write(
        &target.join("CACHEDIR.TAG"),
        b"Signature: 8a477f597d28d172789f06886806bc55\n# created by cargo\n",
    );
    write(&target.join("debug/app"), &noise(256 * 1024, 3));
    write(&clean.join(".env"), b"KEY=1");
    let dirty = agent_worktree(&app, "dirty");
    write(&dirty.join("new.txt"), b"x");
    let mine = root.join("home/mine");
    git(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &mine.display().to_string(),
        ],
    );
    settle(&[target.join("debug/app")]);

    let run = Run::new(&root);
    let report = run.report(REGISTRY);
    let found = worktree_items(&report);
    let paths: BTreeSet<&Path> = found.iter().map(|i| i.item.path.as_path()).collect();
    assert_eq!(paths, BTreeSet::from([clean.as_path(), dirty.as_path()]));

    let item = found.iter().find(|i| i.item.path == clean).unwrap();
    assert!(!item.preselected);
    assert_eq!(item.item.unavailable, None);
    assert_eq!(item.item.size_bytes, du(&clean));
    let shown = item.item.agent_worktree.as_ref().unwrap();
    assert_eq!(shown.branch.as_deref(), Some("clean"));
    assert_eq!(shown.ignored, [".env"]);
    let blocked = found.iter().find(|i| i.item.path == dirty).unwrap();
    assert_eq!(blocked.item.unavailable, Some(agent_worktree::DIRTY));

    // The build output inside is still an Item of its own.
    assert!(items(&report).iter().any(|i| i.item.path == target));

    let mut off = Run::new(&root);
    off.settings.disabled_detectors = vec![agent_worktree::ID.to_owned()];
    assert!(worktree_items(&off.report(REGISTRY)).is_empty());
}

#[test]
fn a_worktree_whose_commits_only_its_detached_head_holds_is_blocked() {
    let root = fixture();
    let app = agent_repo(&root);
    let path = agent_worktree(&app, "loose");
    git(&path, &["checkout", "-q", "--detach"]);
    let run = Run::new(&root);
    let reason = |report: &ScanReport| worktree_items(report)[0].item.unavailable;
    // A branch still holds the commit.
    assert_eq!(reason(&run.report(REGISTRY)), None);
    git(&path, &["commit", "-q", "--allow-empty", "-m", "only here"]);
    assert_eq!(
        reason(&run.report(REGISTRY)),
        Some(agent_worktree::UNREFERENCED)
    );
}

#[test]
fn a_removal_is_checked_again_and_keeps_the_branch() {
    let root = fixture();
    let app = agent_repo(&root);
    let path = agent_worktree(&app, "done");
    let run = Run::new(&root);
    let report = run.report(REGISTRY);
    let item = &worktree_items(&report)[0].item;
    let reviewed = item.agent_worktree.clone().unwrap();
    let check = || worktrees::preflight(&path, &reviewed);
    let blocked = |result| matches!(result, PreflightResult::WorktreeBlocked { .. });
    assert_eq!(check(), PreflightResult::Ok);

    // An ignored file nobody was shown, then an untracked one git is
    // configured not to mention.
    write(&path.join(".env"), b"KEY=1");
    assert!(blocked(check()));
    fs::remove_file(path.join(".env")).unwrap();
    git(&app, &["config", "status.showUntrackedFiles", "no"]);
    write(&path.join("new.txt"), b"x");
    assert!(blocked(check()));
    fs::remove_file(path.join("new.txt")).unwrap();
    assert_eq!(check(), PreflightResult::Ok);

    // The exact command the Step shows and runs.
    let argv = &item.clean.commands()[0];
    assert_eq!(argv[0], "git");
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    git(&app, &args);
    assert!(!path.exists());
    git(&app, &["rev-parse", "--verify", "-q", "refs/heads/done"]);
}
