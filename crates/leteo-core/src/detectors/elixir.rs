//! Elixir: Hex's package cache, `~/.hex/packages`, Mix's home, `~/.mix`, and
//! each project's `_build/` and `deps/` beside a `mix.exs`.
//!
//! `mix deps.get` fetches the packages and `deps/` again and the next
//! `mix compile` writes `_build/`, so every Item regenerates. Removing
//! `~/.mix` also removes Hex, Rebar and any archive or escript installed with
//! `mix archive.install` or `mix escript.install`; Mix offers to reinstall Hex
//! and Rebar, but not the rest, so that Item says so.
//!
//! `~/.hex` itself is never claimed: its `hex.config` holds the user's Hex API
//! key, which nothing regenerates (D283). Every Item is removed with `rm`,
//! never `mix clean --deps`: that runs inside the project, and needs it to
//! load and its dependencies to compile. `MIX_HOME`, `MIX_XDG` and
//! `HEX_HOME` are not read: only the default paths are claimed.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// The project file whose presence beside a directory makes it a Mix
/// project's.
const MIX_EXS: &str = "mix.exs";

/// When a project's output was last written: the newest of its child
/// directories, read from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims a `_build/` beside a `mix.exs`.
pub const BUILD: Detector = Detector {
    id: "mix-build",
    label: "Mix build output",
    signature: Signature::MarkerBeside {
        dir_name: "_build",
        marker: MIX_EXS,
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

/// Claims a `deps/` beside a `mix.exs`.
pub const DEPS: Detector = Detector {
    id: "mix-deps",
    label: "Mix dependencies",
    signature: Signature::MarkerBeside {
        dir_name: "deps",
        marker: MIX_EXS,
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

/// Claims Hex's package tarball cache, `~/.hex/packages`, as one Item.
pub const HEX: Detector = Detector {
    id: "hex-cache",
    label: "Hex package cache",
    signature: Signature::KnownPath {
        path: "~/.hex/packages",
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

/// Claims Mix's home, `~/.mix`, as one Item.
pub const MIX: Detector = Detector {
    id: "mix-home",
    label: "Mix archives and tools",
    signature: Signature::KnownPath { path: "~/.mix" },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some("Also removes Hex, Rebar and the archives and escripts installed with mix."),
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

    const PROJ: &str = "/home/ana/code/app";

    const PROJECT_DIRS: [(&Detector, &str); 2] = [
        (&BUILD, "/home/ana/code/app/_build"),
        (&DEPS, "/home/ana/code/app/deps"),
    ];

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
    fn project_dirs_are_claimed_beside_a_mix_exs() {
        let mix = holding(PROJ, MIX_EXS, EntryKind::File);
        for (detector, path) in PROJECT_DIRS {
            assert!(matches_beside(detector, path, &mix), "{path}");
            assert!(!matches_beside(detector, "/home/ana/code/app/lib", &mix));
        }
        assert!(!matches_beside(&BUILD, "/home/ana/code/app/deps", &mix));
        assert!(!matches_beside(&DEPS, "/home/ana/code/app/_build", &mix));
    }

    #[test]
    fn project_dirs_are_refused_without_a_regular_mix_exs() {
        for parent in [
            dir(PROJ),
            holding(PROJ, "mix.lock", EntryKind::File),
            holding(PROJ, "rebar.config", EntryKind::File),
            holding(PROJ, "package.json", EntryKind::File),
            holding(PROJ, MIX_EXS, EntryKind::Symlink),
            holding(PROJ, MIX_EXS, EntryKind::Dir),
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
    fn caches_are_claimed_at_their_exact_paths() {
        assert!(matches_at(&HEX, "/home/ana/.hex/packages"));
        assert!(matches_at(&MIX, "/home/ana/.mix"));
        for path in [
            "/home/ana/.hex",
            "/home/ana/.hex/packages/hexpm",
            "/home/bea/.hex/packages",
        ] {
            assert!(!matches_at(&HEX, path), "{path}");
        }
        for path in [
            "/home/ana/.mix/archives",
            "/home/ana/.mix/escripts",
            "/home/bea/.mix",
        ] {
            assert!(!matches_at(&MIX, path), "{path}");
        }
    }

    #[test]
    fn project_dirs_regenerate_and_are_removed_as_one_tree() {
        let mix = holding(PROJ, MIX_EXS, EntryKind::File);
        for (detector, path) in PROJECT_DIRS {
            let evidence = DirEvidence {
                dir_mtimes: BTreeMap::from([("dev".into(), 400), ("test".into(), 100)]),
                ..dir(path)
            };
            let item = item_beside(detector, &evidence, &mix, &HostContext::default(), 10);
            assert_eq!(item.detector, detector.id);
            assert_eq!(item.category, Category::BuildArtifacts, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert!(!item.orphaned, "{path}");
            assert_eq!(
                item.staleness,
                Staleness::EvidenceMtime {
                    file: "dev".into(),
                    at: 400
                }
            );
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
    }

    #[test]
    fn caches_regenerate_and_are_removed_as_one_tree() {
        for (detector, path) in [(&HEX, "/home/ana/.hex/packages"), (&MIX, "/home/ana/.mix")] {
            let item = item_at(detector, &dir(path), &HostContext::default(), 10);
            assert_eq!(item.detector, detector.id);
            assert_eq!(item.category, Category::PackageCaches, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert_eq!(item.staleness, Staleness::Unknown, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
        let mix = item_at(&MIX, &dir("/home/ana/.mix"), &HostContext::default(), 1);
        assert!(mix.note.is_some_and(|n| n.contains("escripts")));
    }
}
