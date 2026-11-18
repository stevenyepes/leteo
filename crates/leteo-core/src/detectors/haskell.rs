//! Haskell: Stack's and Cabal's caches under home, and each project's
//! `.stack-work/` beside a `stack.yaml` and `dist-newstyle/` beside a
//! `*.cabal` or `cabal.project`.
//!
//! Stack fetches `~/.stack/snapshots` and `~/.stack/indices` again, Cabal
//! rebuilds its store, `~/.cabal/store` or `~/.local/state/cabal/store`, and
//! the next build writes both project directories, so those Items regenerate.
//! `~/.stack/programs` holds the GHC installs Stack downloaded. Stack
//! downloads one again only when a project's resolver asks for it, so whether
//! each is still needed is the user's call, and the Item is never
//! pre-selected.
//!
//! `~/.stack` and `~/.cabal` themselves are never claimed: they also hold
//! `config.yaml`, `global-project/` and `config`, which the user wrote and
//! nothing regenerates. Every Item is removed with `rm` (D283).
//! `STACK_ROOT`, `STACK_XDG` and `CABAL_DIR` are not read: only the default
//! paths are claimed.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, EntryKind, Safety};

/// The extension of a Cabal package description.
const CABAL_EXTENSION: &str = ".cabal";

/// The Cabal project file, which may stand in for a package description.
const CABAL_PROJECT: &str = "cabal.project";

/// When a project's output was last written: the newest of its child
/// directories, read from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims a `.stack-work/` beside a `stack.yaml`.
pub const STACK_WORK: Detector = Detector {
    id: "stack-work",
    label: "Stack build output",
    signature: Signature::MarkerBeside {
        dir_name: ".stack-work",
        marker: "stack.yaml",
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

/// Claims a `dist-newstyle/` beside a `*.cabal` or a `cabal.project`.
pub const DIST_NEWSTYLE: Detector = Detector {
    id: "cabal-dist-newstyle",
    label: "Cabal build output",
    signature: Signature::DirNamed {
        dir_name: "dist-newstyle",
        accept: beside_cabal_project,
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

/// Claims `~/.stack/programs`, the GHC installs Stack downloaded, as one
/// Item, the user's call.
pub const STACK_PROGRAMS: Detector = Detector {
    id: "stack-programs",
    label: "Stack GHC installs",
    signature: Signature::KnownPath {
        path: "~/.stack/programs",
    },
    category: Category::PackageCaches,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some(
        "Holds the GHC versions Stack downloaded; Stack downloads one again when a project needs it.",
    ),
};

/// Claims Stack's snapshot and package index caches, each as one Item.
pub const STACK_CACHE: Detector = Detector {
    id: "stack-cache",
    label: "Stack package cache",
    signature: Signature::PathPattern {
        patterns: &["~/.stack/snapshots", "~/.stack/indices"],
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

/// Claims the Cabal store, at its legacy or its XDG location, as one Item.
pub const CABAL_STORE: Detector = Detector {
    id: "cabal-store",
    label: "Cabal package store",
    signature: Signature::PathPattern {
        patterns: &["~/.cabal/store", "~/.local/state/cabal/store"],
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

/// Whether the candidate's parent holds a regular `*.cabal` (with a name
/// before the extension) or `cabal.project` (a symlink or a directory does
/// not count), and the parent is not home: a stray package file in home
/// must never turn `~/dist-newstyle` into a pre-selected Item.
fn beside_cabal_project(c: &Candidate<'_>) -> bool {
    c.parent.is_some_and(|p| {
        p.path != c.home
            && (p.has_file(CABAL_PROJECT)
                || p.entries.iter().any(|e| {
                    e.kind == EntryKind::File
                        && e.name.len() > CABAL_EXTENSION.len()
                        && e.name.ends_with(CABAL_EXTENSION)
                }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::domain::{
        preselected, CleanMethod, DirEvidence, Entry, HostContext, ProjectContext, Settings,
        Staleness,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const PROJ: &str = "/home/ana/code/app";

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    /// `path`, holding one entry `name` of `kind`.
    fn holding(path: &str, name: &str, kind: EntryKind) -> DirEvidence {
        DirEvidence {
            entries: vec![Entry {
                name: name.into(),
                kind,
            }],
            ..dir(path)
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

    #[test]
    fn stack_work_is_claimed_only_beside_a_regular_stack_yaml() {
        let path = format!("{PROJ}/.stack-work");
        assert!(matches_beside(
            &STACK_WORK,
            &path,
            &holding(PROJ, "stack.yaml", EntryKind::File)
        ));
        for parent in [
            dir(PROJ),
            holding(PROJ, "stack.yaml.lock", EntryKind::File),
            holding(PROJ, "app.cabal", EntryKind::File),
            holding(PROJ, "stack.yaml", EntryKind::Symlink),
            holding(PROJ, "stack.yaml", EntryKind::Dir),
        ] {
            assert!(!matches_beside(&STACK_WORK, &path, &parent));
        }
        assert!(!matches_at(&STACK_WORK, &path));
        assert!(!matches_beside(
            &STACK_WORK,
            &format!("{PROJ}/dist-newstyle"),
            &holding(PROJ, "stack.yaml", EntryKind::File)
        ));
    }

    #[test]
    fn dist_newstyle_is_claimed_beside_a_cabal_file_or_project() {
        let path = format!("{PROJ}/dist-newstyle");
        for marker in ["app.cabal", CABAL_PROJECT] {
            let parent = holding(PROJ, marker, EntryKind::File);
            assert!(matches_beside(&DIST_NEWSTYLE, &path, &parent), "{marker}");
            assert!(!matches_beside(
                &DIST_NEWSTYLE,
                &format!("{PROJ}/dist"),
                &parent
            ));
        }
    }

    #[test]
    fn dist_newstyle_is_refused_without_a_regular_marker_or_in_home() {
        let path = format!("{PROJ}/dist-newstyle");
        for parent in [
            dir(PROJ),
            holding(PROJ, ".cabal", EntryKind::File),
            holding(PROJ, "app.cabal.bak", EntryKind::File),
            holding(PROJ, "cabal.project.local", EntryKind::File),
            holding(PROJ, "app.cabal", EntryKind::Symlink),
            holding(PROJ, "app.cabal", EntryKind::Dir),
            holding(PROJ, CABAL_PROJECT, EntryKind::Symlink),
            holding(PROJ, CABAL_PROJECT, EntryKind::Dir),
        ] {
            assert!(!matches_beside(&DIST_NEWSTYLE, &path, &parent));
        }
        assert!(!matches_at(&DIST_NEWSTYLE, &path));
        for marker in ["x.cabal", CABAL_PROJECT] {
            let home = holding(HOME, marker, EntryKind::File);
            assert!(!matches_beside(
                &DIST_NEWSTYLE,
                "/home/ana/dist-newstyle",
                &home
            ));
        }
    }

    #[test]
    fn home_caches_are_claimed_at_their_exact_paths() {
        let cases: [(&Detector, &[&str]); 3] = [
            (&STACK_PROGRAMS, &["/home/ana/.stack/programs"]),
            (
                &STACK_CACHE,
                &["/home/ana/.stack/snapshots", "/home/ana/.stack/indices"],
            ),
            (
                &CABAL_STORE,
                &[
                    "/home/ana/.cabal/store",
                    "/home/ana/.local/state/cabal/store",
                ],
            ),
        ];
        for (detector, paths) in cases {
            for path in paths {
                assert!(matches_at(detector, path), "{path}");
                assert!(!matches_at(detector, &format!("{path}/x")), "{path}");
                let other_user = path.replace("/home/ana", "/home/bea");
                assert!(!matches_at(detector, &other_user), "{other_user}");
            }
        }
    }

    #[test]
    fn the_stack_and_cabal_roots_are_never_claimed() {
        for path in [
            "/home/ana/.stack",
            "/home/ana/.stack/global-project",
            "/home/ana/.stack/pantry",
            "/home/ana/.cabal",
            "/home/ana/.cabal/packages",
            "/home/ana/.local/state/cabal",
        ] {
            for detector in [&STACK_PROGRAMS, &STACK_CACHE, &CABAL_STORE] {
                assert!(!matches_at(detector, path), "{path}");
            }
        }
    }

    #[test]
    fn stack_programs_is_the_users_call_and_never_preselected() {
        let item = item_at(
            &STACK_PROGRAMS,
            &dir("/home/ana/.stack/programs"),
            &HostContext::default(),
            10,
        );
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::YourCall);
        assert!(item.note.is_some_and(|n| n.contains("GHC")));
        assert!(!preselected(&item, 1_800_000_000, &Settings::default()));
    }

    #[test]
    fn every_other_item_regenerates_and_is_removed_as_one_tree() {
        let stack = holding(PROJ, "stack.yaml", EntryKind::File);
        let cabal = holding(PROJ, "app.cabal", EntryKind::File);
        let cases = [
            (&STACK_WORK, "/home/ana/code/app/.stack-work", &stack),
            (&DIST_NEWSTYLE, "/home/ana/code/app/dist-newstyle", &cabal),
        ];
        for (detector, path, parent) in cases {
            let evidence = DirEvidence {
                dir_mtimes: BTreeMap::from([("a".into(), 100), ("b".into(), 300)]),
                ..dir(path)
            };
            let item = item_beside(detector, &evidence, parent, &HostContext::default(), 10);
            assert_eq!(item.detector, detector.id);
            assert_eq!(item.category, Category::BuildArtifacts, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert_eq!(
                item.staleness,
                Staleness::EvidenceMtime {
                    file: "b".into(),
                    at: 300
                }
            );
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
        for (detector, path) in [
            (&STACK_CACHE, "/home/ana/.stack/snapshots"),
            (&STACK_CACHE, "/home/ana/.stack/indices"),
            (&CABAL_STORE, "/home/ana/.cabal/store"),
            (&CABAL_STORE, "/home/ana/.local/state/cabal/store"),
            (&STACK_PROGRAMS, "/home/ana/.stack/programs"),
        ] {
            let item = item_at(detector, &dir(path), &HostContext::default(), 10);
            assert_eq!(item.category, Category::PackageCaches, "{path}");
            assert_eq!(item.staleness, Staleness::Unknown, "{path}");
            assert!(!item.orphaned, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
            if detector.id != STACK_PROGRAMS.id {
                assert_eq!(item.safety, Safety::Regenerates, "{path}");
            }
        }
    }
}
