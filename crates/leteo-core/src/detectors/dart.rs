//! Dart and Flutter: the pub cache, `~/.pub-cache` by default, and each
//! project's `.dart_tool/` and `build/`, beside a `pubspec.yaml`.
//!
//! `dart pub get` downloads the cache again and rebuilds `.dart_tool/`, and
//! the next build writes `build/`, so every Item regenerates. The cache also
//! holds the tools `dart pub global activate` installed, which nothing
//! reinstalls, so its Item says so.
//!
//! `dart pub cache clean -f` takes no path: it clears whatever cache
//! `PUB_CACHE` names. So it is used only when a probe reported the cache
//! claimed, and the Step shows that path beside the command (D280);
//! otherwise the cache is removed with `rm`. A project's directories are
//! always removed with `rm`.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{self, Category, CleanMethod, Safety};

/// The project file whose presence beside a directory makes it a Dart
/// project's.
const PUBSPEC: &str = "pubspec.yaml";

/// When a project's output was last written: the newest of its child
/// directories, read from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims the pub cache as one Item: `$PUB_CACHE` when the host supplied
/// it, else the default.
///
/// Its clean method depends on the host (D39): `dart pub cache clean -f`
/// when `dart` is installed and the host reported this cache; otherwise `rm
/// -rf` of the tree.
pub const PUB_CACHE: Detector = Detector {
    id: "pub-cache",
    label: "Dart pub cache",
    signature: Signature::ToolPath {
        key: domain::PUB_CACHE,
        default: "~/.pub-cache",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_cache,
    orphaned: never_orphaned,
    note: Some("Also removes tools installed with dart pub global activate."),
};

/// Claims a `.dart_tool/` beside a `pubspec.yaml`.
pub const DART_TOOL: Detector = Detector {
    id: "dart-tool",
    label: "Dart tool cache",
    signature: Signature::DirNamed {
        dir_name: ".dart_tool",
        accept: beside_pubspec,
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

/// Claims a `build/` beside a `pubspec.yaml`.
pub const BUILD: Detector = Detector {
    id: "dart-build",
    label: "Flutter build output",
    signature: Signature::DirNamed {
        dir_name: "build",
        accept: beside_pubspec,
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

/// `dart pub cache clean -f`, shown with the cache it clears, when the host
/// has `dart` and reported this cache; otherwise the tree is removed.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("dart")
        && c.host.tool_path(domain::PUB_CACHE) == Some(c.dir.path.as_path())
    {
        CleanMethod::ToolCommandAt {
            argv: ["dart", "pub", "cache", "clean", "-f"]
                .map(String::from)
                .to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        remove_tree(c)
    }
}

/// Whether the parent holds a regular `pubspec.yaml`; a symlink or a
/// directory by that name does not count.
fn beside_pubspec(c: &Candidate<'_>) -> bool {
    c.parent.is_some_and(|p| p.has_file(PUBSPEC))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const CACHE_PATH: &str = "/home/ana/.pub-cache";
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

    fn host(dart: bool, reported: Option<&str>) -> HostContext {
        HostContext {
            commands: if dart {
                BTreeSet::from(["dart".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths: reported
                .map(|p| BTreeMap::from([(domain::PUB_CACHE.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    fn matches_beside(detector: &Detector, path: &str, parent: &DirEvidence) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        detector.matches(&Candidate {
            dir: &dir(path),
            parent: Some(parent),
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&PUB_CACHE, CACHE_PATH));
        for path in [
            "/home/ana/.pub-cache/hosted",
            "/home/ana/.pub-cache/bin",
            "/home/ana/.dart",
            "/home/bea/.pub-cache",
        ] {
            assert!(!matches_at(&PUB_CACHE, path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_replaces_the_default() {
        let host = host(false, Some("/data/pub"));
        let project = ProjectContext::default();
        let matches = |path: &str| {
            PUB_CACHE.matches(&Candidate {
                dir: &dir(path),
                parent: None,
                grandparent: None,
                project: &project,
                home: Path::new(HOME),
                host: &host,
            })
        };
        assert!(matches("/data/pub"));
        assert!(!matches(CACHE_PATH));
    }

    #[test]
    fn cleans_through_dart_only_at_the_reported_cache() {
        let item = item_at(
            &PUB_CACHE,
            &dir(CACHE_PATH),
            &host(true, Some(CACHE_PATH)),
            10,
        );
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: ["dart", "pub", "cache", "clean", "-f"]
                    .map(String::from)
                    .to_vec(),
                path: PathBuf::from(CACHE_PATH),
            }
        );
        assert_eq!(
            item.clean.display(),
            format!("dart pub cache clean -f  # {CACHE_PATH}")
        );
        let fallback = CleanMethod::RemoveTree {
            path: PathBuf::from(CACHE_PATH),
        };
        for host in [
            host(true, None),
            host(false, Some(CACHE_PATH)),
            HostContext::default(),
        ] {
            let item = item_at(&PUB_CACHE, &dir(CACHE_PATH), &host, 10);
            assert_eq!(item.clean, fallback, "{host:?}");
        }
    }

    #[test]
    fn the_cache_regenerates_and_warns_about_global_tools() {
        let item = item_at(&PUB_CACHE, &dir(CACHE_PATH), &HostContext::default(), 10);
        assert_eq!(item.detector, "pub-cache");
        assert_eq!(item.label, "Dart pub cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(item.note.is_some_and(|n| n.contains("global activate")));
        assert!(!item.orphaned);
    }

    #[test]
    fn project_dirs_are_claimed_beside_a_pubspec() {
        let pubspec = proj(&[(PUBSPEC, EntryKind::File)]);
        assert!(matches_beside(
            &DART_TOOL,
            "/home/ana/code/app/.dart_tool",
            &pubspec
        ));
        assert!(matches_beside(&BUILD, "/home/ana/code/app/build", &pubspec));
        // Each claims only its own name.
        assert!(!matches_beside(
            &DART_TOOL,
            "/home/ana/code/app/build",
            &pubspec
        ));
        assert!(!matches_beside(&BUILD, "/home/ana/code/app/lib", &pubspec));
    }

    #[test]
    fn project_dirs_are_refused_without_a_regular_pubspec() {
        for parent in [
            proj(&[]),
            proj(&[("pubspec.lock", EntryKind::File)]),
            proj(&[(PUBSPEC, EntryKind::Symlink)]),
            proj(&[(PUBSPEC, EntryKind::Dir)]),
        ] {
            assert!(!matches_beside(
                &DART_TOOL,
                "/home/ana/code/app/.dart_tool",
                &parent
            ));
            assert!(!matches_beside(&BUILD, "/home/ana/code/app/build", &parent));
        }
        assert!(!matches_at(&BUILD, "/home/ana/code/app/build"));
        assert!(!matches_at(&DART_TOOL, "/home/ana/code/app/.dart_tool"));
    }

    #[test]
    fn project_dirs_regenerate_and_are_removed_as_one_tree() {
        let pubspec = proj(&[(PUBSPEC, EntryKind::File)]);
        for (detector, path, id) in [
            (&DART_TOOL, "/home/ana/code/app/.dart_tool", "dart-tool"),
            (&BUILD, "/home/ana/code/app/build", "dart-build"),
        ] {
            let evidence = DirEvidence {
                dir_mtimes: BTreeMap::from([("a".into(), 500), ("b".into(), 200)]),
                ..dir(path)
            };
            let item = item_beside(detector, &evidence, &pubspec, &host(true, Some(path)), 10);
            assert_eq!(item.detector, id);
            assert_eq!(item.category, Category::BuildArtifacts);
            assert_eq!(item.safety, Safety::Regenerates);
            assert!(!item.orphaned);
            assert_eq!(
                item.staleness,
                Staleness::EvidenceMtime {
                    file: "a".into(),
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
    }
}
