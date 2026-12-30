//! Unused Flatpak runtimes in the user's own installation,
//! `~/.local/share/flatpak`.
//!
//! The probe lists the installation's runtimes, `flatpak list --user
//! --runtime`. Only flatpak knows which of them no installed app needs, and
//! `flatpak uninstall --unused` has no dry run, so the probe never runs it
//! (D221). When the installation has any runtime, one Item stands for "the
//! unused ones", unsized: what it frees is known only after the Run. It is
//! emerald, since flatpak pulls a runtime again when an app needs it, and
//! never pre-selected, since its staleness is unknown.
//!
//! The clean is user-level, `flatpak uninstall --user --unused -y`, an exact
//! row of the Plan's allowlist. The system installation is
//! [`flatpak_system`](super::flatpak_system), gated.
//!
//! The detector claims the installation's directory, which ties the probe to
//! the Volume holding it (D105) and lists the Item there. The walked directory
//! holds the installed apps too, so it is never an Item itself.

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::flatpak::parse_runtimes;
use crate::domain::{Category, CleanMethod, HostContext, Item, Safety, Staleness};

/// The probe: the user installation's runtimes, tab-separated.
const ARGV: &[&str] = &[
    "/usr/bin/flatpak",
    "list",
    "--user",
    "--runtime",
    "--columns=application,branch,size",
];

/// The clean: every runtime of the user installation that nothing uses.
const UNINSTALL: &[&str] = &["/usr/bin/flatpak", "uninstall", "--user", "--unused", "-y"];

/// The caution on every unused-runtimes Item, user or system.
pub(super) const NOTE: &str = "Flatpak decides which runtimes no installed app needs and has \
     no dry run, so what is freed is known only after the Run. Unused runtimes are pulled again \
     when an app needs them.";

/// Claims `~/.local/share/flatpak` and reads its runtimes into one System &
/// apps Item for the unused ones.
pub const DETECTOR: Detector = Detector {
    id: "flatpak-user",
    label: "Unused Flatpak runtimes",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some("~/.local/share/flatpak"),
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
    CleanMethod::ToolCommand {
        argv: UNINSTALL.iter().map(|a| a.to_string()).collect(),
    }
}

fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    read_runtimes(run, &walked, &DETECTOR, uninstall())
}

/// What a `flatpak list --runtime` probe found, for `detector`. With at least
/// one runtime listed, one Item at the walked installation's path, removed by
/// `clean`, at 0 bytes and an incomplete size. No runtime, a missing flatpak
/// or no walked path is nothing. Output that does not parse, or any exit or
/// failure, is the Category's error. The walked directory is always dropped.
pub(super) fn read_runtimes(
    run: ProbeRun<'_>,
    walked: &[(Item, bool)],
    detector: &'static Detector,
    clean: CleanMethod,
) -> Findings {
    let error = match run {
        ProbeRun::Printed { stdout } => match parse_runtimes(stdout) {
            Ok(runtimes) => {
                let items = walked
                    .first()
                    .filter(|_| !runtimes.is_empty())
                    .map(|(installation, _)| (unused(installation, detector, clean), false))
                    .into_iter()
                    .collect();
                return Findings {
                    items,
                    ..Findings::default()
                };
            }
            Err(err) => Some(format!("could not read flatpak list: {err}")),
        },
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

/// The unused runtimes of the installation `walked` claimed, unsized.
fn unused(walked: &Item, detector: &'static Detector, clean: CleanMethod) -> Item {
    Item {
        path: walked.path.clone(),
        category: detector.category,
        safety: detector.safety,
        clean,
        size_bytes: 0,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: detector.id,
        label: detector.label,
        recurrence_tip: None,
        note: Some(NOTE),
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
    use crate::detectors::scan::category_result;
    use crate::detectors::REGISTRY;
    use crate::domain::{
        DirEvidence, HostContext, ItemId, Plan, PlanError, ProjectContext, ScanResult, Settings,
    };
    use std::path::{Path, PathBuf};

    const USER: &str = include_str!("../adapters/fixtures/flatpak-list-user-runtimes.txt");
    const INSTALLATION: &str = "/home/ana/.local/share/flatpak";

    /// The installation, as the walk claims it.
    fn walked() -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(INSTALLATION),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), 2_000_000_000),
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
    fn the_user_fixture_gives_one_user_level_uninstall_of_the_unused() {
        let found = printed(USER);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert_eq!(found.readings, []);
        assert_eq!(found.items.len(), 1, "{:?}", found.items);
        let (item, complete) = &found.items[0];
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: ["/usr/bin/flatpak", "uninstall", "--user", "--unused", "-y"]
                    .map(String::from)
                    .to_vec()
            }
        );
        assert!(!item.needs_root());
        assert_eq!(item.path, PathBuf::from(INSTALLATION));
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.detector, "flatpak-user");
        assert_eq!(item.label, "Unused Flatpak runtimes");
        assert_eq!(item.note, Some(NOTE));
        assert_eq!((item.size_bytes, *complete), (0, false));
    }

    #[test]
    fn the_user_item_plans_as_a_user_command_and_is_not_preselected() {
        let found = printed(USER);
        let items: Vec<Item> = found.items.iter().map(|(i, _)| i.clone()).collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let plan = Plan::from_selection(&scan, &[ItemId(0)], &[]).expect("plans");
        assert_eq!(plan.steps().len(), 1);
        assert!(!plan.steps()[0].needs_root());

        let result = category_result(
            DETECTOR.id,
            DETECTOR.category,
            DETECTOR.label,
            found,
            1_800_000_000,
            &Settings::default(),
        );
        assert!(result.items.iter().all(|i| !i.preselected));
    }

    #[test]
    fn the_walked_installation_is_the_same_listed_uninstall() {
        let (item, _) = walked();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        assert!(Plan::from_selection(&scan, &[ItemId(0)], &[]).is_ok());
        let widened = CleanMethod::ToolCommand {
            argv: [UNINSTALL, &["--delete-data"]]
                .concat()
                .iter()
                .map(|a| a.to_string())
                .collect(),
        };
        let (mut item, _) = walked();
        item.clean = widened;
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        assert!(matches!(
            Plan::from_selection(&scan, &[ItemId(0)], &[]),
            Err(PlanError::UnlistedProgram { .. })
        ));
    }

    #[test]
    fn no_runtime_no_flatpak_or_no_walked_installation_lists_nothing() {
        assert_eq!(printed(""), Findings::default());
        assert_eq!(printed("\n"), Findings::default());
        assert_eq!(
            read(
                ProbeRun::NotInstalled,
                vec![walked()],
                &HostContext::default()
            ),
            Findings::default()
        );
        assert_eq!(
            read(
                ProbeRun::Printed { stdout: USER },
                vec![],
                &HostContext::default()
            ),
            Findings::default()
        );
    }

    #[test]
    fn a_failure_is_the_categorys_error_with_no_items() {
        let exited = read(
            ProbeRun::Exited {
                stderr: "error: no such option",
                message: "flatpak exited with status 1",
            },
            vec![walked()],
            &HostContext::default(),
        );
        assert_eq!(
            exited.error.as_deref(),
            Some("flatpak exited with status 1")
        );
        assert_eq!(exited.items, []);
        let unparsed = printed("org.gnome.Platform 46\n");
        assert_eq!(unparsed.items, []);
        let error = unparsed.error.expect("an error");
        assert!(
            error.starts_with("could not read flatpak list: "),
            "{error}"
        );
    }

    #[test]
    fn the_probe_lists_and_never_uninstalls() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("flatpak-user is a probe");
        };
        assert_eq!(argv, ARGV);
        assert!(Path::new(argv[0]).is_absolute());
        assert!(!argv.contains(&"uninstall"));
        assert!(argv.contains(&"--user"));
        assert_eq!(claims, Some("~/.local/share/flatpak"));
    }

    #[test]
    fn claims_only_the_user_installation() {
        assert!(matches_at(&DETECTOR, INSTALLATION));
        for path in [
            "/home/ana/.local/share",
            "/home/ana/.local/share/flatpak/runtime",
            "/var/lib/flatpak",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn the_installation_goes_to_flatpak_user_over_a_cachedir_tag() {
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
        let tree = Tree::new(HOME)
            .file_with(".local/share/flatpak/CACHEDIR.TAG", tag)
            .file(".local/share/flatpak/repo/blob", 10);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let at: Vec<_> = items
            .iter()
            .filter(|i| i.path == Path::new(INSTALLATION))
            .map(|i| i.detector)
            .collect();
        assert_eq!(at, ["flatpak-user"], "{items:?}");
        let without: &'static [Detector] =
            Box::leak(Box::new([crate::detectors::cachedir_tag::DETECTOR]));
        let tagged = tree.scan(
            without,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        assert!(
            tagged.iter().any(|i| i.path == Path::new(INSTALLATION)),
            "the tag alone claims it: {tagged:?}"
        );
    }

    #[test]
    fn a_scan_of_home_claims_the_installation_whole_and_nothing_inside_it() {
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
        let tree = Tree::new(HOME)
            .file(
                ".local/share/flatpak/runtime/org.gnome.Platform/x/blob",
                900,
            )
            .file_with(
                ".local/share/flatpak/runtime/org.gnome.Platform/x/files/fontconfig/CACHEDIR.TAG",
                tag,
            )
            .file(".local/share/other/blob", 50);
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
        assert_eq!(inside[0].detector, "flatpak-user");
        assert_eq!(inside[0].path, PathBuf::from(INSTALLATION));
    }
}
