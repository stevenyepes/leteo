//! Gradle: its user-home caches, `~/.gradle/caches` and the wrapper's
//! downloaded distributions in `~/.gradle/wrapper/dists`, and each project's
//! output, the `build/` and `.gradle/` directories beside a `build.gradle` or
//! `build.gradle.kts`.
//!
//! Gradle downloads or rebuilds all of it on the next build, so every Item
//! regenerates. Each is removed with `rm`, never `./gradlew clean`: that runs
//! the repository's own build scripts, removes whatever the build configures
//! rather than the tree shown, and never touches `.gradle/` (D279).
//!
//! `~/.gradle` itself is never claimed, even beside a `~/build.gradle`: it
//! also holds `gradle.properties` and `init.d`, which nothing regenerates.

use super::{
    expand_home, never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal,
};
use crate::domain::{Category, Safety};

/// The build scripts whose presence beside a directory makes it a Gradle
/// project's.
const GRADLE_SCRIPTS: &[&str] = &["build.gradle", "build.gradle.kts"];

/// When a project's output was last written: the newest of its child
/// directories, read from the directory alone.
const NEWEST_CHILD_DIR: StalenessSignal = StalenessSignal::NewestMtime {
    files: &[],
    child_dirs: true,
    nested_dirs: &[],
};

/// Claims `~/.gradle/caches` and `~/.gradle/wrapper/dists` as one Item each.
pub const CACHE: Detector = Detector {
    id: "gradle-cache",
    label: "Gradle cache",
    signature: Signature::PathPattern {
        patterns: &["~/.gradle/caches", "~/.gradle/wrapper/dists"],
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some("Stop any running Gradle daemon first (gradle --stop)."),
};

/// Claims a `build/` directory beside a Gradle build script.
pub const BUILD: Detector = Detector {
    id: "gradle-build",
    label: "Gradle build output",
    signature: Signature::DirNamed {
        dir_name: "build",
        accept: beside_gradle_script,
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

/// Claims a project's `.gradle/` directory beside a Gradle build script,
/// unless it is the Gradle user home, `~/.gradle`.
pub const PROJECT_CACHE: Detector = Detector {
    id: "gradle-project-cache",
    label: "Gradle project cache",
    signature: Signature::DirNamed {
        dir_name: ".gradle",
        accept: beside_gradle_script_not_user_home,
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

/// Whether the candidate's parent holds a regular file named in
/// [`GRADLE_SCRIPTS`]; a symlink or a directory by that name does not count.
fn beside_gradle_script(c: &Candidate<'_>) -> bool {
    c.parent
        .is_some_and(|p| GRADLE_SCRIPTS.iter().any(|s| p.has_file(s)))
}

/// [`beside_gradle_script`], and the candidate is not `~/.gradle`: a build
/// script in home must never turn the Gradle user home, with its
/// `gradle.properties` credentials and `init.d`, into one pre-selected Item.
fn beside_gradle_script_not_user_home(c: &Candidate<'_>) -> bool {
    beside_gradle_script(c) && c.dir.path != expand_home("~/.gradle", c.home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::domain::{
        CleanMethod, DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness,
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

    /// Whether `detector` matches the directory at `path` whose parent is
    /// `parent`.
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
    fn the_cache_claims_caches_and_wrapper_dists_only() {
        assert!(matches_at(&CACHE, "/home/ana/.gradle/caches"));
        assert!(matches_at(&CACHE, "/home/ana/.gradle/wrapper/dists"));
        for path in [
            "/home/ana/.gradle",
            "/home/ana/.gradle/wrapper",
            "/home/ana/.gradle/caches/modules-2",
            "/home/ana/.gradle/daemon",
            "/home/bea/.gradle/caches",
        ] {
            assert!(!matches_at(&CACHE, path), "{path}");
        }
    }

    #[test]
    fn project_output_is_claimed_beside_either_build_script() {
        for script in GRADLE_SCRIPTS {
            let parent = holding(PROJ, script, EntryKind::File);
            assert!(matches_beside(&BUILD, &format!("{PROJ}/build"), &parent));
            assert!(matches_beside(
                &PROJECT_CACHE,
                &format!("{PROJ}/.gradle"),
                &parent
            ));
        }
    }

    #[test]
    fn project_output_is_refused_without_a_regular_build_script() {
        let parents = [
            dir(PROJ),
            holding(PROJ, "pom.xml", EntryKind::File),
            holding(PROJ, "build.gradle", EntryKind::Symlink),
            holding(PROJ, "build.gradle.kts", EntryKind::Dir),
        ];
        for parent in &parents {
            assert!(!matches_beside(&BUILD, &format!("{PROJ}/build"), parent));
            assert!(!matches_beside(
                &PROJECT_CACHE,
                &format!("{PROJ}/.gradle"),
                parent
            ));
        }
        assert!(!matches_at(&BUILD, &format!("{PROJ}/build")));
        assert!(!matches_at(&PROJECT_CACHE, &format!("{PROJ}/.gradle")));
    }

    #[test]
    fn the_gradle_user_home_is_never_a_project_cache() {
        let parent = holding(HOME, "build.gradle", EntryKind::File);
        assert!(!matches_beside(
            &PROJECT_CACHE,
            "/home/ana/.gradle",
            &parent
        ));
        // Another user's `.gradle` is just a project's here.
        let other = holding("/home/bea", "build.gradle", EntryKind::File);
        assert!(matches_beside(&PROJECT_CACHE, "/home/bea/.gradle", &other));
    }

    #[test]
    fn staleness_is_the_newest_child_dir() {
        let parent = holding(PROJ, "build.gradle", EntryKind::File);
        for (detector, name) in [(&BUILD, "build"), (&PROJECT_CACHE, ".gradle")] {
            let output = DirEvidence {
                dir_mtimes: BTreeMap::from([("classes".into(), 100), ("tmp".into(), 300)]),
                ..dir(&format!("{PROJ}/{name}"))
            };
            let item = item_beside(detector, &output, &parent, &HostContext::default(), 1);
            assert_eq!(
                item.staleness,
                Staleness::EvidenceMtime {
                    file: "tmp".into(),
                    at: 300
                }
            );
            let bare = item_beside(
                detector,
                &dir(&format!("{PROJ}/{name}")),
                &parent,
                &HostContext::default(),
                1,
            );
            assert_eq!(bare.staleness, Staleness::Unknown);
        }
    }

    #[test]
    fn each_item_regenerates_and_is_removed_as_one_tree() {
        let parent = holding(PROJ, "build.gradle.kts", EntryKind::File);
        let cases = [
            (&CACHE, "/home/ana/.gradle/caches", Category::PackageCaches),
            (&BUILD, "/home/ana/code/app/build", Category::BuildArtifacts),
            (
                &PROJECT_CACHE,
                "/home/ana/code/app/.gradle",
                Category::BuildArtifacts,
            ),
        ];
        for (detector, path, category) in cases {
            let item = item_beside(detector, &dir(path), &parent, &HostContext::default(), 10);
            assert_eq!(item.detector, detector.id);
            assert_eq!(item.category, category, "{path}");
            assert_eq!(item.safety, Safety::Regenerates, "{path}");
            assert!(!item.orphaned, "{path}");
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(path)
                }
            );
        }
    }

    #[test]
    fn only_the_cache_carries_the_daemon_note() {
        let host = HostContext::default();
        let cache = item_at(&CACHE, &dir("/home/ana/.gradle/caches"), &host, 1);
        assert_eq!(
            cache.note,
            Some("Stop any running Gradle daemon first (gradle --stop).")
        );
        assert_eq!(cache.staleness, Staleness::Unknown);
        assert_eq!(BUILD.note, None);
        assert_eq!(PROJECT_CACHE.note, None);
    }
}
