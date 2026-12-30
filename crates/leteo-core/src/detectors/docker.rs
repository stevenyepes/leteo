//! Docker's images, containers, volumes and build cache, as `docker system df`
//! reports them, plus its data root, `/var/lib/docker`.
//!
//! The daemon's data is shared between images, containers and volumes, so its
//! directory says nothing about what a prune would free. The detector asks
//! `docker system df` instead and lists one Item per kind of space it reports
//! as reclaimable, each removed by its own `docker … prune` command. Safety is
//! per Item, not per detector: build cache and dangling images regenerate, so
//! they are emerald; unused images (pulled again, so gone offline), stopped
//! containers (their writable layers and logs) and volumes (data) are the
//! user's call. None is ever pre-selected.
//!
//! It also claims `/var/lib/docker`, so the walk attributes the directory to
//! Docker rather than listing it as denied (D74). That Item is never removed
//! as a tree: its clean method is always the root prune, and when the probe
//! succeeds its Items replace it. When the probe neither succeeds nor meets a
//! root-only socket — `docker` missing, the daemon down, any other failure —
//! the walked data root is kept as a reading, so a tree left behind after
//! Docker was removed is still shown, but nothing offers to remove it (D104).
//!
//! The five Items measure what the daemon reports, which the walk may never
//! count, so like every Probe detector's output they are not subtracted from
//! `unclaimedBytes` (D103). The gated Item and the leftover reading carry the
//! walked size of `/var/lib/docker`, so those bytes are counted both in the
//! Containers total and in `unclaimedBytes`, which is accepted (D103, D104).
//!
//! The group-socket rule: when `docker` runs as the user — the socket is open
//! to the `docker` group, which is root-equivalent anyway — the prunes are
//! user-level commands, each an exact row of the Plan's allowlist (D106). Only
//! a socket the user may not open maps to the gated
//! [`DockerPrune`](PrivilegedOp::DockerPrune) run as root through polkit (D12).
//!
//! The probe and every prune run `/usr/bin/docker --host
//! unix:///var/run/docker.sock`. That socket is the rootful daemon whose data
//! root is `/var/lib/docker`, the path the Items are listed at. The docker CLI
//! takes `--host` over `DOCKER_HOST`, `DOCKER_CONTEXT` and the config's
//! `currentContext`, so neither the Scan nor a Run follows the environment to
//! a remote or rootless daemon, and both run the same binary (D107).

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::docker::{classify_failure, parse_system_df, DfKind, DfRow, Failure};
use crate::domain::{
    Category, CleanMethod, DeniedReason, HostContext, Item, PrivilegedOp, ProbeReading, Safety,
    Staleness,
};
use std::path::PathBuf;

/// Where the daemon keeps its data.
const DATA_ROOT: &str = "/var/lib/docker";

/// The docker binary the probe and every prune run.
const DOCKER: &str = "/usr/bin/docker";

/// The rootful daemon's socket, passed as `--host` to the probe and every
/// prune so neither follows `DOCKER_HOST` or a context (D107).
const HOST: &str = "unix:///var/run/docker.sock";

/// The probe: what the daemon could free, one tab-separated row per Type. The
/// `\t`s are real tabs; no shell is involved.
const ARGV: &[&str] = &[
    DOCKER,
    "--host",
    HOST,
    "system",
    "df",
    "--format",
    "{{.Type}}\t{{.TotalCount}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}",
];

/// The caution on the root prune.
const GATED_NOTE: &str = "The socket is root-only, so this runs as root through polkit. \
     It prunes the whole daemon's unused images, stopped containers, networks and build \
     cache. Volumes are kept.";

/// Claims `/var/lib/docker` and reads `docker system df` into up to five
/// Containers Items.
pub const DETECTOR: Detector = Detector {
    id: "docker",
    label: "Docker",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some(DATA_ROOT),
        read,
    },
    category: Category::Containers,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: prune_as_root,
    orphaned: never_orphaned,
    note: Some(GATED_NOTE),
};

/// One Item `docker system df` can yield, and the row it is read from.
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
const PRUNES: [Prune; 5] = [
    Prune {
        label: "Build cache",
        row: DfKind::BuildCache,
        sized: true,
        safety: Safety::Regenerates,
        argv: &[DOCKER, "--host", HOST, "builder", "prune", "-f"],
        note: None,
    },
    Prune {
        label: "Dangling images",
        row: DfKind::Images,
        sized: false,
        safety: Safety::Regenerates,
        argv: &[DOCKER, "--host", HOST, "image", "prune", "-f"],
        note: Some(
            "Counted in Unused images: docker system df does not size dangling images apart.",
        ),
    },
    Prune {
        label: "Unused images",
        row: DfKind::Images,
        sized: true,
        safety: Safety::YourCall,
        argv: &[DOCKER, "--host", HOST, "image", "prune", "-a", "-f"],
        note: Some("Pulled again when next needed, so not there offline."),
    },
    Prune {
        label: "Stopped containers",
        row: DfKind::Containers,
        sized: true,
        safety: Safety::YourCall,
        argv: &[DOCKER, "--host", HOST, "container", "prune", "-f"],
        note: Some("Their writable layers and logs are lost."),
    },
    Prune {
        label: "Volumes",
        row: DfKind::LocalVolumes,
        sized: true,
        safety: Safety::YourCall,
        argv: &[DOCKER, "--host", HOST, "volume", "prune", "-f"],
        note: Some(
            "Hold data. Only anonymous volumes are pruned, so less may be freed than shown.",
        ),
    },
];

/// The root prune of the whole daemon, never a removal of the tree: deleting
/// `/var/lib/docker` under a running daemon would corrupt it.
fn prune_as_root(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::Privileged {
        op: PrivilegedOp::DockerPrune { all: true },
    }
}

/// What the probe found. On success, one Item per [`PRUNES`] entry whose row
/// is reclaimable; the walk's Item at `/var/lib/docker` is dropped, since
/// those Items already account for what is in it. A socket the user may not
/// open is a denial, not an error: the Category lists the gated root prune,
/// sized as the walk measured the data root. Output that does not parse, any
/// other non-zero exit or any other failure is the Category's error; a missing
/// `docker` is no error. In those cases no Item is listed, and the walk's Item
/// at the data root, if any, is kept as a [`leftover`] reading.
fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    let error = match run {
        ProbeRun::Printed { stdout } => match parse_system_df(stdout) {
            Ok(rows) => {
                return Findings {
                    items: items_of(&rows),
                    ..Findings::default()
                }
            }
            Err(err) => Some(format!("could not read docker system df: {err}")),
        },
        ProbeRun::Exited { stderr, .. }
            if classify_failure(stderr) == Failure::SocketPermissionDenied =>
        {
            return Findings {
                items: vec![gated(&walked)],
                denied: Some(DeniedReason::PermissionDenied),
                ..Findings::default()
            };
        }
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

/// The Items `rows` yield, each with whether its size is complete.
fn items_of(rows: &[DfRow]) -> Vec<(Item, bool)> {
    PRUNES
        .iter()
        .filter_map(|p| {
            let reclaimable = rows.iter().find(|r| r.kind == p.row)?.reclaimable_bytes;
            (reclaimable > 0).then(|| (item(p, if p.sized { reclaimable } else { 0 }), p.sized))
        })
        .collect()
}

/// The size and completeness the walk measured at the data root, if it
/// claimed it.
fn data_root(walked: &[(Item, bool)]) -> Option<(u64, bool)> {
    walked
        .iter()
        .find(|(item, _)| item.path.as_os_str() == DATA_ROOT)
        .map(|(item, complete)| (item.size_bytes, *complete))
}

/// The data root the walk claimed, as a reading: a trace of a tree the probe
/// could not account for, such as one left behind after Docker was removed. A
/// reading has no clean method, so nothing here is plannable (D104). Its label
/// marks an incomplete size as a lower bound; a root-only tree is measured at
/// the directory's own blocks only (4096 bytes on ext4, 0 on btrfs), so the
/// label is then the only sign that the size is a lower bound.
fn leftover(walked: &[(Item, bool)]) -> Vec<ProbeReading> {
    data_root(walked)
        .map(|(size_bytes, complete)| ProbeReading {
            label: if complete {
                format!("Docker data root, {DATA_ROOT}")
            } else {
                format!("Docker data root, {DATA_ROOT} (could not be read in full)")
            },
            size_bytes,
        })
        .into_iter()
        .collect()
}

/// The root prune, with the size and completeness the walk measured at the
/// data root, or 0 and incomplete when it measured nothing there.
fn gated(walked: &[(Item, bool)]) -> (Item, bool) {
    let (size_bytes, complete) = data_root(walked).unwrap_or((0, false));
    let item = Item {
        path: PathBuf::from(DATA_ROOT),
        category: DETECTOR.category,
        safety: Safety::YourCall,
        clean: CleanMethod::Privileged {
            op: PrivilegedOp::DockerPrune { all: true },
        },
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: DETECTOR.id,
        label: DETECTOR.label,
        recurrence_tip: None,
        note: Some(GATED_NOTE),
        owner: None,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    };
    (item, complete)
}

fn item(p: &Prune, size_bytes: u64) -> Item {
    Item {
        path: PathBuf::from(DATA_ROOT),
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
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::scan::{category_result, known_roots};
    use crate::detectors::REGISTRY;
    use crate::domain::{
        CategoryResult, DirEvidence, ItemId, Plan, ProjectContext, ScanResult, Settings,
    };
    use std::path::Path;

    const SYSTEM_DF: &str = include_str!("../adapters/fixtures/docker-system-df.txt");
    const SYSTEM_DF_EMPTY: &str = include_str!("../adapters/fixtures/docker-system-df-empty.txt");
    const PERMISSION_DENIED: &str =
        include_str!("../adapters/fixtures/docker-permission-denied.txt");
    const PERMISSION_DENIED_API: &str =
        include_str!("../adapters/fixtures/docker-permission-denied-api.txt");
    const DAEMON_DOWN: &str = include_str!("../adapters/fixtures/docker-daemon-down.txt");
    const NOW: i64 = 1_800_000_000;

    fn printed(stdout: &str, walked: Vec<(Item, bool)>) -> Findings {
        read(
            ProbeRun::Printed { stdout },
            walked,
            &HostContext::default(),
        )
    }

    fn exited(stderr: &str, walked: Vec<(Item, bool)>) -> Findings {
        read(
            ProbeRun::Exited {
                stderr,
                message: "docker exited with status 1",
            },
            walked,
            &HostContext::default(),
        )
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

    /// The Item at the data root, as the walk claims it.
    fn walked(size_bytes: u64, complete: bool) -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(DATA_ROOT),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), size_bytes);
        (item, complete)
    }

    /// The reading a walked data root of `size_bytes` leaves, complete.
    fn trace(size_bytes: u64) -> Vec<ProbeReading> {
        vec![ProbeReading {
            label: "Docker data root, /var/lib/docker".into(),
            size_bytes,
        }]
    }

    fn not_installed(walked: Vec<(Item, bool)>) -> Findings {
        read(ProbeRun::NotInstalled, walked, &HostContext::default())
    }

    fn failed(walked: Vec<(Item, bool)>) -> Findings {
        read(
            ProbeRun::Failed {
                message: "docker timed out",
            },
            walked,
            &HostContext::default(),
        )
    }

    #[test]
    fn the_success_fixture_gives_five_containers_items_with_their_own_safety() {
        let found = printed(SYSTEM_DF, vec![]);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        let listed: Vec<_> = found
            .items
            .iter()
            .map(|(item, complete)| {
                assert_eq!(item.category, Category::Containers, "{}", item.label);
                assert_eq!(item.detector, "docker", "{}", item.label);
                assert_eq!(item.path, PathBuf::from("/var/lib/docker"));
                assert_eq!(item.staleness, Staleness::Unknown);
                assert!(!item.orphaned);
                assert_eq!(item.recurrence_tip, None);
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
                    "Build cache",
                    Safety::Regenerates,
                    vec![
                        "/usr/bin/docker",
                        "--host",
                        "unix:///var/run/docker.sock",
                        "builder",
                        "prune",
                        "-f",
                    ],
                    12_290,
                    true
                ),
                (
                    "Dangling images",
                    Safety::Regenerates,
                    vec![
                        "/usr/bin/docker",
                        "--host",
                        "unix:///var/run/docker.sock",
                        "image",
                        "prune",
                        "-f",
                    ],
                    0,
                    false
                ),
                (
                    "Unused images",
                    Safety::YourCall,
                    vec![
                        "/usr/bin/docker",
                        "--host",
                        "unix:///var/run/docker.sock",
                        "image",
                        "prune",
                        "-a",
                        "-f",
                    ],
                    2_345_000_000,
                    true
                ),
                (
                    "Stopped containers",
                    Safety::YourCall,
                    vec![
                        "/usr/bin/docker",
                        "--host",
                        "unix:///var/run/docker.sock",
                        "container",
                        "prune",
                        "-f",
                    ],
                    999,
                    true
                ),
                (
                    "Volumes",
                    Safety::YourCall,
                    vec![
                        "/usr/bin/docker",
                        "--host",
                        "unix:///var/run/docker.sock",
                        "volume",
                        "prune",
                        "-f",
                    ],
                    800_000_000,
                    true
                ),
            ]
        );
    }

    #[test]
    fn no_item_is_preselected_and_the_category_has_no_error_or_denial() {
        let result = result(printed(SYSTEM_DF, vec![]));
        assert_eq!(result.error, None);
        assert_eq!(result.denied, None);
        assert_eq!(result.items.len(), 5);
        for label in ["Volumes", "Unused images"] {
            assert!(
                result.items.iter().any(|i| i.item.label == label),
                "{label}"
            );
        }
        for scan_item in &result.items {
            assert!(!scan_item.preselected, "{}", scan_item.item.label);
            assert!(!scan_item.item.needs_root(), "{}", scan_item.item.label);
            assert!(
                !matches!(scan_item.item.clean, CleanMethod::Privileged { .. }),
                "{}",
                scan_item.item.label
            );
        }
    }

    #[test]
    fn every_docker_item_of_the_success_fixture_is_plannable() {
        let items: Vec<Item> = printed(SYSTEM_DF, vec![])
            .items
            .into_iter()
            .map(|(item, _)| item)
            .collect();
        assert_eq!(items.len(), 5);
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let ids: Vec<ItemId> = scan.items().map(|(id, _)| id).collect();
        for (id, item) in scan.items() {
            assert!(
                Plan::from_selection(&scan, &[id], &[]).is_ok(),
                "{}: {:?}",
                item.label,
                item.clean
            );
        }
        let all = Plan::from_selection(&scan, &ids, &[]).map(|plan| plan.steps().len());
        assert_eq!(all, Ok(5));
    }

    #[test]
    fn the_walk_item_is_dropped_when_the_probe_succeeds() {
        let found = printed(SYSTEM_DF, vec![walked(4096, true)]);
        assert_eq!(found.items.len(), 5);
        assert!(found
            .items
            .iter()
            .all(|(item, _)| !matches!(item.clean, CleanMethod::Privileged { .. })));
    }

    #[test]
    fn dangling_images_are_listed_only_when_images_are_reclaimable() {
        let stdout = "Images\t3\t3\t1GB\t0B (0%)\nBuild Cache\t1\t0\t5kB\t5kB\n";
        let found = printed(stdout, vec![]);
        let labels: Vec<_> = found.items.iter().map(|(item, _)| item.label).collect();
        assert_eq!(labels, ["Build cache"]);
    }

    #[test]
    fn an_empty_daemon_gives_no_items_and_no_error() {
        let found = printed(SYSTEM_DF_EMPTY, vec![walked(4096, true)]);
        assert_eq!(found, Findings::default());
    }

    #[test]
    fn output_that_does_not_parse_is_an_error_with_no_items() {
        let found = printed("Images\t12\t3\n", vec![walked(4096, true)]);
        assert_eq!(found.items, []);
        assert_eq!(found.denied, None);
        assert_eq!(found.readings, trace(4096));
        let error = found.error.expect("an error");
        assert!(
            error.starts_with("could not read docker system df: "),
            "{error}"
        );
    }

    #[test]
    fn a_root_only_socket_is_a_denial_with_the_gated_prune() {
        for stderr in [PERMISSION_DENIED, PERMISSION_DENIED_API] {
            let result = result(exited(stderr, vec![]));
            assert_eq!(result.denied, Some(DeniedReason::PermissionDenied));
            assert_eq!(result.error, None);
            assert_eq!(result.items.len(), 1, "{:?}", result.items);
            let scan_item = &result.items[0];
            let item = &scan_item.item;
            assert_eq!(item.path, PathBuf::from("/var/lib/docker"));
            assert_eq!(
                item.clean,
                CleanMethod::Privileged {
                    op: PrivilegedOp::DockerPrune { all: true }
                }
            );
            assert_eq!(item.safety, Safety::YourCall);
            assert!(item.needs_root());
            assert!(!scan_item.preselected);
            assert_eq!(item.label, "Docker");
            assert_eq!(item.note, Some(GATED_NOTE));
            assert_eq!(item.detector, "docker");
            assert_eq!(item.category, Category::Containers);
            assert_eq!(item.staleness, Staleness::Unknown);
            assert!(!item.orphaned);
        }
    }

    #[test]
    fn the_gated_prune_takes_the_walks_size_of_the_data_root() {
        for stderr in [PERMISSION_DENIED, PERMISSION_DENIED_API] {
            let found = exited(stderr, vec![walked(4096, false)]);
            let sizes: Vec<_> = found
                .items
                .iter()
                .map(|(item, complete)| (item.size_bytes, *complete))
                .collect();
            assert_eq!(sizes, [(4096, false)]);
        }
    }

    #[test]
    fn the_gated_prune_is_unsized_when_the_walk_measured_nothing() {
        let found = exited(PERMISSION_DENIED, vec![]);
        let sizes: Vec<_> = found
            .items
            .iter()
            .map(|(item, complete)| (item.size_bytes, *complete))
            .collect();
        assert_eq!(sizes, [(0, false)]);
    }

    #[test]
    fn a_daemon_that_is_down_is_an_error_not_a_denial() {
        let result = result(exited(DAEMON_DOWN, vec![walked(4096, true)]));
        assert_eq!(result.denied, None);
        assert_eq!(result.error.as_deref(), Some("docker exited with status 1"));
        assert!(result.items.is_empty(), "{:?}", result.items);
        assert_eq!(result.readings, trace(4096));
    }

    #[test]
    fn only_the_socket_wordings_are_a_denial() {
        let found = exited(
            "open /home/ana/.docker/config.json: permission denied",
            vec![walked(4096, true)],
        );
        assert_eq!(found.denied, None);
        assert!(found.error.is_some());
        assert_eq!(found.items, []);
        assert_eq!(found.readings, trace(4096));
    }

    #[test]
    fn a_failed_probe_is_the_categorys_error() {
        let exited = exited(
            "Cannot connect to the Docker daemon",
            vec![walked(4096, true)],
        );
        assert_eq!(
            exited,
            Findings {
                readings: trace(4096),
                error: Some("docker exited with status 1".into()),
                ..Findings::default()
            }
        );
        assert_eq!(
            failed(vec![walked(4096, true)]),
            Findings {
                readings: trace(4096),
                error: Some("docker timed out".into()),
                ..Findings::default()
            }
        );
    }

    #[test]
    fn a_missing_docker_finds_nothing() {
        assert_eq!(not_installed(vec![]), Findings::default());
        let result = result(not_installed(vec![walked(4096, true)]));
        assert!(result.items.is_empty());
        assert_eq!(result.error, None);
        assert_eq!(result.denied, None);
    }

    #[test]
    fn a_probe_that_does_not_succeed_keeps_the_data_root_as_a_reading() {
        let cases = [
            (
                "unparsable",
                printed("Images\t12\t3\n", vec![walked(4096, true)]),
                true,
            ),
            (
                "daemon down",
                exited(DAEMON_DOWN, vec![walked(4096, true)]),
                true,
            ),
            (
                "config file",
                exited(
                    "open /home/ana/.docker/config.json: permission denied",
                    vec![walked(4096, true)],
                ),
                true,
            ),
            ("failed", failed(vec![walked(4096, true)]), true),
            (
                "not installed",
                not_installed(vec![walked(4096, true)]),
                false,
            ),
        ];
        for (case, found, has_error) in cases {
            assert_eq!(found.items, [], "{case}");
            assert_eq!(found.denied, None, "{case}");
            assert_eq!(found.error.is_some(), has_error, "{case}");
            assert_eq!(found.readings, trace(4096), "{case}");
        }
    }

    #[test]
    fn an_unread_data_root_is_labelled_a_lower_bound() {
        let found = not_installed(vec![walked(0, false)]);
        assert_eq!(
            found.readings,
            [ProbeReading {
                label: "Docker data root, /var/lib/docker (could not be read in full)".into(),
                size_bytes: 0,
            }]
        );
        assert_eq!(found.items, []);
    }

    #[test]
    fn with_no_walked_data_root_a_failed_probe_leaves_no_reading() {
        for found in [
            printed("Images\t12\t3\n", vec![]),
            exited(DAEMON_DOWN, vec![]),
            failed(vec![]),
            not_installed(vec![]),
        ] {
            assert_eq!(found.readings, [], "{found:?}");
            assert_eq!(found.items, [], "{found:?}");
        }
    }

    #[test]
    fn the_leftover_reading_counts_in_the_total_and_is_never_an_item() {
        for found in [
            not_installed(vec![walked(4096, true)]),
            failed(vec![walked(4096, true)]),
        ] {
            let result = result(found);
            assert!(result.items.is_empty(), "{:?}", result.items);
            assert_eq!(result.readings, trace(4096));
            assert_eq!(result.total_bytes, 4096);
            assert_eq!(result.denied, None);
        }
    }

    #[test]
    fn the_probe_runs_docker_system_df_without_a_shell() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("docker is a probe");
        };
        assert_eq!(&argv[3..6], ["system", "df", "--format"]);
        assert_eq!(argv[6].matches('\t').count(), 4);
        assert_eq!(argv.len(), 7);
        assert_eq!(claims, Some("/var/lib/docker"));
    }

    #[test]
    fn the_probe_and_every_prune_target_the_rootful_daemon_by_one_binary() {
        let pinned = ["/usr/bin/docker", "--host", "unix:///var/run/docker.sock"];
        let Signature::Probe { argv: probe, .. } = DETECTOR.signature else {
            panic!("docker is a probe");
        };
        assert_eq!(&probe[..3], pinned);
        let found = printed(SYSTEM_DF, vec![]);
        assert_eq!(found.items.len(), 5);
        for (item, _) in &found.items {
            assert_eq!(&argv(item)[..3], pinned, "{}", item.label);
        }
    }

    #[test]
    fn claims_only_the_docker_data_root() {
        assert!(matches_at(&DETECTOR, "/var/lib/docker"));
        for path in ["/var/lib", "/var/lib/docker/overlay2", "/var/lib/dockerd"] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_scan_from_root_claims_var_lib_docker_whole_and_nothing_beside_it() {
        let tree = Tree::new("/")
            .file("var/lib/docker/overlay2/x/blob", 700)
            .file("var/lib/other/blob", 50);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let docker: Vec<_> = items.iter().filter(|i| i.detector == "docker").collect();
        assert_eq!(docker.len(), 1, "{items:?}");
        assert_eq!(docker[0].path, PathBuf::from("/var/lib/docker"));
        assert_eq!(docker[0].size_bytes, 700);
        assert_eq!(
            docker[0].clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::DockerPrune { all: true }
            }
        );
        assert!(
            items.iter().all(|i| !i.path.starts_with("/var/lib/other")),
            "{items:?}"
        );
    }

    #[test]
    fn a_symlinked_data_root_is_not_claimed_so_the_probe_does_not_run() {
        let tree = Tree::new("/")
            .file("data/docker/overlay2/x/blob", 700)
            .symlink("var/lib/docker", "data/docker");
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let docker: Vec<(Item, bool)> = items
            .into_iter()
            .filter(|i| i.detector == "docker")
            .map(|i| (i, true))
            .collect();
        assert!(docker.is_empty(), "{docker:?}");
        assert!(!crate::detectors::scan::probe_runs(&DETECTOR, &docker));
    }

    #[test]
    fn a_rescan_starts_from_the_data_root() {
        let roots = known_roots(&DETECTOR, Path::new(HOME), &HostContext::default());
        assert_eq!(roots.exact, [PathBuf::from("/var/lib/docker")]);
        assert!(roots.patterns.is_empty());
    }

    #[test]
    fn the_claim_is_pruned_as_root_and_never_removed_as_a_tree() {
        let (item, _) = walked(4096, true);
        assert_eq!(
            item.clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::DockerPrune { all: true }
            }
        );
        assert!(!matches!(item.clean, CleanMethod::RemoveTree { .. }));
        assert!(item.needs_root());
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.note, Some(GATED_NOTE));
    }
}
