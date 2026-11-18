//! Unused Flatpak runtimes in the system-wide installation,
//! `/var/lib/flatpak`.
//!
//! Read as [`flatpak_user`](super::flatpak_user) reads the user installation,
//! from `flatpak list --system --runtime`, into one unsized, emerald Item for
//! the unused runtimes (D221). The system installation belongs to root, so the
//! clean is the gated
//! [`FlatpakUninstallUnused`](PrivilegedOp::FlatpakUninstallUnused), run
//! through polkit.

use super::flatpak_user::{read_runtimes, NOTE};
use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, HostContext, Item, PrivilegedOp, Safety};

/// The probe: the system installation's runtimes, tab-separated.
const ARGV: &[&str] = &[
    "/usr/bin/flatpak",
    "list",
    "--system",
    "--runtime",
    "--columns=application,branch,size",
];

/// Claims `/var/lib/flatpak` and reads its runtimes into one gated System &
/// apps Item for the unused ones.
pub const DETECTOR: Detector = Detector {
    id: "flatpak-system",
    label: "Unused Flatpak runtimes",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some("/var/lib/flatpak"),
        read,
    },
    category: Category::SystemApps,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: uninstall_unused,
    orphaned: never_orphaned,
    note: Some(NOTE),
};

fn uninstall_unused(_: &Candidate<'_>) -> CleanMethod {
    uninstall()
}

fn uninstall() -> CleanMethod {
    CleanMethod::Privileged {
        op: PrivilegedOp::FlatpakUninstallUnused,
    }
}

fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    read_runtimes(run, &walked, &DETECTOR, uninstall())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::REGISTRY;
    use crate::domain::{DirEvidence, HostContext, ItemId, Plan, ProjectContext, ScanResult};
    use std::path::{Path, PathBuf};

    const SYSTEM: &str = include_str!("../adapters/fixtures/flatpak-list-system-runtimes.txt");
    const INSTALLATION: &str = "/var/lib/flatpak";

    /// The installation, as the walk claims it.
    fn walked() -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(INSTALLATION),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), 3_000_000_000),
            true,
        )
    }

    fn printed(stdout: &str) -> Findings {
        read(
            ProbeRun::Printed { stdout },
            vec![walked()],
            &HostContext::default(),
        )
    }

    #[test]
    fn the_system_fixture_gives_one_gated_uninstall_of_the_unused() {
        let found = printed(SYSTEM);
        assert_eq!(found.error, None);
        assert_eq!(found.items.len(), 1, "{:?}", found.items);
        let (item, complete) = &found.items[0];
        assert_eq!(
            item.clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::FlatpakUninstallUnused
            }
        );
        assert!(item.needs_root());
        assert_eq!(
            item.clean.display(),
            "/usr/bin/flatpak uninstall --system --unused --noninteractive"
        );
        assert_eq!(item.path, PathBuf::from(INSTALLATION));
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.detector, "flatpak-system");
        assert_eq!(item.label, "Unused Flatpak runtimes");
        assert_eq!((item.size_bytes, *complete), (0, false));
    }

    #[test]
    fn the_system_item_plans_as_a_gate() {
        let items: Vec<Item> = printed(SYSTEM).items.into_iter().map(|(i, _)| i).collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let plan = Plan::from_selection(&scan, &[ItemId(0)], &[]).expect("plans");
        assert_eq!(plan.steps().len(), 1);
        assert!(plan.steps()[0].needs_root());
    }

    #[test]
    fn no_runtime_or_no_flatpak_lists_nothing_and_a_failure_is_an_error() {
        assert_eq!(printed(""), Findings::default());
        assert_eq!(
            read(
                ProbeRun::NotInstalled,
                vec![walked()],
                &HostContext::default()
            ),
            Findings::default()
        );
        let failed = read(
            ProbeRun::Failed {
                message: "flatpak timed out",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(failed.error.as_deref(), Some("flatpak timed out"));
        assert_eq!(failed.items, []);
    }

    #[test]
    fn the_probe_lists_and_never_uninstalls() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("flatpak-system is a probe");
        };
        assert_eq!(argv, ARGV);
        assert!(Path::new(argv[0]).is_absolute());
        assert!(!argv.contains(&"uninstall"));
        assert!(argv.contains(&"--system"));
        assert_eq!(claims, Some("/var/lib/flatpak"));
    }

    #[test]
    fn claims_only_the_system_installation() {
        assert!(matches_at(&DETECTOR, INSTALLATION));
        for path in [
            "/var/lib",
            "/var/lib/flatpak/runtime",
            "/home/ana/.local/share/flatpak",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_scan_from_root_claims_the_installation_whole_and_nothing_inside_it() {
        let tree = Tree::new("/")
            .file("var/lib/flatpak/runtime/org.kde.Platform/x/blob", 900)
            .file("var/lib/other/blob", 50);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let inside: Vec<_> = items
            .iter()
            .filter(|i| i.path.starts_with(INSTALLATION))
            .collect();
        assert_eq!(inside.len(), 1, "{items:?}");
        assert_eq!(inside[0].detector, "flatpak-system");
        assert_eq!(inside[0].path, PathBuf::from(INSTALLATION));
        assert_eq!(inside[0].size_bytes, 900);
    }
}
