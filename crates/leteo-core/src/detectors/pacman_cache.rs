//! pacman's package cache, `/var/cache/pacman/pkg`, trimmed by `paccache`.
//!
//! The cache holds every version pacman ever downloaded, but only the files
//! beyond the newest version of each package are what a trim frees. The walk
//! alone cannot tell them apart, so the detector is a Probe: it claims the
//! directory, lists its files with `find` (names and 512-byte blocks, one
//! level, never crossing a filesystem or following a symlink) and sizes the
//! one Item at what [`reclaimable`] counts in that listing. When the listing
//! cannot be read, the Item keeps the walk's size of the whole directory and
//! says so in its note.
//!
//! The Item is always the Gate [`PaccacheTrim`](PrivilegedOp::PaccacheTrim)
//! `{ keep: 1, keep_uninstalled: 0 }`, run as root through polkit (D12). Its
//! size does not count the second pass, which removes every cached version of
//! uninstalled packages: file names cannot tell which are installed. The
//! Reconciliation reports what the Run actually freed.
//!
//! `paccache` ships in pacman-contrib, not pacman. On a host without it the
//! Item is still listed, but it is [`unavailable`](Item::unavailable), with a
//! hint to install pacman-contrib, so it is never pre-selected or planned.

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::pacman::{listing, reclaimable};
use crate::domain::{Category, CleanMethod, HostContext, Item, PrivilegedOp, Safety, Staleness};
use std::path::PathBuf;

/// Where pacman keeps the packages it downloads.
const CACHE_DIR: &str = "/var/cache/pacman/pkg";

/// The probe: each regular file directly in the cache, as its name and its
/// 512-byte blocks. The `\t` and `\n` are real characters; no shell is
/// involved.
const ARGV: &[&str] = &[
    "/usr/bin/find",
    CACHE_DIR,
    "-xdev",
    "-mindepth",
    "1",
    "-maxdepth",
    "1",
    "-type",
    "f",
    "-printf",
    "%f\t%b\n",
];

/// The note on an Item sized as the whole directory.
const WHOLE_DIR_NOTE: &str = "The file names could not be read, so this is the size of the \
     whole cache directory. paccache keeps the newest version of each installed package, so \
     less is usually freed; the Reconciliation shows how much.";

/// Why the Item cannot be selected on a host without `paccache`.
const PACCACHE_MISSING_HINT: &str = "paccache is not installed. Install pacman-contrib to trim \
     the pacman cache.";

/// The trim every Item of this detector is cleaned with.
const TRIM: PrivilegedOp = PrivilegedOp::PaccacheTrim {
    keep: 1,
    keep_uninstalled: 0,
};

/// Claims `/var/cache/pacman/pkg` and sizes it at the older package versions
/// a `paccache` trim removes.
pub const DETECTOR: Detector = Detector {
    id: "pacman-cache",
    label: "pacman cache",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some(CACHE_DIR),
        read,
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: trim,
    orphaned: never_orphaned,
    note: None,
};

/// The `paccache` trim, never a removal of the tree.
fn trim(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::Privileged { op: TRIM }
}

/// What the probe found: one Item at the cache when the walk claimed it, none
/// otherwise. A listing that parses sizes it at what [`reclaimable`] counts;
/// output that does not parse, a non-zero exit or any other failure keeps the
/// walk's size of the whole directory, with [`WHOLE_DIR_NOTE`]. A failure is
/// said on the Item, not as the Category's error.
fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, host: &HostContext) -> Findings {
    let Some((size_bytes, complete)) = walked
        .iter()
        .find(|(item, _)| item.path.as_os_str() == CACHE_DIR)
        .map(|(item, complete)| (item.size_bytes, *complete))
    else {
        return Findings::default();
    };
    let listed = match run {
        ProbeRun::Printed { stdout } => listing(stdout).ok(),
        ProbeRun::Exited { .. } | ProbeRun::Failed { .. } | ProbeRun::NotInstalled => None,
    };
    let (size_bytes, complete, note) = match listed {
        Some(files) => (reclaimable(&files), true, None),
        None => (size_bytes, complete, Some(WHOLE_DIR_NOTE)),
    };
    Findings {
        items: vec![(item(size_bytes, note, host), complete)],
        ..Findings::default()
    }
}

fn item(size_bytes: u64, note: Option<&'static str>, host: &HostContext) -> Item {
    Item {
        path: PathBuf::from(CACHE_DIR),
        category: DETECTOR.category,
        safety: DETECTOR.safety,
        clean: CleanMethod::Privileged { op: TRIM },
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: DETECTOR.id,
        label: DETECTOR.label,
        recurrence_tip: None,
        note,
        owner: None,
        unavailable: (!host.has_command("paccache")).then_some(PACCACHE_MISSING_HINT),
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
    use crate::domain::{DirEvidence, ProjectContext, Settings};
    use std::collections::BTreeSet;
    use std::path::Path;

    const LISTING: &str = include_str!("../adapters/fixtures/pacman-pkg-listing.txt");
    const MALFORMED: &str = include_str!("../adapters/fixtures/pacman-pkg-listing-malformed.txt");
    const WALKED_BYTES: u64 = 250_000_000;

    /// The two nodejs-lts-iron versions older than 20.11.1, in the fixture.
    const OLDER_BLOCKS: u64 = 61_000 + 61_208;

    fn host(commands: &[&str]) -> HostContext {
        HostContext {
            commands: BTreeSet::from_iter(commands.iter().map(|c| c.to_string())),
            ..HostContext::default()
        }
    }

    /// The Item at the cache, as the walk claims it.
    fn walked(size_bytes: u64, complete: bool) -> Vec<(Item, bool)> {
        let dir = DirEvidence {
            path: PathBuf::from(CACHE_DIR),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), size_bytes);
        vec![(item, complete)]
    }

    /// The single Item `run` gives over a complete walk of [`WALKED_BYTES`],
    /// on a host with `paccache`.
    fn only_item(run: ProbeRun<'_>) -> (Item, bool) {
        let found = read(run, walked(WALKED_BYTES, true), &host(&["paccache"]));
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert!(found.readings.is_empty());
        let [only] = <[_; 1]>::try_from(found.items).expect("one Item");
        only
    }

    fn failures() -> [ProbeRun<'static>; 4] {
        [
            ProbeRun::Printed { stdout: MALFORMED },
            ProbeRun::Exited {
                stderr: "find: '/var/cache/pacman/pkg': Permission denied",
                message: "find exited with status 1",
            },
            ProbeRun::Failed {
                message: "find timed out",
            },
            ProbeRun::NotInstalled,
        ]
    }

    #[test]
    fn the_listing_sizes_the_item_at_the_older_versions_only() {
        let (item, complete) = only_item(ProbeRun::Printed { stdout: LISTING });
        assert_eq!(item.path, PathBuf::from("/var/cache/pacman/pkg"));
        assert_eq!(item.size_bytes, OLDER_BLOCKS * 512);
        assert_eq!(item.note, None);
        assert!(complete);
    }

    #[test]
    fn a_listing_that_cannot_be_read_keeps_the_walked_size_with_the_whole_dir_note() {
        for run in failures() {
            let (item, complete) = only_item(run);
            assert_eq!(item.size_bytes, WALKED_BYTES, "{run:?}");
            assert_eq!(item.note, Some(WHOLE_DIR_NOTE), "{run:?}");
            assert!(complete, "{run:?}");
        }
    }

    #[test]
    fn the_whole_dir_fallback_keeps_an_incomplete_walk_incomplete() {
        let found = read(
            ProbeRun::NotInstalled,
            walked(WALKED_BYTES, false),
            &host(&["paccache"]),
        );
        assert_eq!(found.items.len(), 1);
        assert!(!found.items[0].1);
    }

    #[test]
    fn the_whole_dir_note_does_not_promise_an_exact_figure() {
        assert!(WHOLE_DIR_NOTE.contains("whole cache directory"));
        assert!(WHOLE_DIR_NOTE.contains("less is usually freed"));
    }

    #[test]
    fn an_empty_walk_gives_no_item() {
        let runs = [ProbeRun::Printed { stdout: LISTING }]
            .into_iter()
            .chain(failures());
        for run in runs {
            let found = read(run, vec![], &host(&["paccache"]));
            assert!(found.items.is_empty(), "{run:?}");
            assert!(found.readings.is_empty(), "{run:?}");
            assert_eq!(found.error, None, "{run:?}");
        }
    }

    #[test]
    fn the_item_is_the_paccache_gate_whose_shown_command_is_the_ops_argvs() {
        let runs = [ProbeRun::Printed { stdout: LISTING }]
            .into_iter()
            .chain(failures());
        for run in runs {
            let (item, complete) = only_item(run);
            assert_eq!(
                item.clean,
                CleanMethod::Privileged {
                    op: PrivilegedOp::PaccacheTrim {
                        keep: 1,
                        keep_uninstalled: 0
                    }
                },
                "{run:?}"
            );
            assert!(item.clean.needs_root(), "{run:?}");
            assert_eq!(item.category, Category::PackageCaches);
            assert_eq!(item.safety, Safety::Regenerates);
            assert_eq!(item.detector, "pacman-cache");
            assert_eq!(item.label, "pacman cache");

            let shown = item.clean.display();
            let joined = TRIM
                .commands()
                .iter()
                .map(|argv| argv.join(" "))
                .collect::<Vec<_>>()
                .join(" && ");
            assert_eq!(shown, joined, "{run:?}");
            assert!(shown.starts_with(&TRIM.command().join(" ")), "{run:?}");

            let r = category_result(
                DETECTOR.id,
                DETECTOR.category,
                DETECTOR.label,
                Findings {
                    items: vec![(item, complete)],
                    ..Findings::default()
                },
                0,
                &Settings::default(),
            );
            assert_eq!(r.items.len(), 1);
            assert_eq!(r.items[0].command, shown, "{run:?}");
        }
    }

    #[test]
    fn without_paccache_the_item_is_unavailable_with_a_pacman_contrib_hint() {
        assert!(PACCACHE_MISSING_HINT.contains("pacman-contrib"));
        for (commands, want) in [
            (&[][..], Some(PACCACHE_MISSING_HINT)),
            (&["find", "pacman"][..], Some(PACCACHE_MISSING_HINT)),
            (&["paccache"][..], None),
        ] {
            let runs = [ProbeRun::Printed { stdout: LISTING }]
                .into_iter()
                .chain(failures());
            for run in runs {
                let found = read(run, walked(WALKED_BYTES, true), &host(commands));
                let item = &found.items[0].0;
                assert_eq!(item.unavailable, want, "{commands:?} {run:?}");
                assert_eq!(
                    item.clean,
                    CleanMethod::Privileged { op: TRIM },
                    "{commands:?} {run:?}"
                );
            }
        }
    }

    #[test]
    fn an_unavailable_item_is_never_preselected() {
        let found = read(
            ProbeRun::Printed { stdout: LISTING },
            walked(WALKED_BYTES, true),
            &host(&[]),
        );
        let r = category_result(
            DETECTOR.id,
            DETECTOR.category,
            DETECTOR.label,
            found,
            0,
            &Settings::default(),
        );
        assert!(!r.items[0].preselected);
    }

    #[test]
    fn the_probe_lists_one_level_without_a_shell_or_following_symlinks() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("pacman-cache is a Probe");
        };
        assert_eq!(claims, Some("/var/cache/pacman/pkg"));
        assert_eq!(argv[0], "/usr/bin/find");
        assert_eq!(argv[1], "/var/cache/pacman/pkg");
        assert!(argv.contains(&"-xdev"));
        assert!(argv.windows(2).any(|w| w == ["-maxdepth", "1"]));
        assert!(argv.windows(2).any(|w| w == ["-printf", "%f\t%b\n"]));
        for flag in ["-L", "-follow", "-H"] {
            assert!(!argv.contains(&flag), "{flag}");
        }
    }

    #[test]
    fn claims_only_the_pacman_cache() {
        assert!(matches_at(&DETECTOR, "/var/cache/pacman/pkg"));
        for path in [
            "/var/cache/pacman",
            "/var/cache/pacman/pkg/download-x",
            "/var/cache/pacman/pkgs",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_scan_from_root_claims_the_cache_whole_as_the_paccache_gate() {
        let tree = Tree::new("/")
            .file("var/cache/pacman/pkg/zstd-1.5.6-1-x86_64.pkg.tar.zst", 700)
            .file("var/cache/other/blob", 50);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let pacman: Vec<_> = items
            .iter()
            .filter(|i| i.detector == "pacman-cache")
            .collect();
        assert_eq!(pacman.len(), 1, "{items:?}");
        assert_eq!(pacman[0].path, PathBuf::from("/var/cache/pacman/pkg"));
        assert_eq!(pacman[0].size_bytes, 700);
        assert_eq!(pacman[0].clean, CleanMethod::Privileged { op: TRIM });
    }
}
