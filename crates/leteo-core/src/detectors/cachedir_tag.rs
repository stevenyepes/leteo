//! The generic cache detector: any directory holding a valid `CACHEDIR.TAG`.
//!
//! Tools that follow the [Cache Directory Tagging Specification] drop a
//! `CACHEDIR.TAG` file whose first line is
//! `Signature: 8a477f597d28d172789f06886806bc55` into each cache they own.
//! Whatever such a directory holds, its owner can regenerate it.
//!
//! [Cache Directory Tagging Specification]: https://bford.info/cachedir/

use super::{Candidate, Detector, Signature, StalenessSignal, CACHEDIR_TAG};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims any directory under home holding a valid `CACHEDIR.TAG` regular
/// file. One outside home is the system's, not the user's to remove (D195).
///
/// Its staleness is deliberately [`StalenessSignal::Unknown`]: the tag's own
/// mtime records when the cache was created, not when it was last used, so it
/// would make a cache in daily use look stale. With `Unknown`, and never
/// orphaned, a generic cache is never pre-selected (D16); the user opts in.
/// More specific detectors win over this one on the same directory
/// ([`Signature::specificity`]).
pub const DETECTOR: Detector = Detector {
    id: "cachedir-tag",
    label: "Cache directory",
    signature: Signature::CacheDirTag,
    category: Category::SystemApps,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[CACHEDIR_TAG],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

fn remove_tree(c: &Candidate<'_>) -> CleanMethod {
    CleanMethod::RemoveTree {
        path: c.dir.path.clone(),
    }
}

/// A tag names no owner, so there is nothing whose absence could be checked.
fn never_orphaned(_: &Candidate<'_>) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::{classify, CACHEDIR_TAG_SIGNATURE};
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// A cache no more specific detector knows, so this one wins it.
    const CACHE_PATH: &str = "/home/ana/.cache/some-tool";
    const DEV: u64 = 7;

    /// A directory holding a `CACHEDIR.TAG` regular file whose content, if
    /// read, is `content`.
    fn tagged(content: Option<&str>) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(CACHE_PATH),
            entries: vec![Entry {
                name: CACHEDIR_TAG.into(),
                kind: EntryKind::File,
            }],
            contents: content
                .map(|c| BTreeMap::from([(CACHEDIR_TAG.into(), c.into())]))
                .unwrap_or_default(),
            mtimes: BTreeMap::from([(CACHEDIR_TAG.into(), 1_000)]),
            dev: DEV,
            ..DirEvidence::default()
        }
    }

    /// `/home/ana/.cache`, on the same device as [`tagged`].
    fn dot_cache() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/.cache"),
            dev: DEV,
            ..DirEvidence::default()
        }
    }

    fn valid_tag() -> String {
        format!("{CACHEDIR_TAG_SIGNATURE}\n# This file is a cache directory tag.\n")
    }

    static HOST: HostContext = HostContext {
        commands: std::collections::BTreeSet::new(),
        tool_paths: std::collections::BTreeMap::new(),
        cargo_target_dirs: std::collections::BTreeSet::new(),
        steam_libraries: std::collections::BTreeSet::new(),
        steam_apps: None,
    };

    fn candidate<'a>(
        dir: &'a DirEvidence,
        parent: &'a DirEvidence,
        project: &'a ProjectContext,
    ) -> Candidate<'a> {
        Candidate {
            dir,
            parent: Some(parent),
            grandparent: None,
            project,
            home: Path::new("/home/ana"),
            host: &HOST,
        }
    }

    #[test]
    fn claims_a_dir_with_a_valid_tag() {
        let (dir, parent, project) = (
            tagged(Some(&valid_tag())),
            dot_cache(),
            ProjectContext::default(),
        );
        let c = candidate(&dir, &parent, &project);
        assert!(DETECTOR.matches(&c));
        let claim = classify(c).expect("the registry claims a tagged dir");
        assert_eq!(claim.detector.id, "cachedir-tag");
    }

    #[test]
    fn ignores_a_tag_with_the_wrong_signature() {
        let (parent, project) = (dot_cache(), ProjectContext::default());
        for content in [
            "Signature: 00000000000000000000000000000000\n",
            "# Signature: 8a477f597d28d172789f06886806bc55\n",
            "",
        ] {
            let dir = tagged(Some(content));
            let c = candidate(&dir, &parent, &project);
            assert!(!DETECTOR.matches(&c), "matched {content:?}");
            assert!(classify(c).is_none(), "claimed {content:?}");
        }
    }

    #[test]
    fn ignores_a_tag_whose_content_was_not_read() {
        let (dir, parent, project) = (tagged(None), dot_cache(), ProjectContext::default());
        let c = candidate(&dir, &parent, &project);
        assert!(!DETECTOR.matches(&c));
        assert!(classify(c).is_none());
    }

    #[test]
    fn item_is_system_apps_regenerates_and_removes_the_tree() {
        let (dir, parent, project) = (
            tagged(Some(&valid_tag())),
            dot_cache(),
            ProjectContext::default(),
        );
        let item = classify(candidate(&dir, &parent, &project))
            .expect("the registry claims a tagged dir")
            .item(8192);
        assert_eq!(item.path, PathBuf::from(CACHE_PATH));
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(CACHE_PATH)
            }
        );
        assert_eq!(item.size_bytes, 8192);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(item.detector, "cachedir-tag");
        assert_eq!(item.label, "Cache directory");
        assert_eq!(item.recurrence_tip, None);
    }

    /// `dir` must not be claimed, though its tag is valid.
    fn assert_refused(c: Candidate<'_>) {
        assert!(!DETECTOR.matches(&c), "matched {}", c.dir.path.display());
        assert!(classify(c).is_none(), "claimed {}", c.dir.path.display());
    }

    #[test]
    fn refuses_the_scan_root() {
        let (dir, parent, project) = (
            tagged(Some(&valid_tag())),
            dot_cache(),
            ProjectContext::default(),
        );
        let c = Candidate {
            parent: None,
            grandparent: None,
            ..candidate(&dir, &parent, &project)
        };
        assert_refused(c);
    }

    #[test]
    fn refuses_a_volume_root() {
        let (dir, project) = (tagged(Some(&valid_tag())), ProjectContext::default());
        let other_dev = DirEvidence {
            dev: DEV + 1,
            ..dot_cache()
        };
        assert_refused(candidate(&dir, &other_dev, &project));
    }

    #[test]
    fn refuses_home_and_its_ancestors() {
        let project = ProjectContext::default();
        let at = |path: &str| DirEvidence {
            path: PathBuf::from(path),
            ..tagged(Some(&valid_tag()))
        };
        let parent = DirEvidence {
            path: PathBuf::from("/"),
            ..dot_cache()
        };
        for path in ["/home/ana", "/home", "/"] {
            assert_refused(candidate(&at(path), &parent, &project));
        }
        let inside = at("/home/ana/x");
        assert!(DETECTOR.matches(&candidate(&inside, &parent, &project)));
    }

    /// Home is matched component by component, and a tagged directory
    /// outside it is the system's, such as a Flatpak runtime's fontconfig
    /// cache (D195). The walk descends into it unclaimed.
    #[test]
    fn refuses_a_dir_outside_home() {
        let project = ProjectContext::default();
        let parent = dot_cache();
        for path in [
            "/home/anabel/.cache/x",
            "/var/lib/plocate",
            "/var/lib/flatpak/runtime/org.kde.Platform/x86_64/6.10/abc/files/lib/fontconfig/cache",
            "/mnt/data/cache",
        ] {
            let dir = DirEvidence {
                path: PathBuf::from(path),
                ..tagged(Some(&valid_tag()))
            };
            assert_refused(candidate(&dir, &parent, &project));
        }
    }

    #[test]
    fn refuses_the_project_repo_root() {
        let dir = tagged(Some(&valid_tag()));
        let parent = dot_cache();
        let project = ProjectContext {
            repo_root: Some(PathBuf::from(CACHE_PATH)),
            ..ProjectContext::default()
        };
        assert_refused(candidate(&dir, &parent, &project));
        let inside = ProjectContext {
            repo_root: Some(PathBuf::from("/home/ana/.cache")),
            ..ProjectContext::default()
        };
        assert!(DETECTOR.matches(&candidate(&dir, &parent, &inside)));
    }

    #[test]
    fn refuses_a_dir_holding_git() {
        let (parent, project) = (dot_cache(), ProjectContext::default());
        for kind in [EntryKind::Dir, EntryKind::File] {
            let mut dir = tagged(Some(&valid_tag()));
            dir.entries.push(Entry {
                name: ".git".into(),
                kind,
            });
            assert_refused(candidate(&dir, &parent, &project));
        }
    }
}
