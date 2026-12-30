//! Podman's images, containers and volumes, as rootless `podman system df`
//! reports them, plus its storage, `~/.local/share/containers/storage`.
//!
//! Podman mirrors [Docker](super::docker): the storage is shared between
//! images, containers and volumes, so its directory says nothing about what a
//! prune would free. The detector asks `podman system df` instead and lists
//! one Item per kind of space it reports as reclaimable, each removed by its
//! own `podman … prune` command. Dangling images regenerate, so they are
//! emerald; unused images, stopped containers and volumes are the user's
//! call. None is ever pre-selected.
//!
//! Podman runs rootless, as the user, so there is no root-only socket and no
//! gated prune: a probe that fails is the Category's error.
//!
//! The Plan's allowlist holds exactly these four prunes. Both the probe and a
//! Run drop the variables that would point podman at a remote service or at
//! another storage, so what is sized and pruned is the storage claimed here.
//!
//! The detector claims `~/.local/share/containers/storage`, which ties the
//! probe to the Volume holding it (D105). That walked Item is never listed and
//! never removed as a tree — rootless storage holds files owned by the user's
//! subordinate ids — so when the probe succeeds its Items replace it, and when
//! it fails or `podman` is not installed it is kept as a reading.

use std::path::Path;

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::docker::{DfKind, DfRow};
use crate::adapters::podman::parse_system_df;
use crate::domain::{Category, CleanMethod, HostContext, Item, ProbeReading, Safety, Staleness};

/// The podman binary the probe and every prune run.
const PODMAN: &str = "/usr/bin/podman";

/// The probe: what the storage could free, one tab-separated row per Type.
/// The `\t`s are real tabs; no shell is involved.
const ARGV: &[&str] = &[
    PODMAN,
    "system",
    "df",
    "--format",
    "{{.Type}}\t{{.Total}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}",
];

/// Claims `~/.local/share/containers/storage` and reads `podman system df`
/// into up to four Containers Items.
pub const DETECTOR: Detector = Detector {
    id: "podman",
    label: "Podman",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some("~/.local/share/containers/storage"),
        read,
    },
    category: Category::Containers,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: no_prune,
    orphaned: never_orphaned,
    note: None,
};

/// One Item `podman system df` can yield, and the row it is read from.
struct Prune {
    label: &'static str,
    row: DfKind,
    /// Whether the row's Reclaimable is this Item's size. When not, it is
    /// listed at 0 bytes, with its size marked incomplete.
    sized: bool,
    safety: Safety,
    argv: &'static [&'static str],
    note: Option<&'static str>,
}

/// The Items, in the order they are listed. Each is listed only when its row's
/// Reclaimable is above zero.
const PRUNES: [Prune; 4] = [
    Prune {
        label: "Dangling images and build cache",
        row: DfKind::Images,
        sized: false,
        safety: Safety::Regenerates,
        argv: &[PODMAN, "image", "prune", "-f"],
        note: Some(
            "Counted in Unused images: podman system df does not size dangling images apart.",
        ),
    },
    Prune {
        label: "Unused images",
        row: DfKind::Images,
        sized: true,
        safety: Safety::YourCall,
        argv: &[PODMAN, "image", "prune", "-a", "-f"],
        note: Some("Pulled again when next needed, so not there offline."),
    },
    Prune {
        label: "Stopped containers",
        row: DfKind::Containers,
        sized: true,
        safety: Safety::YourCall,
        argv: &[PODMAN, "container", "prune", "-f"],
        note: Some("Their writable layers and logs are lost."),
    },
    Prune {
        label: "Volumes",
        row: DfKind::LocalVolumes,
        sized: true,
        safety: Safety::YourCall,
        argv: &[PODMAN, "volume", "prune", "-f"],
        note: Some("Hold data. Every volume no container uses is pruned."),
    },
];

/// The walked storage is never listed as an Item ([`read`] drops it), and is
/// never removed as a tree: bare `podman`, which removes nothing and which the
/// Plan's allowlist does not hold.
fn no_prune(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::ToolCommand {
        argv: vec![PODMAN.to_string()],
    }
}

/// What the probe found. On success, one Item per [`PRUNES`] entry whose row
/// is reclaimable, at the walked storage directory; with no walked directory
/// there is nowhere to list them, so none is. A missing `podman` is no error;
/// output that does not parse, a non-zero exit or any other failure is the
/// Category's error. In those cases no Item is listed, and the walked
/// directory, if any, is kept as a [`leftover`] reading.
fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    let error = match run {
        ProbeRun::Printed { stdout } => match parse_system_df(stdout) {
            Ok(rows) => {
                return Findings {
                    items: walked
                        .first()
                        .map(|(dir, _)| items_of(&dir.path, &rows))
                        .unwrap_or_default(),
                    ..Findings::default()
                }
            }
            Err(err) => Some(format!("could not read podman system df: {err}")),
        },
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => {
            Some(message.to_string())
        }
        ProbeRun::NotInstalled => None,
    };
    Findings {
        readings: leftover(&walked),
        error,
        ..Findings::default()
    }
}

/// The Items `rows` yield at `storage`, each with whether its size is
/// complete.
fn items_of(storage: &Path, rows: &[DfRow]) -> Vec<(Item, bool)> {
    PRUNES
        .iter()
        .filter_map(|p| {
            let reclaimable = rows.iter().find(|r| r.kind == p.row)?.reclaimable_bytes;
            let size_bytes = if p.sized { reclaimable } else { 0 };
            (reclaimable > 0).then(|| (item(storage, p, size_bytes), p.sized))
        })
        .collect()
}

/// The storage directory the walk claimed, as a reading: shown, never
/// plannable. Its label marks an incomplete size as a lower bound.
fn leftover(walked: &[(Item, bool)]) -> Vec<ProbeReading> {
    walked
        .first()
        .map(|(dir, complete)| ProbeReading {
            label: if *complete {
                format!("Podman storage, {}", dir.path.display())
            } else {
                format!(
                    "Podman storage, {} (could not be read in full)",
                    dir.path.display()
                )
            },
            size_bytes: dir.size_bytes,
        })
        .into_iter()
        .collect()
}

fn item(storage: &Path, p: &Prune, size_bytes: u64) -> Item {
    Item {
        path: storage.to_path_buf(),
        category: DETECTOR.category,
        safety: p.safety,
        clean: CleanMethod::ToolCommand {
            argv: p.argv.iter().map(|a| a.to_string()).collect(),
        },
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: DETECTOR.id,
        label: p.label,
        recurrence_tip: None,
        note: p.note,
        owner: None,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::detectors::scan::{category_result, known_roots};
    use crate::domain::{CategoryResult, DirEvidence, ItemId, Plan, ScanResult, Settings};
    use std::path::PathBuf;

    const SYSTEM_DF: &str = include_str!("../adapters/fixtures/podman-system-df.txt");
    const SYSTEM_DF_EMPTY: &str = include_str!("../adapters/fixtures/podman-system-df-empty.txt");
    const STORAGE: &str = "/home/ana/.local/share/containers/storage";
    const NOW: i64 = 1_800_000_000;

    /// The storage directory, as the walk claims it.
    fn walked(size_bytes: u64, complete: bool) -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(STORAGE),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), size_bytes);
        (item, complete)
    }

    fn run(run: ProbeRun<'_>, walked: Vec<(Item, bool)>) -> Findings {
        read(run, walked, &HostContext::default())
    }

    fn printed(stdout: &str) -> Findings {
        run(ProbeRun::Printed { stdout }, vec![walked(4096, true)])
    }

    fn result(found: Findings) -> CategoryResult {
        category_result(
            DETECTOR.id,
            DETECTOR.category,
            DETECTOR.label,
            found,
            NOW,
            &Settings::default(),
        )
    }

    fn argv(item: &Item) -> Vec<&str> {
        match &item.clean {
            CleanMethod::ToolCommand { argv } => argv.iter().map(String::as_str).collect(),
            other => panic!("{} cleans with {other:?}", item.label),
        }
    }

    /// The reading a walked storage directory of `size_bytes` leaves,
    /// complete.
    fn trace(size_bytes: u64) -> Vec<ProbeReading> {
        vec![ProbeReading {
            label: format!("Podman storage, {STORAGE}"),
            size_bytes,
        }]
    }

    #[test]
    fn the_fixture_gives_four_containers_items_with_their_own_safety_and_prune() {
        let found = printed(SYSTEM_DF);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert_eq!(found.readings, []);
        let listed: Vec<_> = found
            .items
            .iter()
            .map(|(item, complete)| {
                assert_eq!(item.category, Category::Containers, "{}", item.label);
                assert_eq!(item.detector, "podman", "{}", item.label);
                assert_eq!(item.path, PathBuf::from(STORAGE));
                assert_eq!(item.staleness, Staleness::Unknown);
                assert!(!item.orphaned);
                (
                    item.label,
                    item.safety,
                    argv(item),
                    item.size_bytes,
                    *complete,
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                (
                    "Dangling images and build cache",
                    Safety::Regenerates,
                    vec!["/usr/bin/podman", "image", "prune", "-f"],
                    0,
                    false
                ),
                (
                    "Unused images",
                    Safety::YourCall,
                    vec!["/usr/bin/podman", "image", "prune", "-a", "-f"],
                    3_900_000_000,
                    true
                ),
                (
                    "Stopped containers",
                    Safety::YourCall,
                    vec!["/usr/bin/podman", "container", "prune", "-f"],
                    80_000_000,
                    true
                ),
                (
                    "Volumes",
                    Safety::YourCall,
                    vec!["/usr/bin/podman", "volume", "prune", "-f"],
                    600_000_000,
                    true
                ),
            ]
        );
    }

    #[test]
    fn no_item_is_preselected_or_needs_root() {
        let result = result(printed(SYSTEM_DF));
        assert_eq!(result.error, None);
        assert_eq!(result.denied, None);
        assert_eq!(result.items.len(), 4);
        for scan_item in &result.items {
            assert!(!scan_item.preselected, "{}", scan_item.item.label);
            assert!(!scan_item.item.needs_root(), "{}", scan_item.item.label);
        }
    }

    #[test]
    fn every_item_is_planned_as_its_exact_prune() {
        let items: Vec<Item> = printed(SYSTEM_DF)
            .items
            .into_iter()
            .map(|(item, _)| item)
            .collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let all: Vec<ItemId> = scan.items().map(|(id, _)| id).collect();
        assert_eq!(all.len(), 4);
        let plan = Plan::from_selection(&scan, &all, &[]).expect("plans");
        let mut planned: Vec<&str> = plan.steps().iter().map(|step| step.display()).collect();
        planned.sort_unstable();
        assert_eq!(
            planned,
            [
                "/usr/bin/podman container prune -f",
                "/usr/bin/podman image prune -a -f",
                "/usr/bin/podman image prune -f",
                "/usr/bin/podman volume prune -f",
            ]
        );
        assert!(plan.steps().iter().all(|step| !step.needs_root()));
    }

    #[test]
    fn an_empty_store_gives_no_items_and_no_error() {
        assert_eq!(printed(SYSTEM_DF_EMPTY), Findings::default());
    }

    #[test]
    fn with_no_walked_storage_a_success_lists_nothing() {
        let found = run(ProbeRun::Printed { stdout: SYSTEM_DF }, vec![]);
        assert_eq!(found, Findings::default());
    }

    #[test]
    fn a_probe_that_does_not_succeed_is_an_error_with_the_storage_as_a_reading() {
        let unparsable = printed("Images\t12\t3\n");
        let error = unparsable.error.clone().expect("an error");
        assert!(
            error.starts_with("could not read podman system df: podman system df line 1: "),
            "{error}"
        );
        assert_eq!(unparsable.items, []);
        assert_eq!(unparsable.readings, trace(4096));

        let exited = run(
            ProbeRun::Exited {
                stderr: "Error: cannot open storage",
                message: "podman exited with status 125",
            },
            vec![walked(4096, true)],
        );
        assert_eq!(
            exited,
            Findings {
                readings: trace(4096),
                error: Some("podman exited with status 125".into()),
                ..Findings::default()
            }
        );

        let failed = run(
            ProbeRun::Failed {
                message: "podman timed out",
            },
            vec![walked(4096, true)],
        );
        assert_eq!(
            failed,
            Findings {
                readings: trace(4096),
                error: Some("podman timed out".into()),
                ..Findings::default()
            }
        );
    }

    #[test]
    fn a_missing_podman_keeps_the_storage_as_a_reading_and_no_error() {
        let found = run(ProbeRun::NotInstalled, vec![walked(4096, true)]);
        assert_eq!(
            found,
            Findings {
                readings: trace(4096),
                ..Findings::default()
            }
        );
        assert_eq!(run(ProbeRun::NotInstalled, vec![]), Findings::default());
    }

    #[test]
    fn an_unread_storage_is_labelled_a_lower_bound() {
        let found = run(ProbeRun::NotInstalled, vec![walked(0, false)]);
        assert_eq!(
            found.readings,
            [ProbeReading {
                label: format!("Podman storage, {STORAGE} (could not be read in full)"),
                size_bytes: 0,
            }]
        );
    }

    #[test]
    fn the_probe_runs_podman_system_df_without_a_shell() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("podman is a probe");
        };
        assert_eq!(&argv[..4], ["/usr/bin/podman", "system", "df", "--format"]);
        assert_eq!(argv[4].matches('\t').count(), 4);
        assert_eq!(argv.len(), 5);
        assert_eq!(claims, Some("~/.local/share/containers/storage"));
    }

    #[test]
    fn every_prune_runs_the_probes_binary() {
        for (item, _) in &printed(SYSTEM_DF).items {
            assert_eq!(argv(item)[0], "/usr/bin/podman", "{}", item.label);
        }
    }

    #[test]
    fn claims_only_the_rootless_storage() {
        assert!(matches_at(&DETECTOR, STORAGE));
        for path in [
            "/home/ana/.local/share/containers",
            "/home/ana/.local/share/containers/storage/overlay",
            "/var/lib/containers/storage",
            "/home/bob/.local/share/containers/storage",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_rescan_starts_from_the_storage() {
        let roots = known_roots(&DETECTOR, Path::new(HOME), &HostContext::default());
        assert_eq!(roots.exact, [PathBuf::from(STORAGE)]);
        assert!(roots.patterns.is_empty());
    }

    #[test]
    fn the_claim_is_never_removed_as_a_tree() {
        let (item, _) = walked(4096, true);
        assert!(!matches!(item.clean, CleanMethod::RemoveTree { .. }));
        assert_eq!(argv(&item), ["/usr/bin/podman"]);
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        assert!(Plan::from_selection(&scan, &[ItemId(0)], &[]).is_err());
    }
}
