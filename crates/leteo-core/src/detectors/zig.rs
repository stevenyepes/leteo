//! Zig: the global cache, `~/.cache/zig`, and each project's `.zig-cache/`,
//! the legacy `zig-cache/` and `zig-out/`, beside a `build.zig`.
//!
//! `zig build` fetches the global cache again and writes the project's cache
//! and install prefix on the next build, so every Item regenerates. A binary
//! the user runs from `zig-out/bin` is gone until then, so that Item says so.
//! Zig has no clean command, so every Item is removed with `rm` (D283).
//! `ZIG_GLOBAL_CACHE_DIR` is not read: only the default path is claimed.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// The project file whose presence beside a directory makes it a Zig
/// project's.
const BUILD_ZIG: &str = "build.zig";

/// When a project's output was last written: the newest of its child
/// directories, read from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims the global cache, `~/.cache/zig`, as one Item. Its specificity
/// beats `cachedir-tag`, and being claimed keeps it out of the `~/.cache`
/// remainder.
pub const GLOBAL_CACHE: Detector = Detector {
    id: "zig-global-cache",
    label: "Zig global cache",
    signature: Signature::KnownPath {
        path: "~/.cache/zig",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `.zig-cache/` beside a `build.zig`.
pub const ZIG_CACHE: Detector = Detector {
    id: "zig-cache",
    label: "Zig build cache",
    signature: Signature::MarkerBeside {
        dir_name: ".zig-cache",
        marker: BUILD_ZIG,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: NEWEST_CHILD_DIR,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `zig-cache/`, the name Zig used before 0.13, beside a
/// `build.zig`.
pub const ZIG_CACHE_LEGACY: Detector = Detector {
    id: "zig-cache-legacy",
    label: "Zig build cache (legacy)",
    signature: Signature::MarkerBeside {
        dir_name: "zig-cache",
        marker: BUILD_ZIG,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: NEWEST_CHILD_DIR,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `zig-out/`, the default install prefix, beside a `build.zig`.
pub const ZIG_OUT: Detector = Detector {
    id: "zig-out",
    label: "Zig build output",
    signature: Signature::MarkerBeside {
        dir_name: "zig-out",
        marker: BUILD_ZIG,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: NEWEST_CHILD_DIR,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some("Binaries run from zig-out are gone until the next zig build."),
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::detectors::Candidate;
    use crate::domain::{
        CleanMethod, DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const GLOBAL: &str = "/home/ana/.cache/zig";
    const PROJ: &str = "/home/ana/code/app";

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    /// The project directory, holding each `(name, kind)` entry.
    fn proj(entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.into(),
                    kind,
                })
                .collect(),
            ..dir(PROJ)
        }
    }

    fn matches_beside(detector: &Detector, path: &str, parent: &DirEvidence) -> bool {
        let (dir, project, host) = (dir(path), ProjectContext::default(), HostContext::default());
        detector.matches(&Candidate {
            dir: &dir,
            parent: Some(parent),
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    const PROJECT_DIRS: [(&Detector, &str); 3] = [
        (&ZIG_CACHE, "/home/ana/code/app/.zig-cache"),
        (&ZIG_CACHE_LEGACY, "/home/ana/code/app/zig-cache"),
        (&ZIG_OUT, "/home/ana/code/app/zig-out"),
    ];

    #[test]
    fn claims_only_the_default_global_cache() {
        assert!(matches_at(&GLOBAL_CACHE, GLOBAL));
        for path in [
            "/home/ana/.cache/zig/p",
            "/home/ana/.cache/zig/o",
            "/home/ana/.cache",
            "/home/ana/.zig",
            "/home/bea/.cache/zig",
        ] {
            assert!(!matches_at(&GLOBAL_CACHE, path), "{path}");
        }
    }

    #[test]
    fn project_dirs_are_claimed_beside_a_build_zig() {
        let build = proj(&[(BUILD_ZIG, EntryKind::File)]);
        for (detector, path) in PROJECT_DIRS {
            assert!(matches_beside(detector, path, &build), "{path}");
            // Each claims only its own name.
            for (other, other_path) in PROJECT_DIRS {
                if other.id != detector.id {
                    assert!(!matches_beside(detector, other_path, &build), "{path}");
                }
            }
            assert!(!matches_beside(detector, "/home/ana/code/app/src", &build));
        }
    }

    #[test]
    fn project_dirs_are_refused_without_a_regular_build_zig() {
        for parent in [
            proj(&[]),
            proj(&[("build.zig.zon", EntryKind::File)]),
            proj(&[(BUILD_ZIG, EntryKind::Symlink)]),
            proj(&[(BUILD_ZIG, EntryKind::Dir)]),
        ] {
            for (detector, path) in PROJECT_DIRS {
                assert!(!matches_beside(detector, path, &parent), "{path}");
            }
        }
        for (detector, path) in PROJECT_DIRS {
            assert!(!matches_at(detector, path), "{path}");
        }
    }

    #[test]
    fn project_dirs_regenerate_and_are_removed_as_one_tree() {
        let build = proj(&[(BUILD_ZIG, EntryKind::File)]);
        for (detector, path) in PROJECT_DIRS {
            let evidence = DirEvidence {
                dir_mtimes: BTreeMap::from([("o".into(), 500), ("z".into(), 200)]),
                ..dir(path)
            };
            let item = item_beside(detector, &evidence, &build, &HostContext::default(), 10);
            assert_eq!(item.detector, detector.id);
            assert_eq!(item.category, Category::BuildArtifacts, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert!(!item.orphaned, "{path}");
            assert_eq!(
                item.staleness,
                Staleness::EvidenceMtime {
                    file: "o".into(),
                    at: 500
                }
            );
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
        let out = item_beside(
            &ZIG_OUT,
            &dir("/home/ana/code/app/zig-out"),
            &build,
            &HostContext::default(),
            1,
        );
        assert!(out.note.is_some_and(|n| n.contains("zig build")));
    }

    #[test]
    fn the_global_cache_regenerates_and_is_removed_as_one_tree() {
        let item = item_at(&GLOBAL_CACHE, &dir(GLOBAL), &HostContext::default(), 10);
        assert_eq!(item.detector, "zig-global-cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(GLOBAL)
            }
        );
    }
}
