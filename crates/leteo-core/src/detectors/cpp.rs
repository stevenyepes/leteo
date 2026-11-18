//! C and C++: CMake build directories and the ccache cache, `~/.cache/ccache`
//! by default.
//!
//! An out-of-source build directory, one holding `CMakeCache.txt` and
//! `CMakeFiles/` but no `CMakeLists.txt`, is CMake's alone, so it is removed
//! whole and regenerates on the next configure and build. An in-source build
//! mixes CMake's output with the sources, so only `CMakeFiles/` and
//! `CMakeCache.txt` are offered, and as the user's call: the Makefiles and
//! other generated files beside them cannot be told from the user's own.
//!
//! Never `cmake --build . --target clean`: it runs the project's own build
//! rules, removes whatever the generator lists rather than the tree shown,
//! and leaves the configured tree behind (D282).
//!
//! `ccache -C` takes no path: ccache clears the cache it resolves from
//! `CCACHE_DIR` and its config files. So it is used only when a probe of
//! `ccache -k cache_dir` reported the cache claimed, and the Step shows that
//! path beside the command (D280, D282).

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, CCACHE_DIR};

/// The file CMake writes into every build directory it configures.
const CMAKE_CACHE: &str = "CMakeCache.txt";

/// The directory CMake writes beside every `CMakeCache.txt`.
const CMAKE_FILES: &str = "CMakeFiles";

/// The file at the top of a CMake source tree.
const CMAKE_LISTS: &str = "CMakeLists.txt";

/// When a build was last written: the newest of its child directories, read
/// from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims an out-of-source CMake build directory as one Item. A protected
/// root (home, a Volume root, a repository root) is never claimed through its
/// `CMakeCache.txt` ([`Signature::HoldsFile`]).
pub const CMAKE_BUILD: Detector = Detector {
    id: "cmake-build",
    label: "CMake build directory",
    signature: Signature::HoldsFile {
        file: CMAKE_CACHE,
        accept: out_of_source,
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

/// Claims the `CMakeFiles/` directory of an in-source CMake build, never the
/// source directory itself, and removes it together with the
/// `CMakeCache.txt` beside it.
pub const CMAKE_IN_SOURCE: Detector = Detector {
    id: "cmake-in-source",
    label: "CMake in-source build files",
    signature: Signature::DirNamed {
        dir_name: CMAKE_FILES,
        accept: in_source,
    },
    category: Category::BuildArtifacts,
    safety: Safety::YourCall,
    staleness: NEWEST_CHILD_DIR,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_in_source,
    orphaned: never_orphaned,
    note: Some("Run cmake again to configure the project before the next build."),
};

/// Claims the ccache cache as one Item: the path `ccache -k cache_dir`
/// reported, when the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `ccache -C` when `ccache` is
/// installed and the host reported this cache; otherwise the tree is
/// removed.
pub const CCACHE: Detector = Detector {
    id: "ccache",
    label: "ccache compiler cache",
    signature: Signature::ToolPath {
        key: CCACHE_DIR,
        default: "~/.cache/ccache",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_cache,
    orphaned: never_orphaned,
    note: None,
};

/// Whether the candidate, which holds `CMakeCache.txt`, also holds a
/// `CMakeFiles/` directory and no `CMakeLists.txt`: a build directory, not a
/// source tree and not a stray cache file.
fn out_of_source(c: &Candidate<'_>) -> bool {
    c.dir.has_dir(CMAKE_FILES) && !c.dir.has_file(CMAKE_LISTS)
}

/// Whether the candidate's parent holds both `CMakeCache.txt` and
/// `CMakeLists.txt` as regular files: a source tree configured in place.
fn in_source(c: &Candidate<'_>) -> bool {
    c.parent
        .is_some_and(|p| p.has_file(CMAKE_CACHE) && p.has_file(CMAKE_LISTS))
}

/// One `rm` of the claimed `CMakeFiles/` and the `CMakeCache.txt` beside it.
fn remove_in_source(c: &Candidate<'_>) -> CleanMethod {
    let argv = ["rm", "-rf", "--one-file-system", "--"]
        .into_iter()
        .map(str::to_string)
        .chain(
            [c.dir.path.clone(), c.dir.path.with_file_name(CMAKE_CACHE)]
                .iter()
                .map(|p| p.to_string_lossy().into_owned()),
        )
        .collect();
    CleanMethod::ToolCommand { argv }
}

/// `ccache -C`, shown with the cache it removes, when the host has `ccache`
/// and reported this cache; otherwise `rm -rf` of the cache itself.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("ccache") && c.host.tool_path(CCACHE_DIR) == Some(c.dir.path.as_path()) {
        CleanMethod::ToolCommandAt {
            argv: ["ccache", "-C"].map(String::from).to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        remove_tree(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const SRC: &str = "/home/ana/code/app";
    const BUILD: &str = "/home/ana/code/app/build";
    const CACHE: &str = "/home/ana/.cache/ccache";

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    /// `path`, holding each `(name, kind)` of `entries`.
    fn holding(path: &str, entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.into(),
                    kind,
                })
                .collect(),
            ..dir(path)
        }
    }

    fn host(ccache: bool, reported: Option<&str>) -> HostContext {
        HostContext {
            commands: if ccache {
                BTreeSet::from(["ccache".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths: reported
                .map(|p| BTreeMap::from([(CCACHE_DIR.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    /// Whether `detector` matches `dir` whose parent is `parent`.
    fn matches_in(detector: &Detector, dir: &DirEvidence, parent: &DirEvidence) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        detector.matches(&Candidate {
            dir,
            parent: Some(parent),
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn an_out_of_source_build_dir_is_claimed() {
        let build = holding(
            BUILD,
            &[
                (CMAKE_CACHE, EntryKind::File),
                (CMAKE_FILES, EntryKind::Dir),
            ],
        );
        assert!(matches_in(&CMAKE_BUILD, &build, &dir(SRC)));
    }

    #[test]
    fn a_source_tree_or_a_stray_cache_file_is_not_a_build_dir() {
        let refused = [
            holding(BUILD, &[(CMAKE_CACHE, EntryKind::File)]),
            holding(
                BUILD,
                &[
                    (CMAKE_CACHE, EntryKind::Symlink),
                    (CMAKE_FILES, EntryKind::Dir),
                ],
            ),
            holding(
                BUILD,
                &[
                    (CMAKE_CACHE, EntryKind::File),
                    (CMAKE_FILES, EntryKind::Symlink),
                ],
            ),
            holding(
                BUILD,
                &[
                    (CMAKE_CACHE, EntryKind::File),
                    (CMAKE_FILES, EntryKind::Dir),
                    (CMAKE_LISTS, EntryKind::File),
                ],
            ),
        ];
        for build in &refused {
            assert!(!matches_in(&CMAKE_BUILD, build, &dir(SRC)), "{build:?}");
        }
    }

    #[test]
    fn home_or_a_repository_root_is_never_a_build_dir() {
        let home = holding(
            HOME,
            &[
                (CMAKE_CACHE, EntryKind::File),
                (CMAKE_FILES, EntryKind::Dir),
            ],
        );
        assert!(!matches_in(&CMAKE_BUILD, &home, &dir("/home")));
        let repo = holding(
            BUILD,
            &[
                (CMAKE_CACHE, EntryKind::File),
                (CMAKE_FILES, EntryKind::Dir),
                (".git", EntryKind::Dir),
            ],
        );
        assert!(!matches_in(&CMAKE_BUILD, &repo, &dir(SRC)));
    }

    #[test]
    fn in_source_build_files_are_claimed_only_beside_both_cmake_files() {
        let files = dir(&format!("{SRC}/CMakeFiles"));
        let configured = holding(
            SRC,
            &[
                (CMAKE_CACHE, EntryKind::File),
                (CMAKE_LISTS, EntryKind::File),
            ],
        );
        assert!(matches_in(&CMAKE_IN_SOURCE, &files, &configured));
        for parent in [
            dir(SRC),
            holding(SRC, &[(CMAKE_LISTS, EntryKind::File)]),
            holding(SRC, &[(CMAKE_CACHE, EntryKind::File)]),
            holding(
                SRC,
                &[
                    (CMAKE_CACHE, EntryKind::Symlink),
                    (CMAKE_LISTS, EntryKind::File),
                ],
            ),
        ] {
            assert!(!matches_in(&CMAKE_IN_SOURCE, &files, &parent), "{parent:?}");
        }
        assert!(!matches_at(&CMAKE_IN_SOURCE, &format!("{SRC}/CMakeFiles")));
    }

    #[test]
    fn in_source_build_files_are_the_user_s_call_and_remove_only_cmake_s_two() {
        let parent = holding(
            SRC,
            &[
                (CMAKE_CACHE, EntryKind::File),
                (CMAKE_LISTS, EntryKind::File),
            ],
        );
        let item = item_beside(
            &CMAKE_IN_SOURCE,
            &dir(&format!("{SRC}/CMakeFiles")),
            &parent,
            &HostContext::default(),
            10,
        );
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.category, Category::BuildArtifacts);
        assert!(!item.orphaned);
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/code/app/CMakeFiles \
             /home/ana/code/app/CMakeCache.txt"
        );
        assert!(item.note.is_some());
    }

    #[test]
    fn staleness_is_the_newest_child_dir() {
        let build = DirEvidence {
            dir_mtimes: BTreeMap::from([("CMakeFiles".into(), 100), ("src".into(), 300)]),
            ..dir(BUILD)
        };
        let item = item_beside(&CMAKE_BUILD, &build, &dir(SRC), &HostContext::default(), 1);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "src".into(),
                at: 300
            }
        );
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(BUILD)
            }
        );
    }

    #[test]
    fn ccache_claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&CCACHE, CACHE));
        for path in [
            "/home/ana/.cache",
            "/home/ana/.cache/ccache/a",
            "/home/ana/.ccache",
            "/home/bea/.cache/ccache",
        ] {
            assert!(!matches_at(&CCACHE, path), "{path}");
        }
    }

    #[test]
    fn ccache_cleans_through_ccache_at_the_reported_cache() {
        let item = item_at(
            &CCACHE,
            &dir("/data/ccache"),
            &host(true, Some("/data/ccache")),
            10,
        );
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: ["ccache", "-C"].map(String::from).to_vec(),
                path: PathBuf::from("/data/ccache"),
            }
        );
        assert_eq!(item.clean.display(), "ccache -C  # /data/ccache");
    }

    #[test]
    fn ccache_removes_the_tree_without_ccache_or_without_a_reported_cache() {
        let tree = CleanMethod::RemoveTree {
            path: PathBuf::from(CACHE),
        };
        for host in [
            host(true, None),
            host(false, None),
            host(false, Some(CACHE)),
        ] {
            let item = item_at(&CCACHE, &dir(CACHE), &host, 10);
            assert_eq!(item.clean, tree, "{host:?}");
        }
    }

    #[test]
    fn ccache_regenerates_as_a_package_cache() {
        let item = item_at(&CCACHE, &dir(CACHE), &host(true, None), 10);
        assert_eq!(item.detector, "ccache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
