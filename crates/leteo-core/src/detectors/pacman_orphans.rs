//! Orphan pacman packages: installed as dependencies, needed by nothing now.
//!
//! The probe is `pacman -Qdti`, the `-Qi` block of every orphan, so one
//! command gives both the names `pacman -Qdtq` would list and each one's
//! `Installed Size` (D220). pacman exits 1 with no output when there are no
//! orphans, which is no error.
//!
//! One Item per package, each the user's call and never pre-selected: an
//! orphan may be an optional dependency kept on purpose, so the user opts in
//! package by package. Each is removed by its own gated
//! [`RemoveOrphans`](PrivilegedOp::RemoveOrphans), and the helper re-checks
//! the name against `pacman -Qdtq` before root runs it.
//!
//! Selection is keyed by path, so each Item is listed at its entry in
//! pacman's local database, `/var/lib/pacman/local/<name>-<version>`. The path
//! only names the package: nothing removes it directly, pacman does. The
//! detector claims `/var/lib/pacman/local`, which ties the probe to the Volume
//! holding it (D105); the walked directory is never an Item.

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::pacman::{package_info, PackageInfo};
use crate::domain::{
    is_unsafe_display_char, Category, CleanMethod, HostContext, Item, PrivilegedOp, Safety,
    Staleness,
};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// pacman's local database: one directory per installed package.
const LOCAL_DB: &str = "/var/lib/pacman/local";

/// The probe: the `-Qi` block of every orphan.
const ARGV: &[&str] = &["/usr/bin/pacman", "-Qdti"];

/// Why an orphan is listed, and why it is not pre-selected.
const NOTE: &str = "Pulled in as a dependency and no longer required. An optional dependency \
     you kept on purpose is listed too.";

/// Claims `/var/lib/pacman/local` and reads `pacman -Qdti` into one System &
/// apps Item per orphan package.
pub const DETECTOR: Detector = Detector {
    id: "pacman-orphans",
    label: "Orphan package",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some(LOCAL_DB),
        read,
    },
    category: Category::SystemApps,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: no_packages,
    orphaned: never_orphaned,
    note: Some(NOTE),
};

/// The claimed database is never removed: its clean method names no package,
/// which the Plan refuses as an invalid op, so it fails closed. `read` drops
/// it anyway.
fn no_packages(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::Privileged {
        op: PrivilegedOp::RemoveOrphans { packages: vec![] },
    }
}

/// What the probe found. Printed output is one Item per orphan block; output
/// that does not parse is the Category's error. An exit with nothing on stderr
/// is pacman saying there are no orphans. Any other exit or failure is the
/// Category's error, and a missing pacman is nothing. The walked database is
/// always dropped.
fn read(run: ProbeRun<'_>, _walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    let error = match run {
        ProbeRun::Printed { stdout } => match package_info(stdout) {
            Ok(info) => {
                let names = info.iter().map(|p| p.name.clone()).collect();
                return Findings {
                    items: orphan_items(&names, &info),
                    ..Findings::default()
                };
            }
            Err(err) => Some(format!("could not read pacman -Qdti: {err}")),
        },
        ProbeRun::Exited { stderr, .. } if stderr.trim().is_empty() => None,
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => {
            Some(message.to_string())
        }
        ProbeRun::NotInstalled => None,
    };
    Findings {
        error,
        ..Findings::default()
    }
}

/// One Item per name in `names` with a block in `info`, each with whether its
/// size is complete. A name [`PrivilegedOp::validate`] refuses is skipped, and
/// so is a package whose version is empty or holds `/` or a character unsafe
/// to display, since it could not name one database entry.
pub fn orphan_items(names: &BTreeSet<String>, info: &[PackageInfo]) -> Vec<(Item, bool)> {
    names
        .iter()
        .filter_map(|name| {
            let package = info.iter().find(|p| p.name == *name)?;
            let op = PrivilegedOp::RemoveOrphans {
                packages: vec![name.clone()],
            };
            let version = &package.version;
            let bad_version = version.is_empty()
                || version.contains('/')
                || version.chars().any(is_unsafe_display_char);
            if op.validate().is_err() || bad_version {
                return None;
            }
            let item = Item {
                path: PathBuf::from(LOCAL_DB).join(format!("{name}-{version}")),
                category: DETECTOR.category,
                safety: Safety::YourCall,
                clean: CleanMethod::Privileged { op },
                size_bytes: package.installed_bytes.unwrap_or(0),
                staleness: Staleness::Unknown,
                orphaned: false,
                project: None,
                detector: DETECTOR.id,
                label: DETECTOR.label,
                recurrence_tip: None,
                note: Some(NOTE),
                owner: None,
                unavailable: None,
                toolchain: None,
                snapshot: None,
                game: None,
                agent_worktree: None,
            };
            Some((item, package.installed_bytes.is_some()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::pacman::orphans;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::scan::category_result;
    use crate::detectors::REGISTRY;
    use crate::domain::{
        preselected, CategoryResult, DirEvidence, HostContext, ItemId, Plan, PlanError,
        ProjectContext, ScanResult, Settings,
    };
    use std::path::Path;

    const QDTQ: &str = include_str!("../adapters/fixtures/pacman-qdtq.txt");
    const QI: &str = include_str!("../adapters/fixtures/pacman-qi.txt");
    const QI_LOCALISED: &str = include_str!("../adapters/fixtures/pacman-qi-localised.txt");
    const NOW: i64 = 1_800_000_000;

    fn printed(stdout: &str) -> Findings {
        read(
            ProbeRun::Printed { stdout },
            vec![walked()],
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

    /// The Item at the database, as the walk claims it.
    fn walked() -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(LOCAL_DB),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), 4096),
            true,
        )
    }

    fn from_fixtures() -> Vec<(Item, bool)> {
        let info = package_info(QI).expect("the -Qi fixture parses");
        orphan_items(&orphans(QDTQ), &info)
    }

    fn info(name: &str, version: &str) -> PackageInfo {
        PackageInfo {
            name: name.to_string(),
            version: version.to_string(),
            installed_bytes: Some(1024),
        }
    }

    #[test]
    fn the_fixtures_give_one_your_call_item_per_orphan_removed_by_name() {
        let listed: Vec<_> = from_fixtures()
            .into_iter()
            .map(|(item, complete)| {
                assert_eq!(item.category, Category::SystemApps);
                assert_eq!(item.safety, Safety::YourCall);
                assert_eq!(item.detector, "pacman-orphans");
                assert_eq!(item.label, "Orphan package");
                assert_eq!(item.staleness, Staleness::Unknown);
                assert!(!item.orphaned);
                assert!(item.needs_root());
                assert_eq!(item.note, Some(NOTE));
                let CleanMethod::Privileged { op } = &item.clean else {
                    panic!("{:?} is not gated", item.path);
                };
                assert_eq!(item.clean.display(), op.command().join(" "));
                (
                    item.path.to_string_lossy().into_owned(),
                    item.size_bytes,
                    complete,
                    op.clone(),
                    item.clean.display(),
                )
            })
            .collect();
        let remove = |name: &str| PrivilegedOp::RemoveOrphans {
            packages: vec![name.to_string()],
        };
        assert_eq!(
            listed,
            [
                (
                    "/var/lib/pacman/local/gtk+-1.2.10-15".to_string(),
                    512,
                    true,
                    remove("gtk+"),
                    "/usr/bin/pacman -Rn --noconfirm -- gtk+".to_string(),
                ),
                (
                    "/var/lib/pacman/local/libfoo-1.2.3-1".to_string(),
                    1_572_864,
                    true,
                    remove("libfoo"),
                    "/usr/bin/pacman -Rn --noconfirm -- libfoo".to_string(),
                ),
                (
                    "/var/lib/pacman/local/python-bar-0.9.1-3".to_string(),
                    250_265,
                    true,
                    remove("python-bar"),
                    "/usr/bin/pacman -Rn --noconfirm -- python-bar".to_string(),
                ),
            ]
        );
    }

    #[test]
    fn the_probe_output_gives_the_same_items_and_drops_the_walked_database() {
        let found = printed(QI);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert_eq!(found.readings, []);
        assert_eq!(found.items, from_fixtures());
        assert!(found
            .items
            .iter()
            .all(|(item, _)| item.path != Path::new(LOCAL_DB)));
    }

    #[test]
    fn no_orphan_item_is_preselected() {
        let result = result(printed(QI));
        assert_eq!(result.error, None);
        assert_eq!(result.items.len(), 3);
        let eager = Settings {
            stale_after_days: 0,
            ..Settings::default()
        };
        for scan_item in &result.items {
            assert!(!scan_item.preselected, "{:?}", scan_item.item.path);
            assert!(
                !preselected(&scan_item.item, NOW, &eager),
                "{:?}",
                scan_item.item.path
            );
        }
    }

    #[test]
    fn each_orphan_is_selectable_by_its_path_and_plans_as_its_own_gate() {
        let items: Vec<Item> = from_fixtures().into_iter().map(|(i, _)| i).collect();
        let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let ids = scan.ids_of(&paths).expect("every path is one Item's");
        assert_eq!(ids.len(), 3);
        let plan = Plan::from_selection(&scan, &ids, &[]).expect("plans");
        assert_eq!(plan.steps().len(), 3);
        assert!(plan.steps().iter().all(|s| s.needs_root()));
    }

    #[test]
    fn no_orphans_is_an_exit_with_nothing_on_stderr_and_no_error() {
        let found = read(
            ProbeRun::Exited {
                stderr: "",
                message: "pacman exited with status 1",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(found, Findings::default());
        assert_eq!(printed(""), Findings::default());
    }

    #[test]
    fn any_other_failure_is_the_categorys_error_with_no_items() {
        let exited = read(
            ProbeRun::Exited {
                stderr: "error: could not open database",
                message: "pacman exited with status 1",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(
            exited,
            Findings {
                error: Some("pacman exited with status 1".into()),
                ..Findings::default()
            }
        );
        let failed = read(
            ProbeRun::Failed {
                message: "pacman timed out",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(failed.error.as_deref(), Some("pacman timed out"));
        assert_eq!(failed.items, []);
        let unparsed = printed("Name : a\ngarbage\n");
        assert_eq!(unparsed.items, []);
        let error = unparsed.error.expect("an error");
        assert!(
            error.starts_with("could not read pacman -Qdti: "),
            "{error}"
        );
    }

    #[test]
    fn a_missing_pacman_finds_nothing() {
        assert_eq!(
            read(
                ProbeRun::NotInstalled,
                vec![walked()],
                &HostContext::default()
            ),
            Findings::default()
        );
    }

    #[test]
    fn a_block_without_a_size_lists_the_package_at_an_incomplete_size() {
        let found = printed("Name : libfoo\nVersion : 1.2.3-1\n");
        assert_eq!(found.error, None);
        let sizes: Vec<_> = found
            .items
            .iter()
            .map(|(item, complete)| (item.path.clone(), item.size_bytes, *complete))
            .collect();
        assert_eq!(
            sizes,
            [(
                PathBuf::from("/var/lib/pacman/local/libfoo-1.2.3-1"),
                0,
                false
            )]
        );
    }

    #[test]
    fn translated_labels_are_the_categorys_error_and_list_nothing() {
        let found = printed(QI_LOCALISED);
        assert!(found.items.is_empty());
        assert_eq!(
            found.error.as_deref(),
            Some(
                "could not read pacman -Qdti: pacman -Qi line 1: \
                 a package without a name and version"
            )
        );
    }

    #[test]
    fn the_repository_a_package_was_installed_from_is_never_its_name() {
        let qi = "Installed From : extra\nName : libfoo\nVersion : 1.2.3-1\n";
        let paths: Vec<_> = printed(qi).items.into_iter().map(|(i, _)| i.path).collect();
        assert_eq!(
            paths,
            [PathBuf::from("/var/lib/pacman/local/libfoo-1.2.3-1")]
        );
    }

    #[test]
    fn a_name_or_version_that_could_reach_root_or_another_path_is_dropped() {
        let names: BTreeSet<String> = ["-Rdd", ".hidden", "Upper", "ok", "slash", "ctl", "empty"]
            .iter()
            .map(|n| n.to_string())
            .collect();
        let info = [
            info("-Rdd", "1-1"),
            info(".hidden", "1-1"),
            info("Upper", "1-1"),
            info("ok", "1-1"),
            info("slash", "1/../../x"),
            info("ctl", "1\u{202E}1"),
            info("empty", ""),
        ];
        let paths: Vec<_> = orphan_items(&names, &info)
            .into_iter()
            .map(|(item, _)| item.path)
            .collect();
        assert_eq!(paths, [PathBuf::from("/var/lib/pacman/local/ok-1-1")]);
    }

    #[test]
    fn a_name_without_a_block_is_dropped() {
        let names = BTreeSet::from(["a".to_string(), "b".to_string()]);
        let items = orphan_items(&names, &[info("b", "2-1")]);
        let labels: Vec<_> = items.iter().map(|(item, _)| item.clean.display()).collect();
        assert_eq!(labels, ["/usr/bin/pacman -Rn --noconfirm -- b"]);
    }

    #[test]
    fn the_probe_lists_and_never_removes() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("pacman-orphans is a probe");
        };
        assert_eq!(argv, ["/usr/bin/pacman", "-Qdti"]);
        assert!(Path::new(argv[0]).is_absolute());
        assert!(!argv.iter().any(|a| a.starts_with("-R")));
        assert_eq!(claims, Some("/var/lib/pacman/local"));
    }

    #[test]
    fn the_walked_database_fails_closed_in_a_plan() {
        let (item, _) = walked();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        assert!(matches!(
            Plan::from_selection(&scan, &[ItemId(0)], &[]),
            Err(PlanError::InvalidOp { .. })
        ));
    }

    #[test]
    fn claims_only_the_local_database() {
        assert!(matches_at(&DETECTOR, "/var/lib/pacman/local"));
        for path in [
            "/var/lib/pacman",
            "/var/lib/pacman/local/libfoo-1.2.3-1",
            "/var/lib/pacman/sync",
            "/var/cache/pacman/pkg",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_scan_from_root_claims_the_local_database_whole_and_nothing_beside_it() {
        let tree = Tree::new("/")
            .file("var/lib/pacman/local/libfoo-1.2.3-1/desc", 300)
            .file("var/lib/pacman/sync/core.db", 50);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let ours: Vec<_> = items
            .iter()
            .filter(|i| i.detector == "pacman-orphans")
            .collect();
        assert_eq!(ours.len(), 1, "{items:?}");
        assert_eq!(ours[0].path, PathBuf::from("/var/lib/pacman/local"));
        assert_eq!(ours[0].size_bytes, 300);
        assert!(
            items
                .iter()
                .all(|i| !i.path.starts_with("/var/lib/pacman/sync")),
            "{items:?}"
        );
    }
}
