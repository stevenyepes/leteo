//! Assembling what a Scan found into its [`ScanReport`].
//!
//! The scan engine in `src-tauri` walks, sizes and probes; everything after
//! that is pure and lives here: which paths a rescan starts from
//! ([`known_roots`]), pre-selection, sorting and totals per Category
//! ([`category_result`]), the report itself ([`report`]) with its toolchain
//! flag pass ([`toolchains::flag_unpinned`]), and swapping one
//! Category's fresh result into it ([`replace_category`]).
//!
//! It lives in `detectors` rather than `domain` because it reads the registry.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use super::{
    agent_worktree, cache_remainder, detector_in, expand_home, large_file, libvirt, python_pycache,
    resolved_tool_path, steam, toolchains, vm_image, Detector, ProbeReading, Signature,
};
use crate::domain::{
    preselected, protecting_entry, Category, CategoryResult, CleanMethod, DeniedPath, DeniedReason,
    HostContext, Item, PinIndex, ScanItem, ScanReport, Settings, ToolchainDefaults, Volume,
};

/// The paths a detector can only ever claim, for a rescan to start from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownRoots {
    /// Paths to check as they are.
    pub exact: Vec<PathBuf>,
    /// Paths holding a `*` component, which the engine expands one level by
    /// listing the directory above it.
    pub patterns: Vec<PathBuf>,
}

/// The paths `d` can claim wherever they are on disk, with a leading `~`
/// expanded to `home`.
///
/// A [`KnownPath`](Signature::KnownPath), a
/// [`ToolPath`](Signature::ToolPath)'s path as `host` resolves it, and each
/// [`PathPattern`](Signature::PathPattern) pattern with no `*` component, go
/// to [`exact`](KnownRoots::exact); a pattern with a `*` component goes to
/// [`patterns`](KnownRoots::patterns), in the order the detector lists them,
/// as does a [`ToolPathChild`](Signature::ToolPathChild)'s resolved path
/// followed by `*`, and a
/// [`SteamLibraryChild`](Signature::SteamLibraryChild)'s
/// `<library>/steamapps/<dir>/*` for each Steam library root.
/// [`MarkerBeside`](Signature::MarkerBeside),
/// [`DirNamed`](Signature::DirNamed),
/// [`HoldsFile`](Signature::HoldsFile) and
/// [`NamedTag`](Signature::NamedTag) can claim a directory anywhere,
/// [`CacheDirTag`](Signature::CacheDirTag) anywhere under home, and
/// [`ConfiguredTargetDir`](Signature::ConfiguredTargetDir) claims paths only
/// the [`HostContext`] knows, so they give no roots. A
/// [`Probe`](Signature::Probe) gives the path it
/// [`claims`](Signature::Probe::claims) to `exact`, and nothing if it claims
/// none.
pub fn known_roots(d: &Detector, home: &Path, host: &HostContext) -> KnownRoots {
    let mut roots = KnownRoots::default();
    match &d.signature {
        Signature::KnownPath { path } => roots.exact.push(expand_home(path, home)),
        Signature::ToolPath { key, default } => roots
            .exact
            .push(resolved_tool_path(key, default, home, host)),
        Signature::ToolPathChild { key, default, .. } => roots
            .patterns
            .push(resolved_tool_path(key, default, home, host).join("*")),
        Signature::PathPattern { patterns } => {
            for pattern in patterns.iter().map(|p| expand_home(p, home)) {
                let wild = pattern
                    .components()
                    .any(|c| c == Component::Normal("*".as_ref()));
                if wild {
                    roots.patterns.push(pattern);
                } else {
                    roots.exact.push(pattern);
                }
            }
        }
        Signature::Probe { claims, .. } => roots.exact.extend(claims.map(|p| expand_home(p, home))),
        Signature::SteamLibraryChild { dir } => roots.patterns.extend(
            steam::library_roots(home, host)
                .into_iter()
                .map(|root| root.join("steamapps").join(dir).join("*")),
        ),
        Signature::MarkerBeside { .. }
        | Signature::DirNamed { .. }
        | Signature::HoldsFile { .. }
        | Signature::CacheDirTag
        | Signature::NamedTag { .. }
        | Signature::ConfiguredTargetDir => {}
    }
    roots
}

/// Whether the engine runs `d`'s probe, given the Items the walk claimed for
/// it (D105).
///
/// A [`Probe`](Signature::Probe) that claims nothing runs on every Scan and
/// rescan. One that [`claims`](Signature::Probe::claims) a path runs only when
/// `walked` is non-empty: the walk never leaves its Volume, so an Item there
/// means the claimed path is on the Volume being scanned. Any other signature
/// has no probe to run.
///
/// This keys on the walk having claimed any Item for `d`, which equals "it
/// claimed the `claims` path" only because a Probe claims through `claims` and
/// nothing else. A Probe that ever claims by another rule must revisit this.
pub fn probe_runs(d: &Detector, walked: &[(Item, bool)]) -> bool {
    match d.signature {
        Signature::Probe { claims, .. } => claims.is_none() || !walked.is_empty(),
        Signature::KnownPath { .. }
        | Signature::PathPattern { .. }
        | Signature::ToolPath { .. }
        | Signature::ToolPathChild { .. }
        | Signature::MarkerBeside { .. }
        | Signature::DirNamed { .. }
        | Signature::HoldsFile { .. }
        | Signature::CacheDirTag
        | Signature::NamedTag { .. }
        | Signature::ConfiguredTargetDir
        | Signature::SteamLibraryChild { .. } => false,
    }
}

/// What the engine found for one detector, before it is assembled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    /// Each Item, with whether its size is complete: false when something
    /// inside it could not be read.
    pub items: Vec<(Item, bool)>,
    /// What its probe measured, if it is one.
    pub readings: Vec<ProbeReading>,
    /// Why its probe failed, if it did.
    pub error: Option<String>,
    /// Why its probe could not look, when the reason is one the user can act
    /// on, such as a root-only socket. Not an error: the Scan and the Category
    /// still complete.
    pub denied: Option<DeniedReason>,
}

/// One Category's result from what the engine found for it.
///
/// For `python-pycache`, each repository's Items are first folded into one by
/// [`python_pycache::aggregate`]. This is the only place the fold runs, so a
/// Scan and a Category rescan both fold, and always after
/// [`cache_remainder::remainder`] has read the unfolded Items.
///
/// Each Item is marked protected when it is, is under, or holds one of
/// `settings.protected_paths`; a `python-pycache` Item is judged by each path
/// it removes, as [`cache_remainder::occupied`] lists them, rather than by its
/// repository-root `path`. A protected Item is never pre-selected. Any other
/// is pre-selected or not by [`preselected`] as of `now`, in Unix seconds.
/// Items are sorted largest first, then by path. The total is the sum of the
/// Items and the readings, saturating.
pub fn category_result(
    id: &'static str,
    category: Category,
    label: &'static str,
    found: Findings,
    now: i64,
    settings: &Settings,
) -> CategoryResult {
    let found_items = if id == python_pycache::DETECTOR.id {
        python_pycache::aggregate(found.items)
    } else {
        found.items
    };
    let mut items: Vec<ScanItem> = found_items
        .into_iter()
        .map(|(item, size_complete)| {
            let protected = if item.detector == python_pycache::DETECTOR.id {
                cache_remainder::occupied(&item)
                    .into_iter()
                    .any(|path| protecting_entry(path, &settings.protected_paths).is_some())
            } else {
                protecting_entry(&item.path, &settings.protected_paths).is_some()
            };
            ScanItem {
                preselected: !protected
                    && item.unavailable.is_none()
                    && preselected(&item, now, settings),
                protected,
                command: item.clean.display(),
                item,
                size_complete,
                read_only_dirs: false,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        b.item
            .size_bytes
            .cmp(&a.item.size_bytes)
            .then_with(|| a.item.path.cmp(&b.item.path))
    });
    let total_bytes = items
        .iter()
        .map(|i| i.item.size_bytes)
        .chain(found.readings.iter().map(|r| r.size_bytes))
        .fold(0, u64::saturating_add);
    CategoryResult {
        id,
        category,
        label,
        items,
        readings: found.readings,
        total_bytes,
        error: found.error,
        denied: found.denied,
    }
}

/// Marks each of `items` whose clean method a read-only folder can stop
/// partway and that removes a path in `read_only`: the paths a walk found
/// holding, at or below them, a non-empty folder whose owner-write bit is
/// off. A grouped Item is judged by each path it removes, as
/// [`cache_remainder::occupied`] lists them, so the "Other cache entries"
/// Item is marked when any entry it groups is.
///
/// Only [`CleanMethod::RemoveTree`] and a [`CleanMethod::ToolCommand`] that
/// runs `rm` or `git worktree remove` are marked: another tool, such as
/// `podman image prune`, removes through its engine, which a folder's mode bits do not stop. [`CleanMethod::RemoveReadOnlyTree`] makes the tree writable first,
/// a [`CleanMethod::ToolCommandAt`] tool such as `go clean -modcache` does the
/// same, a [`CleanMethod::Privileged`] op runs as root, which mode bits do not
/// stop, and [`CleanMethod::InSteam`] runs nothing. The mark is a warning: it
/// changes neither the clean method nor pre-selection.
pub fn mark_read_only(items: &mut [ScanItem], read_only: &BTreeSet<PathBuf>) {
    if read_only.is_empty() {
        return;
    }
    for scan_item in items {
        let stoppable = match &scan_item.item.clean {
            CleanMethod::RemoveTree { .. } => true,
            CleanMethod::ToolCommand { argv } => argv
                .first()
                .and_then(|program| Path::new(program).file_name())
                .is_some_and(|name| name == OsStr::new("rm") || name == OsStr::new("git")),
            _ => false,
        };
        if stoppable
            && cache_remainder::occupied(&scan_item.item)
                .into_iter()
                .any(|path| read_only.contains(path))
        {
            scan_item.read_only_dirs = true;
        }
    }
}

/// Everything a completed Scan found, for [`report`] to assemble.
#[derive(Debug)]
pub struct ReportInput<'a> {
    /// The Volume that was scanned.
    pub volume: Volume,
    /// The detectors the Scan ran, in the order their results are listed.
    pub registry: &'static [Detector],
    /// What each detector found, by its id. A detector with no entry found
    /// nothing; an id not in `registry` is ignored.
    pub found: BTreeMap<&'static str, Findings>,
    /// The `~/.cache` remainder's Items, with whether each size is complete.
    pub cache_items: Vec<(Item, bool)>,
    /// The [`vm_image`] post-pass's Items. Each is one file, so its size is
    /// complete.
    pub vm_image_items: Vec<Item>,
    /// The [`large_file`] post-pass's Items. Each is one file, so its size is
    /// complete.
    pub large_file_items: Vec<Item>,
    /// What the [`libvirt::session`] post-pass found.
    pub libvirt_session: Findings,
    /// What the [`libvirt::system`] post-pass found.
    pub libvirt_system: Findings,
    /// The [`agent_worktree`] pass's Items, with whether each size is
    /// complete. Each is sized whole, so it holds other Items' bytes too.
    pub agent_worktrees: Vec<(Item, bool)>,
    /// The paths the walk could not read, in any order.
    pub denied: Vec<DeniedPath>,
    /// The on-disk bytes the walk counted.
    pub counted_bytes: u64,
    /// How long the Scan took, in milliseconds.
    pub duration_ms: u64,
    /// The time pre-selection is judged at, in Unix seconds.
    pub now: i64,
    /// The settings pre-selection follows.
    pub settings: &'a Settings,
    /// The pin index the walk built, moved into the report unchanged.
    pub pins: PinIndex,
    /// Each version manager's global default, for the toolchain flag pass.
    pub toolchain_defaults: ToolchainDefaults,
    /// The user's home directory, which tells which `denied` paths hid pins.
    pub home: &'a Path,
}

/// The report of a completed Scan.
///
/// It lists one [`CategoryResult`] per registry detector, in registry order,
/// even one that found nothing, so every Category the Scan looked for is
/// shown. The `cache-remainder` result follows them, then the file
/// post-passes, `vm-image`, `large-file`, `libvirt-session` and
/// `libvirt-system`, then `agent-worktree`, each listed even when it found nothing. A detector the settings disable, `cache-remainder` and the
/// post-passes included, has no result, and what was found for it is dropped.
/// `denied` is sorted by path.
/// `unclaimedBytes` follows S9: the bytes counted minus the size of every
/// listed Item a walk detector claimed, `cache-remainder` and post-pass Items
/// included, saturating at zero (D79). Probe readings are not subtracted: a probe measures space the walk
/// may not have counted (S5). That rule of D79 extends to every Item of a
/// [`Probe`](Signature::Probe) detector, for the same reason.
///
/// Before any Category is assembled, [`toolchains::flag_unpinned`] sets
/// `unpinned` on every toolchain Item from `pins`, `toolchain_defaults`,
/// `denied` and `home`. It runs once over the Items of every detector, so an
/// alias pin resolves against the versions any manager installed.
pub fn report(input: ReportInput<'_>) -> ScanReport {
    let ReportInput {
        volume,
        registry,
        mut found,
        cache_items,
        vm_image_items,
        large_file_items,
        libvirt_session,
        libvirt_system,
        agent_worktrees,
        mut denied,
        counted_bytes,
        duration_ms,
        now,
        settings,
        pins,
        toolchain_defaults,
        home,
    } = input;
    flag_toolchains(&mut found, &pins, &toolchain_defaults, &denied, home);
    let mut categories: Vec<CategoryResult> = registry
        .iter()
        .filter(|d| settings.detector_enabled(d.id))
        .map(|d| {
            let findings = found.remove(d.id).unwrap_or_default();
            category_result(d.id, d.category, d.label, findings, now, settings)
        })
        .collect();
    if settings.detector_enabled(cache_remainder::ID) {
        let remainder = Findings {
            items: cache_items,
            ..Findings::default()
        };
        categories.push(category_result(
            cache_remainder::ID,
            cache_remainder::CATEGORY,
            cache_remainder::LABEL,
            remainder,
            now,
            settings,
        ));
    }
    let files = |items: Vec<Item>| Findings {
        items: items.into_iter().map(|item| (item, true)).collect(),
        ..Findings::default()
    };
    let passes = [
        (
            vm_image::ID,
            vm_image::CATEGORY,
            vm_image::LABEL,
            files(vm_image_items),
        ),
        (
            large_file::ID,
            large_file::CATEGORY,
            large_file::LABEL,
            files(large_file_items),
        ),
        (
            libvirt::SESSION_ID,
            libvirt::CATEGORY,
            libvirt::SESSION_LABEL,
            libvirt_session,
        ),
        (
            libvirt::SYSTEM_ID,
            libvirt::CATEGORY,
            libvirt::SYSTEM_LABEL,
            libvirt_system,
        ),
        (
            agent_worktree::ID,
            agent_worktree::CATEGORY,
            agent_worktree::LABEL,
            Findings {
                items: agent_worktrees,
                ..Findings::default()
            },
        ),
    ];
    for (id, category, label, pass) in passes {
        if settings.detector_enabled(id) {
            categories.push(category_result(id, category, label, pass, now, settings));
        }
    }
    denied.sort_by(|a, b| a.path.cmp(&b.path));
    ScanReport {
        volume,
        unclaimed_bytes: unclaimed(counted_bytes, registry, &categories),
        categories,
        denied,
        duration_ms,
        scanned_at: now,
        snapper_configured: false,
        pins,
    }
}

/// Runs [`toolchains::flag_unpinned`] once over the Items of every detector in
/// `found`, leaving each where it was.
fn flag_toolchains(
    found: &mut BTreeMap<&'static str, Findings>,
    pins: &PinIndex,
    defaults: &ToolchainDefaults,
    denied: &[DeniedPath],
    home: &Path,
) {
    let lens: Vec<usize> = found.values().map(|f| f.items.len()).collect();
    let (mut items, complete): (Vec<Item>, Vec<bool>) = found
        .values_mut()
        .flat_map(|f| std::mem::take(&mut f.items))
        .unzip();
    toolchains::flag_unpinned(&mut items, pins, defaults, denied, home);
    let mut flagged = items.into_iter().zip(complete);
    for (findings, len) in found.values_mut().zip(lens) {
        findings.items = flagged.by_ref().take(len).collect();
    }
}

/// Runs [`toolchains::flag_unpinned`] over the Items a rescan of the Category
/// `id` `found`, as [`report`] does over a whole Scan's, so a rescan neither
/// loses the flag nor sets it on less than the Scan knew.
///
/// The pins, the denied paths and the versions every other Category lists come
/// from `last`, the report the rescan builds on: an alias pin may name a
/// version another manager installed. Only `found` is changed. `defaults` is
/// read for the rescan, not taken from the Scan.
pub fn flag_rescanned(
    found: &mut Findings,
    id: &str,
    last: &ScanReport,
    defaults: &ToolchainDefaults,
    home: &Path,
) {
    let (mut items, complete): (Vec<Item>, Vec<bool>) =
        std::mem::take(&mut found.items).into_iter().unzip();
    items.extend(
        last.categories
            .iter()
            .filter(|c| c.id != id)
            .flat_map(|c| &c.items)
            .filter(|i| i.item.toolchain.is_some())
            .map(|i| i.item.clone()),
    );
    toolchains::flag_unpinned(&mut items, &last.pins, defaults, &last.denied, home);
    // The zip ends with `complete`, so the other Categories' Items are dropped.
    found.items = items.into_iter().zip(complete).collect();
}

/// Swaps `result` in for the report's [`CategoryResult`] with the same id,
/// after a rescan of that Category, and returns whether one was found. When
/// none is, the report is left unchanged.
///
/// `unclaimedBytes` is left as the Scan's walk measured it (D82). A rescan
/// walks only the Category's roots, so it never re-measures unclaimed space:
/// an Item that grew did not take bytes from it, and an Item a Run removed
/// does not give its bytes back to it, since they are no longer on disk.
/// `pins` is left as the Scan's walk built it.
pub fn replace_category(report: &mut ScanReport, result: CategoryResult) -> bool {
    let Some(slot) = report.categories.iter_mut().find(|c| c.id == result.id) else {
        return false;
    };
    *slot = result;
    true
}

/// `counted_bytes` minus the size of every Item in `categories`, saturating
/// at zero (S9), except the Items of a `registry` detector whose signature is
/// a [`Probe`](Signature::Probe): like its readings (D79), they are space the
/// walk may not have counted. A Category outside `registry`, such as
/// `cache-remainder` or a file post-pass, holds files the walk
/// counted, so its Items are subtracted (D79).
///
/// An agent worktree is sized whole although the Items inside it are listed
/// too, so only its bytes outside them are subtracted, and nothing for one
/// inside another (D315).
fn unclaimed(
    counted_bytes: u64,
    registry: &'static [Detector],
    categories: &[CategoryResult],
) -> u64 {
    let (worktrees, others): (Vec<&Item>, Vec<&Item>) = categories
        .iter()
        .filter(|c| {
            !detector_in(registry, c.id)
                .is_some_and(|d| matches!(d.signature, Signature::Probe { .. }))
        })
        .flat_map(|c| &c.items)
        .map(|i| &i.item)
        .partition(|item| item.agent_worktree.is_some());
    let sum = |items: &mut dyn Iterator<Item = &&Item>| {
        items.fold(0, |sum: u64, item| sum.saturating_add(item.size_bytes))
    };
    let outside_others = worktrees
        .iter()
        .filter(|w| {
            !worktrees
                .iter()
                .any(|o| o.path != w.path && w.path.starts_with(&o.path))
        })
        .map(|w| {
            let inside = sum(&mut others.iter().filter(|i| i.path.starts_with(&w.path)));
            w.size_bytes.saturating_sub(inside)
        })
        .fold(0, u64::saturating_add);
    counted_bytes
        .saturating_sub(sum(&mut others.iter()))
        .saturating_sub(outside_others)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::{never_orphaned, remove_tree, ProbeRun, StalenessSignal, REGISTRY};
    use crate::domain::{
        CleanMethod, HostContext, Pin, PrivilegedOp, ProjectGroup, Safety, Staleness, Toolchain,
        ToolchainManager, VolumeMount, PNPM_STORE,
    };

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn no_findings(_: ProbeRun<'_>, _: Vec<(Item, bool)>, _: &HostContext) -> Findings {
        Findings::default()
    }

    const fn detector(id: &'static str, signature: Signature) -> Detector {
        Detector {
            id,
            label: "Test",
            signature,
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            staleness: StalenessSignal::Unknown,
            files_of_interest: &[],
            files_to_read: &[],
            recurrence_tip: None,
            clean: remove_tree,
            orphaned: never_orphaned,
            note: None,
        }
    }

    static TEST_REGISTRY: &[Detector] = &[
        detector(
            "known",
            Signature::KnownPath {
                path: "~/.cache/known",
            },
        ),
        detector("tagged", Signature::CacheDirTag),
        detector(
            "probe",
            Signature::Probe {
                argv: &["true"],
                claims: None,
                read: no_findings,
            },
        ),
    ];

    fn item(path: &str, size_bytes: u64, safety: Safety, staleness: Staleness) -> Item {
        Item {
            path: PathBuf::from(path),
            category: Category::BuildArtifacts,
            safety,
            clean: CleanMethod::RemoveTree {
                path: PathBuf::from(path),
            },
            size_bytes,
            staleness,
            orphaned: false,
            project: None,
            detector: "known",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        }
    }

    fn sized(path: &str, size_bytes: u64) -> (Item, bool) {
        let item = item(path, size_bytes, Safety::Regenerates, Staleness::Unknown);
        (item, true)
    }

    fn reading(size_bytes: u64) -> ProbeReading {
        ProbeReading {
            label: "Images".into(),
            size_bytes,
        }
    }

    fn volume() -> Volume {
        Volume {
            uuid: "u".into(),
            fs_type: "ext4".into(),
            encrypted: false,
            size_bytes: 1000,
            used_bytes: 500,
            avail_bytes: 500,
            mounts: vec![VolumeMount {
                target: "/".into(),
                fsroot: "/".into(),
                subvolume: None,
                options: vec!["rw".into()],
            }],
            contains_home: true,
        }
    }

    fn denied(path: &str) -> DeniedPath {
        DeniedPath {
            path: path.into(),
            reason: DeniedReason::PermissionDenied,
            uid: Some(0),
            mode: Some(0o700),
        }
    }

    fn input(settings: &Settings) -> ReportInput<'_> {
        ReportInput {
            volume: volume(),
            registry: TEST_REGISTRY,
            found: BTreeMap::new(),
            cache_items: Vec::new(),
            vm_image_items: Vec::new(),
            large_file_items: Vec::new(),
            libvirt_session: Findings::default(),
            libvirt_system: Findings::default(),
            agent_worktrees: Vec::new(),
            denied: Vec::new(),
            counted_bytes: 0,
            duration_ms: 7,
            now: NOW,
            settings,
            pins: PinIndex::default(),
            toolchain_defaults: ToolchainDefaults::default(),
            home: Path::new("/home/u"),
        }
    }

    fn ids(report: &ScanReport) -> Vec<&'static str> {
        report.categories.iter().map(|c| c.id).collect()
    }

    fn found(items: Vec<(Item, bool)>) -> Findings {
        Findings {
            items,
            ..Findings::default()
        }
    }

    fn result(id: &'static str, found: Findings) -> CategoryResult {
        category_result(
            id,
            Category::BuildArtifacts,
            "Test",
            found,
            NOW,
            &Settings::default(),
        )
    }

    #[test]
    fn every_registry_detector_appears_once_in_order_then_the_remainder() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.found.insert("tagged", found(vec![sized("/a", 1)]));
        let report = report(input);
        assert_eq!(
            ids(&report),
            [
                "known",
                "tagged",
                "probe",
                "cache-remainder",
                "vm-image",
                "large-file",
                "libvirt-session",
                "libvirt-system",
                "agent-worktree"
            ]
        );
        let known = &report.categories[0];
        assert!(known.items.is_empty());
        assert_eq!(known.total_bytes, 0);
        assert_eq!(known.label, "Test");
        let last = &report.categories[3];
        assert_eq!(last.label, cache_remainder::LABEL);
        assert_eq!(last.category, cache_remainder::CATEGORY);
    }

    #[test]
    fn the_real_registry_is_listed_in_its_own_order() {
        let settings = Settings::default();
        let report = report(ReportInput {
            registry: REGISTRY,
            ..input(&settings)
        });
        let mut want: Vec<&str> = REGISTRY.iter().map(|d| d.id).collect();
        want.extend([cache_remainder::ID, vm_image::ID, large_file::ID]);
        want.extend([libvirt::SESSION_ID, libvirt::SYSTEM_ID, agent_worktree::ID]);
        assert_eq!(ids(&report), want);
    }

    #[test]
    fn an_id_outside_the_registry_is_ignored() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.found.insert("nope", found(vec![sized("/a", 1)]));
        let report = report(input);
        assert_eq!(
            ids(&report),
            [
                "known",
                "tagged",
                "probe",
                "cache-remainder",
                "vm-image",
                "large-file",
                "libvirt-session",
                "libvirt-system",
                "agent-worktree"
            ]
        );
        assert!(report.categories.iter().all(|c| c.items.is_empty()));
    }

    #[test]
    fn total_bytes_includes_readings() {
        let probe = Findings {
            items: vec![sized("/a", 10)],
            readings: vec![reading(100), reading(1000)],
            error: None,
            denied: None,
        };
        assert_eq!(result("probe", probe).total_bytes, 1110);
    }

    #[test]
    fn total_bytes_saturates() {
        let probe = Findings {
            items: vec![sized("/a", u64::MAX)],
            readings: vec![reading(1)],
            error: None,
            denied: None,
        };
        assert_eq!(result("probe", probe).total_bytes, u64::MAX);
    }

    #[test]
    fn readings_and_error_are_kept() {
        let probe = Findings {
            readings: vec![reading(5)],
            error: Some("docker timed out".into()),
            ..Findings::default()
        };
        let r = result("probe", probe);
        assert_eq!(r.readings, [reading(5)]);
        assert_eq!(r.error.as_deref(), Some("docker timed out"));
    }

    #[test]
    fn denied_is_copied() {
        let probe = Findings {
            denied: Some(DeniedReason::PermissionDenied),
            ..Findings::default()
        };
        let r = result("probe", probe);
        assert_eq!(r.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(r.error, None);
        assert_eq!(result("probe", Findings::default()).denied, None);
    }

    #[test]
    fn unclaimed_bytes_does_not_subtract_a_probe_detectors_items() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.counted_bytes = 2000;
        input.found.insert("known", found(vec![sized("/a", 100)]));
        input.found.insert("probe", found(vec![sized("/p", 1000)]));
        assert_eq!(report(input).unclaimed_bytes, 1900);
    }

    #[test]
    fn unclaimed_bytes_subtracts_walk_and_remainder_items_but_not_readings() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.counted_bytes = 1000;
        input.found.insert("known", found(vec![sized("/a", 100)]));
        input.found.insert(
            "probe",
            Findings {
                readings: vec![reading(400)],
                ..Findings::default()
            },
        );
        input.cache_items = vec![sized("/home/u/.cache", 50)];
        assert_eq!(report(input).unclaimed_bytes, 850);
    }

    fn disabling(ids: &[&str]) -> Settings {
        Settings {
            disabled_detectors: ids.iter().map(|id| id.to_string()).collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn a_disabled_detector_has_no_result_and_its_items_stay_unclaimed() {
        let settings = disabling(&["tagged"]);
        let mut input = input(&settings);
        input.counted_bytes = 1000;
        input.found.insert("known", found(vec![sized("/a", 100)]));
        input.found.insert("tagged", found(vec![sized("/b", 200)]));
        input.cache_items = vec![sized("/home/u/.cache", 50)];
        let report = report(input);
        assert_eq!(
            ids(&report),
            [
                "known",
                "probe",
                "cache-remainder",
                "vm-image",
                "large-file",
                "libvirt-session",
                "libvirt-system",
                "agent-worktree"
            ]
        );
        assert_eq!(report.unclaimed_bytes, 850);
    }

    #[test]
    fn a_disabled_remainder_has_no_result_and_its_items_stay_unclaimed() {
        let settings = disabling(&[cache_remainder::ID]);
        let mut input = input(&settings);
        input.counted_bytes = 1000;
        input.found.insert("known", found(vec![sized("/a", 100)]));
        input.cache_items = vec![sized("/home/u/.cache", 50)];
        let report = report(input);
        assert_eq!(
            ids(&report),
            [
                "known",
                "tagged",
                "probe",
                "vm-image",
                "large-file",
                "libvirt-session",
                "libvirt-system",
                "agent-worktree"
            ]
        );
        assert_eq!(report.unclaimed_bytes, 900);
    }

    fn file(path: &str, size_bytes: u64) -> Item {
        item(path, size_bytes, Safety::YourCall, Staleness::Unknown)
    }

    #[test]
    fn the_file_passes_follow_the_remainder_in_order_even_when_empty() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.large_file_items = vec![file("/home/u/big.iso", 30), file("/home/u/b.tar", 40)];
        let report = report(input);
        let n = report.categories.len();
        let tail: Vec<&str> = ids(&report).split_off(n - 6);
        assert_eq!(
            tail,
            [
                "cache-remainder",
                "vm-image",
                "large-file",
                "libvirt-session",
                "libvirt-system",
                "agent-worktree"
            ]
        );
        let vm = &report.categories[n - 5];
        assert_eq!(vm.label, vm_image::LABEL);
        assert_eq!(vm.category, vm_image::CATEGORY);
        assert!(vm.items.is_empty());
        assert_eq!(vm.total_bytes, 0);
        let large = &report.categories[n - 4];
        assert_eq!(large.label, large_file::LABEL);
        assert_eq!(large.category, large_file::CATEGORY);
        assert_eq!(large.total_bytes, 70);
        let listed: Vec<(&Path, bool)> = large
            .items
            .iter()
            .map(|i| (i.item.path.as_path(), i.size_complete))
            .collect();
        assert_eq!(
            listed,
            [
                (Path::new("/home/u/b.tar"), true),
                (Path::new("/home/u/big.iso"), true)
            ]
        );
    }

    #[test]
    fn a_disabled_file_pass_has_no_result() {
        for (off, on) in [
            (vm_image::ID, large_file::ID),
            (large_file::ID, vm_image::ID),
        ] {
            let settings = disabling(&[off]);
            let mut input = input(&settings);
            input.vm_image_items = vec![file("/home/u/vm.qcow2", 10)];
            input.large_file_items = vec![file("/home/u/big.iso", 20)];
            let report = report(input);
            assert_eq!(
                ids(&report),
                [
                    "known",
                    "tagged",
                    "probe",
                    "cache-remainder",
                    on,
                    "libvirt-session",
                    "libvirt-system",
                    "agent-worktree"
                ]
            );
        }
    }

    #[test]
    fn unclaimed_bytes_subtracts_the_items_of_an_enabled_file_pass_only() {
        let run = |settings: &Settings| {
            let mut input = input(settings);
            input.counted_bytes = 1000;
            input.vm_image_items = vec![file("/home/u/vm.qcow2", 100)];
            input.large_file_items = vec![file("/home/u/big.iso", 20), file("/home/u/b", 5)];
            report(input).unclaimed_bytes
        };
        assert_eq!(run(&Settings::default()), 875);
        assert_eq!(run(&disabling(&[vm_image::ID])), 975);
        assert_eq!(run(&disabling(&[large_file::ID])), 900);
        assert_eq!(run(&disabling(&[vm_image::ID, large_file::ID])), 1000);
    }

    #[test]
    fn unclaimed_bytes_counts_what_a_worktree_shares_with_other_items_once() {
        let worktree = |path: &str, size| {
            let mut item = file(path, size);
            item.agent_worktree = Some(crate::domain::AgentWorktree {
                main: PathBuf::from("/r"),
                branch: None,
                unpushed: Some(0),
                ignored: Vec::new(),
            });
            (item, true)
        };
        let settings = Settings::default();
        let mut input = input(&settings);
        input.counted_bytes = 1000;
        input.found.insert(
            "known",
            found(vec![sized("/r/wt/target", 80), sized("/r/target", 10)]),
        );
        // 20 of its own bytes, and one inside it that counts for nothing more.
        input.agent_worktrees = vec![worktree("/r/wt", 100), worktree("/r/wt/in", 5)];
        assert_eq!(report(input).unclaimed_bytes, 890);
    }

    #[test]
    fn the_libvirt_passes_keep_their_error_and_denial_and_leave_unclaimed_bytes() {
        let run = |settings: &Settings| {
            let mut input = input(settings);
            input.counted_bytes = 1000;
            input.libvirt_session = Findings {
                error: Some("virsh failed".into()),
                ..found(vec![(file("/home/u/a.qcow2", 100), true)])
            };
            input.libvirt_system = Findings {
                denied: Some(DeniedReason::PermissionDenied),
                ..Findings::default()
            };
            report(input)
        };
        let on = run(&Settings::default());
        let [.., session, system, _] = &on.categories[..] else {
            panic!("the libvirt passes are listed last");
        };
        assert_eq!(
            (session.id, session.label),
            ("libvirt-session", "libvirt image")
        );
        assert_eq!(session.category, Category::Containers);
        assert_eq!(session.error.as_deref(), Some("virsh failed"));
        assert_eq!(session.total_bytes, 100);
        assert_eq!(system.id, "libvirt-system");
        assert_eq!(system.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(on.unclaimed_bytes, 900);

        let off = run(&disabling(&["libvirt-session", "libvirt-system"]));
        assert!(!ids(&off).iter().any(|id| id.starts_with("libvirt")));
        assert_eq!(off.unclaimed_bytes, 1000);
    }

    #[test]
    fn disabling_every_detector_leaves_no_categories() {
        let ids: Vec<&str> = crate::detectors::detector_ids();
        let settings = disabling(&ids);
        let mut input = ReportInput {
            registry: REGISTRY,
            ..input(&settings)
        };
        input.counted_bytes = 1000;
        input.found.insert("trash", found(vec![sized("/a", 100)]));
        input.cache_items = vec![sized("/home/u/.cache", 50)];
        input.vm_image_items = vec![file("/home/u/vm.qcow2", 10)];
        input.large_file_items = vec![file("/home/u/big.iso", 20)];
        let report = report(input);
        assert!(report.categories.is_empty(), "{:?}", report.categories);
        assert_eq!(report.unclaimed_bytes, 1000);
    }

    #[test]
    fn unclaimed_bytes_saturates_at_zero() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.counted_bytes = 10;
        input
            .found
            .insert("known", found(vec![sized("/a", u64::MAX), sized("/b", 5)]));
        assert_eq!(report(input).unclaimed_bytes, 0);
    }

    #[test]
    fn an_emerald_stale_item_is_preselected_and_an_amber_one_is_not() {
        let stale = Staleness::Explicit { at: NOW - 30 * DAY };
        let r = result(
            "known",
            found(vec![
                (
                    item("/emerald", 2, Safety::Regenerates, stale.clone()),
                    true,
                ),
                (item("/amber", 1, Safety::YourCall, stale), true),
            ]),
        );
        let picked: Vec<(&Path, bool)> = r
            .items
            .iter()
            .map(|i| (i.item.path.as_path(), i.preselected))
            .collect();
        assert_eq!(
            picked,
            [(Path::new("/emerald"), true), (Path::new("/amber"), false)]
        );
    }

    #[test]
    fn preselection_follows_now_and_settings() {
        let at = Staleness::Explicit { at: NOW - 3 * DAY };
        let lax = Settings {
            stale_after_days: 2,
            ..Settings::default()
        };
        let found = || found(vec![(item("/a", 1, Safety::Regenerates, at.clone()), true)]);
        let strict = category_result(
            "k",
            Category::BuildArtifacts,
            "T",
            found(),
            NOW,
            &Settings::default(),
        );
        let loose = category_result("k", Category::BuildArtifacts, "T", found(), NOW, &lax);
        assert!(!strict.items[0].preselected);
        assert!(loose.items[0].preselected);
    }

    #[test]
    fn a_protected_item_is_marked_and_never_preselected() {
        let stale = Staleness::Explicit { at: NOW - 30 * DAY };
        let found = || {
            found(vec![
                (
                    item("/home/u/work/target", 4, Safety::Regenerates, stale.clone()),
                    true,
                ),
                (item("/home/u", 3, Safety::Regenerates, stale.clone()), true),
                (
                    item("/home/u/workbench", 2, Safety::Regenerates, stale.clone()),
                    true,
                ),
            ])
        };
        let marks = |r: &CategoryResult| -> Vec<(PathBuf, bool, bool)> {
            r.items
                .iter()
                .map(|i| (i.item.path.clone(), i.protected, i.preselected))
                .collect()
        };

        // Control: with nothing protected, every Item is preselected.
        let open = result("known", found());
        assert_eq!(
            marks(&open),
            [
                (PathBuf::from("/home/u/work/target"), false, true),
                (PathBuf::from("/home/u"), false, true),
                (PathBuf::from("/home/u/workbench"), false, true),
            ]
        );

        let settings = Settings {
            protected_paths: vec![PathBuf::from("/home/u/work")],
            ..Settings::default()
        };
        let guarded = category_result(
            "known",
            Category::BuildArtifacts,
            "Test",
            found(),
            NOW,
            &settings,
        );
        assert_eq!(
            marks(&guarded),
            [
                // Under the entry.
                (PathBuf::from("/home/u/work/target"), true, false),
                // Holds the entry.
                (PathBuf::from("/home/u"), true, false),
                // Shares only a string prefix with it.
                (PathBuf::from("/home/u/workbench"), false, true),
            ]
        );
    }

    /// A `python-pycache` Item at `path` in the repository at `/home/ana/proj`.
    fn pycache(path: &str, size_bytes: u64) -> (Item, bool) {
        let item = Item {
            detector: python_pycache::DETECTOR.id,
            project: Some(ProjectGroup::Repo {
                repo_root: PathBuf::from("/home/ana/proj"),
            }),
            ..item(path, size_bytes, Safety::Regenerates, Staleness::Unknown)
        };
        (item, true)
    }

    fn pycache_found() -> Findings {
        found(vec![
            pycache("/home/ana/proj/a/__pycache__", 3),
            pycache("/home/ana/proj/__pycache__", 5),
            pycache("/home/ana/proj/a/b/__pycache__", 7),
        ])
    }

    fn pycache_result(settings: &Settings) -> CategoryResult {
        category_result(
            python_pycache::DETECTOR.id,
            Category::BuildArtifacts,
            "Test",
            pycache_found(),
            NOW,
            settings,
        )
    }

    #[test]
    fn a_pycache_category_folds_one_repositorys_items_into_one() {
        let unfolded = result("known", pycache_found());
        let r = pycache_result(&Settings::default());

        assert_eq!(r.items.len(), 1);
        let only = &r.items[0];
        assert_eq!(only.item.path, Path::new("/home/ana/proj"));
        assert_eq!(only.item.size_bytes, 15);
        assert_eq!(
            only.command,
            "rm -rf --one-file-system -- /home/ana/proj/__pycache__ \
             /home/ana/proj/a/__pycache__ /home/ana/proj/a/b/__pycache__"
        );
        assert!(!only.protected);
        assert_eq!(r.total_bytes, unfolded.total_bytes);
        assert_eq!(r.total_bytes, 15);
    }

    #[test]
    fn a_pycache_aggregate_is_protected_by_its_operands_not_its_path() {
        let protecting = |entry: &str| Settings {
            protected_paths: vec![PathBuf::from(entry)],
            ..Settings::default()
        };

        for entry in [
            // Equals an operand.
            "/home/ana/proj/a/__pycache__",
            // Is under one.
            "/home/ana/proj/a/b/__pycache__/x.pyc",
            // Holds one.
            "/home/ana/proj/a",
        ] {
            let r = pycache_result(&protecting(entry));
            assert!(r.items[0].protected, "{entry}");
            assert!(!r.items[0].preselected, "{entry}");
        }

        // Inside the repository, but neither under nor above any operand.
        let r = pycache_result(&protecting("/home/ana/proj/src"));
        assert!(!r.items[0].protected);
    }

    #[test]
    fn a_non_pycache_category_is_not_folded_and_is_protected_by_its_path() {
        let settings = Settings {
            protected_paths: vec![PathBuf::from("/home/ana/proj/src")],
            ..Settings::default()
        };
        let r = category_result(
            "known",
            Category::BuildArtifacts,
            "Test",
            found(vec![
                sized("/home/ana/proj", 4),
                sized("/home/ana/proj/a/target", 2),
            ]),
            NOW,
            &settings,
        );
        let marks: Vec<(&Path, bool)> = r
            .items
            .iter()
            .map(|i| (i.item.path.as_path(), i.protected))
            .collect();
        assert_eq!(
            marks,
            [
                (Path::new("/home/ana/proj"), true),
                (Path::new("/home/ana/proj/a/target"), false),
            ]
        );
    }

    #[test]
    fn an_unavailable_item_is_never_preselected() {
        let orphan = |unavailable| Item {
            orphaned: true,
            unavailable,
            ..item("/orphan", 1, Safety::Regenerates, Staleness::Unknown)
        };

        // Control: the same orphaned, emerald Item is preselected when available.
        let available = result("known", found(vec![(orphan(None), true)]));
        assert!(available.items[0].preselected);

        let missing = result(
            "known",
            found(vec![(orphan(Some("Install the tool.")), true)]),
        );
        assert!(!missing.items[0].preselected);
    }

    #[test]
    fn items_are_sorted_by_size_descending_then_path() {
        let r = result(
            "known",
            found(vec![
                sized("/b", 5),
                sized("/c", 9),
                sized("/a", 5),
                sized("/d", 1),
            ]),
        );
        let order: Vec<(&Path, u64)> = r
            .items
            .iter()
            .map(|i| (i.item.path.as_path(), i.item.size_bytes))
            .collect();
        assert_eq!(
            order,
            [
                (Path::new("/c"), 9),
                (Path::new("/a"), 5),
                (Path::new("/b"), 5),
                (Path::new("/d"), 1),
            ]
        );
    }

    #[test]
    fn size_complete_is_carried_per_item() {
        let (a, _) = sized("/a", 2);
        let (b, _) = sized("/b", 1);
        let r = result("known", found(vec![(a, false), (b, true)]));
        let complete: Vec<bool> = r.items.iter().map(|i| i.size_complete).collect();
        assert_eq!(complete, [false, true]);
    }

    #[test]
    fn mark_read_only_flags_items_that_remove_a_read_only_path() {
        let tree = |path: &str| {
            let mut item = item(path, 1, Safety::Regenerates, Staleness::Unknown);
            item.clean = CleanMethod::RemoveTree { path: path.into() };
            item
        };
        let mut chmods = tree("/c");
        chmods.clean = CleanMethod::RemoveReadOnlyTree { path: "/c".into() };
        let mut r = result(
            "known",
            found(vec![(tree("/a"), true), (tree("/b"), true), (chmods, true)]),
        );
        let read_only = BTreeSet::from(["/a".into(), "/c".into()]);

        mark_read_only(&mut r.items, &read_only);

        let marked: Vec<(&str, bool)> = r
            .items
            .iter()
            .map(|i| (i.item.path.to_str().unwrap(), i.read_only_dirs))
            .collect();
        // A tree made writable first is never marked; preselection is untouched.
        assert_eq!(marked, [("/a", true), ("/b", false), ("/c", false)]);
    }

    #[test]
    fn mark_read_only_judges_a_grouped_item_by_each_path_it_removes() {
        let mut grouped = item("/h/.cache", 2, Safety::Regenerates, Staleness::Unknown);
        grouped.detector = cache_remainder::ID;
        grouped.clean = CleanMethod::ToolCommand {
            argv: [
                "rm",
                "-rf",
                "--one-file-system",
                "--",
                "/h/.cache/a",
                "/h/.cache/b",
            ]
            .map(String::from)
            .to_vec(),
        };
        let mut items = result("known", found(vec![(grouped, true)])).items;

        mark_read_only(&mut items, &BTreeSet::from(["/h/.cache".into()]));
        assert!(!items[0].read_only_dirs);
        mark_read_only(&mut items, &BTreeSet::from(["/h/.cache/b".into()]));
        assert!(items[0].read_only_dirs);
    }

    #[test]
    fn mark_read_only_leaves_a_tool_that_is_not_rm_alone() {
        let mut prune = item(
            "/h/.local/share/containers/storage",
            2,
            Safety::Regenerates,
            Staleness::Unknown,
        );
        prune.clean = CleanMethod::ToolCommand {
            argv: ["podman", "image", "prune", "-af"]
                .map(String::from)
                .to_vec(),
        };
        let mut items = result("known", found(vec![(prune, true)])).items;
        mark_read_only(
            &mut items,
            &BTreeSet::from(["/h/.local/share/containers/storage".into()]),
        );
        assert!(!items[0].read_only_dirs);
    }

    #[test]
    fn each_item_carries_its_clean_command_as_displayed() {
        let with = |path: &str, size_bytes: u64, clean: CleanMethod| {
            let mut item = item(path, size_bytes, Safety::Regenerates, Staleness::Unknown);
            item.clean = clean;
            (item, true)
        };
        let methods = [
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/u/my project/target"),
            },
            CleanMethod::ToolCommand {
                argv: vec![
                    "cargo".into(),
                    "clean".into(),
                    "--target-dir".into(),
                    "/a b".into(),
                ],
            },
            CleanMethod::Privileged {
                op: PrivilegedOp::JournalVacuum {
                    max_size_bytes: 200_000_000,
                },
            },
        ];
        let r = result(
            "known",
            found(vec![
                with("/c", 3, methods[0].clone()),
                with("/b", 2, methods[1].clone()),
                with("/a", 1, methods[2].clone()),
            ]),
        );
        for (scan_item, method) in r.items.iter().zip(&methods) {
            assert_eq!(scan_item.item.clean, *method);
            assert_eq!(scan_item.command, method.display());
        }
        assert_eq!(r.items.len(), 3);
        assert!(r.items[0].command.contains("'/home/u/my project/target'"));
    }

    #[test]
    fn report_leaves_snapper_configured_false() {
        let settings = Settings::default();
        assert!(!report(input(&settings)).snapper_configured);
    }

    #[test]
    fn report_is_stamped_with_the_now_it_was_given() {
        let settings = Settings::default();
        let input = input(&settings);
        let now = input.now;
        assert_eq!(report(input).scanned_at, now);
    }

    #[test]
    fn denied_is_sorted_by_path() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.denied = vec![denied("/root"), denied("/lost+found"), denied("/proc/1")];
        let report = report(input);
        let paths: Vec<&str> = report.denied.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["/lost+found", "/proc/1", "/root"]);
        assert_eq!(report.duration_ms, 7);
        assert_eq!(report.volume, volume());
    }

    #[test]
    fn known_roots_of_a_known_path_is_its_expanded_path() {
        let d = detector(
            "k",
            Signature::KnownPath {
                path: "~/.cache/thumbnails",
            },
        );
        let roots = known_roots(&d, Path::new("/home/ana"), &HostContext::default());
        assert_eq!(roots.exact, [PathBuf::from("/home/ana/.cache/thumbnails")]);
        assert!(roots.patterns.is_empty());
    }

    #[test]
    fn known_roots_splits_patterns_by_whether_they_hold_a_star() {
        let d = detector(
            "p",
            Signature::PathPattern {
                patterns: &[
                    "~/.config/Code/Cache",
                    "~/.cache/mozilla/firefox/*/cache2",
                    "/var/cache/*",
                    "~/.cache/not*wild",
                ],
            },
        );
        let roots = known_roots(&d, Path::new("/home/ana"), &HostContext::default());
        assert_eq!(
            roots.exact,
            [
                PathBuf::from("/home/ana/.config/Code/Cache"),
                PathBuf::from("/home/ana/.cache/not*wild"),
            ]
        );
        assert_eq!(
            roots.patterns,
            [
                PathBuf::from("/home/ana/.cache/mozilla/firefox/*/cache2"),
                PathBuf::from("/var/cache/*"),
            ]
        );
    }

    #[test]
    fn known_roots_of_a_tool_path_is_the_host_path_when_given_else_the_default() {
        let d = detector(
            "t",
            Signature::ToolPath {
                key: PNPM_STORE,
                default: "~/.local/share/pnpm/store",
            },
        );
        let home = Path::new("/home/ana");
        let roots = known_roots(&d, home, &HostContext::default());
        assert_eq!(
            roots.exact,
            [PathBuf::from("/home/ana/.local/share/pnpm/store")]
        );
        assert!(roots.patterns.is_empty());
        let host = HostContext {
            tool_paths: BTreeMap::from([(
                PNPM_STORE.to_string(),
                PathBuf::from("/srv/pnpm/store/v10"),
            )]),
            ..HostContext::default()
        };
        let roots = known_roots(&d, home, &host);
        assert_eq!(roots.exact, [PathBuf::from("/srv/pnpm/store/v10")]);
        assert!(roots.patterns.is_empty());
    }

    #[test]
    fn known_roots_of_a_tool_path_child_is_a_pattern_under_the_resolved_path() {
        let d = detector(
            "c",
            Signature::ToolPathChild {
                key: PNPM_STORE,
                default: "~/.cache/huggingface/hub",
                accept: |_| true,
            },
        );
        let home = Path::new("/home/ana");
        let roots = known_roots(&d, home, &HostContext::default());
        assert!(roots.exact.is_empty());
        assert_eq!(
            roots.patterns,
            [PathBuf::from("/home/ana/.cache/huggingface/hub/*")]
        );
        let host = HostContext {
            tool_paths: BTreeMap::from([(PNPM_STORE.to_string(), PathBuf::from("/data/hf/hub"))]),
            ..HostContext::default()
        };
        let roots = known_roots(&d, home, &host);
        assert_eq!(roots.patterns, [PathBuf::from("/data/hf/hub/*")]);
        assert!(!probe_runs(&d, &[sized("/data/hf/hub/x", 1)]));
    }

    #[test]
    fn known_roots_of_a_claiming_probe_is_its_expanded_claim() {
        let d = detector(
            "p",
            Signature::Probe {
                argv: &["true"],
                claims: Some("/var/lib/x"),
                read: no_findings,
            },
        );
        let roots = known_roots(&d, Path::new("/home/ana"), &HostContext::default());
        assert_eq!(roots.exact, [PathBuf::from("/var/lib/x")]);
        assert!(roots.patterns.is_empty());

        let d = detector(
            "h",
            Signature::Probe {
                argv: &["true"],
                claims: Some("~/.local/share/x"),
                read: no_findings,
            },
        );
        let roots = known_roots(&d, Path::new("/home/ana"), &HostContext::default());
        assert_eq!(roots.exact, [PathBuf::from("/home/ana/.local/share/x")]);
    }

    #[test]
    fn probe_runs_unless_it_claims_a_path_the_walk_did_not_reach() {
        let claiming = detector(
            "c",
            Signature::Probe {
                argv: &["true"],
                claims: Some("/var/lib/x"),
                read: no_findings,
            },
        );
        let walked = vec![sized("/var/lib/x", 4096)];
        let cases = [
            (&TEST_REGISTRY[2], Vec::new(), true),
            (&TEST_REGISTRY[2], walked.clone(), true),
            (&claiming, walked.clone(), true),
            (&claiming, Vec::new(), false),
            (&TEST_REGISTRY[0], walked, false),
            (&TEST_REGISTRY[1], Vec::new(), false),
        ];
        for (d, walked, want) in cases {
            assert_eq!(probe_runs(d, &walked), want, "{} with {walked:?}", d.id);
        }
    }

    #[test]
    fn known_roots_of_signatures_that_claim_anywhere_are_empty() {
        let marker = detector(
            "m",
            Signature::MarkerBeside {
                dir_name: "target",
                marker: "Cargo.toml",
            },
        );
        let named = detector(
            "n",
            Signature::DirNamed {
                dir_name: "node_modules",
                accept: |_| true,
            },
        );
        let tagged = detector(
            "t",
            Signature::NamedTag {
                dir_name: "target",
                tag_text: "created by cargo",
            },
        );
        let configured = detector("c", Signature::ConfiguredTargetDir);
        for d in [
            &marker,
            &named,
            &tagged,
            &configured,
            &TEST_REGISTRY[1],
            &TEST_REGISTRY[2],
        ] {
            assert_eq!(
                known_roots(d, Path::new("/home/ana"), &HostContext::default()),
                KnownRoots::default(),
                "{}",
                d.id
            );
        }
    }

    #[test]
    fn replace_category_swaps_one_result_and_leaves_the_others() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.counted_bytes = 1000;
        input.found.insert("known", found(vec![sized("/a", 100)]));
        input.found.insert("tagged", found(vec![sized("/t", 200)]));
        input.cache_items = vec![sized("/home/u/.cache", 50)];
        let mut report = report(input);
        assert_eq!(report.unclaimed_bytes, 650);
        let before = report.clone();

        let fresh = result("tagged", found(vec![sized("/t", 20)]));
        assert!(replace_category(&mut report, fresh.clone()));

        assert_eq!(ids(&report), ids(&before));
        assert_eq!(report.categories[1], fresh);
        for i in [0, 2, 3] {
            assert_eq!(report.categories[i], before.categories[i]);
        }
        assert_eq!(report.unclaimed_bytes, before.unclaimed_bytes);
        assert_eq!(report.denied, before.denied);
        assert_eq!(report.volume, before.volume);
        assert_eq!(report.duration_ms, before.duration_ms);
    }

    #[test]
    fn replace_category_leaves_unclaimed_bytes_when_an_item_grows_past_them() {
        let settings = Settings::default();
        let mut input = input(&settings);
        input.counted_bytes = 110;
        input.found.insert("known", found(vec![sized("/a", 100)]));
        let mut report = report(input);
        assert_eq!(report.unclaimed_bytes, 10);

        let grown = result("known", found(vec![sized("/a", 150)]));
        assert!(replace_category(&mut report, grown));
        assert_eq!(report.unclaimed_bytes, 10);

        // An Item a Run removed takes its bytes with it, not into unclaimed.
        let emptied = result("known", Findings::default());
        assert!(replace_category(&mut report, emptied));
        assert_eq!(report.unclaimed_bytes, 10);
    }

    #[test]
    fn replace_category_with_an_unknown_id_changes_nothing() {
        let settings = Settings::default();
        let mut report = report(ReportInput {
            counted_bytes: 10,
            ..input(&settings)
        });
        let before = report.clone();
        let fresh = result("nope", found(vec![sized("/a", 5)]));
        assert!(!replace_category(&mut report, fresh));
        assert_eq!(report, before);
    }

    fn pins() -> PinIndex {
        let mut pins = PinIndex::default();
        pins.insert(
            Path::new("/home/u/p"),
            [
                Pin::Version {
                    tool: "node".into(),
                    version: "20.11.1".into(),
                },
                Pin::Unknown { tool: None },
            ],
        );
        pins
    }

    #[test]
    fn report_moves_the_pins_in_unchanged() {
        let settings = Settings::default();
        let report = report(ReportInput {
            pins: pins(),
            ..input(&settings)
        });
        assert_eq!(report.pins, pins());
        assert!(!report.pins.pinned().is_empty());
    }

    #[test]
    fn replace_category_leaves_the_pins_as_the_walk_built_them() {
        let settings = Settings::default();
        let mut report = report(ReportInput {
            pins: pins(),
            ..input(&settings)
        });
        let before = report.pins.clone();
        let fresh = result("known", found(vec![sized("/a", 5)]));
        assert!(replace_category(&mut report, fresh));
        assert_eq!(report.pins, before);
        assert_eq!(report.categories[0].items.len(), 1);
    }

    fn installed(manager: ToolchainManager, tool: &str, version: &str) -> (Item, bool) {
        let (mut item, complete) = sized(&format!("/home/u/{tool}/{version}"), 10);
        item.toolchain = Some(Toolchain {
            manager,
            tool: tool.into(),
            version: version.into(),
            installed_at: None,
            unpinned: false,
        });
        (item, complete)
    }

    fn unpinned(report: &ScanReport) -> Vec<(&'static str, &str)> {
        report
            .categories
            .iter()
            .flat_map(|c| c.items.iter().map(move |i| (c.id, &i.item)))
            .filter(|(_, i)| i.toolchain.as_ref().is_some_and(|t| t.unpinned))
            .map(|(id, i)| (id, i.toolchain.as_ref().map_or("", |t| t.version.as_str())))
            .collect()
    }

    fn toolchain_input(settings: &Settings) -> ReportInput<'_> {
        let mut input = input(settings);
        input.found.insert(
            "known",
            found(vec![
                installed(ToolchainManager::Nvm, "node", "v18.20.0"),
                installed(ToolchainManager::Nvm, "node", "v20.11.1"),
            ]),
        );
        input.found.insert(
            "tagged",
            found(vec![installed(ToolchainManager::Mise, "python", "3.12.1")]),
        );
        input
    }

    #[test]
    fn report_with_unread_defaults_flags_nothing() {
        let settings = Settings::default();
        let mut input = toolchain_input(&settings);
        input.pins.insert(
            Path::new("/home/u/p"),
            [Pin::Version {
                tool: "node".into(),
                version: "20.11.1".into(),
            }],
        );
        let report = report(input);
        let toolchains = report
            .categories
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.item.toolchain.is_some())
            .count();
        assert_eq!(toolchains, 3);
        assert_eq!(unpinned(&report), Vec::<(&str, &str)>::new());
    }

    #[test]
    fn report_flags_before_assembling_the_categories() {
        let settings = Settings::default();
        let mut input = toolchain_input(&settings);
        input.toolchain_defaults.nvm = Some(Vec::new());
        input.found.get_mut("known").unwrap().items[0].1 = false;
        let report = report(input);
        assert_eq!(
            unpinned(&report),
            vec![("known", "v18.20.0"), ("known", "v20.11.1")]
        );
        let known = &report.categories[0];
        assert_eq!(known.items.len(), 2);
        assert_eq!(
            known
                .items
                .iter()
                .map(|i| (i.item.path.to_str().unwrap(), i.size_complete))
                .collect::<Vec<_>>(),
            vec![
                ("/home/u/node/v18.20.0", false),
                ("/home/u/node/v20.11.1", true)
            ]
        );
        assert_eq!(report.categories[1].items.len(), 1);
    }

    #[test]
    fn report_flags_from_the_pins_and_the_denied_paths() {
        let settings = Settings::default();
        let mut input = toolchain_input(&settings);
        input.pins.insert(
            Path::new("/home/u/p"),
            [Pin::Version {
                tool: "node".into(),
                version: "20.11.1".into(),
            }],
        );
        input.toolchain_defaults.nvm = Some(Vec::new());
        input.toolchain_defaults.mise = Some(Vec::new());
        let flagged = report(input);
        assert_eq!(
            unpinned(&flagged),
            vec![("known", "v18.20.0"), ("tagged", "3.12.1")]
        );

        let mut input = toolchain_input(&settings);
        input.toolchain_defaults.nvm = Some(Vec::new());
        input.denied = vec![denied("/home/u/src")];
        assert_eq!(unpinned(&report(input)), Vec::<(&str, &str)>::new());
    }

    #[test]
    fn an_alias_pin_resolves_against_every_managers_versions() {
        let settings = Settings::default();
        let mut input = toolchain_input(&settings);
        input.pins.insert(
            Path::new("/home/u/p"),
            [Pin::Version {
                tool: "node".into(),
                version: "latest".into(),
            }],
        );
        input.found.get_mut("tagged").unwrap().items.push(installed(
            ToolchainManager::Mise,
            "node",
            "latest",
        ));
        input.toolchain_defaults.nvm = Some(Vec::new());
        assert_eq!(
            unpinned(&report(input)),
            vec![("known", "v18.20.0"), ("known", "v20.11.1")]
        );
    }
}
