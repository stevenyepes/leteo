//! npm's content-addressable cache, `~/.npm/_cacache`.
//!
//! npm fills it on every install and fetches again whatever is missing, so
//! removing it costs only download time.

use super::{
    never_orphaned, remove_tree, tool_or_remove_tree, Candidate, Detector, Signature,
    StalenessSignal,
};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims `~/.npm/_cacache` as one Item.
///
/// Its clean method depends on the host (D39): `npm cache clean --force`
/// when `npm` is installed, with `--cache` pinned to the cache's parent so
/// npm clears the tree shown and not one its config resolves (S5); otherwise
/// the tree is removed.
pub const DETECTOR: Detector = Detector {
    id: "npm",
    label: "npm cache",
    signature: Signature::KnownPath {
        path: "~/.npm/_cacache",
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

/// `npm cache clean --force --cache <parent>` when the host has `npm`: npm
/// keeps `_cacache` inside the directory `--cache` names. Otherwise, or if
/// the path has no parent, `rm -rf` of the cache itself.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    match c.dir.path.parent() {
        Some(cache) => {
            tool_or_remove_tree(c, &["npm", "cache", "clean", "--force", "--cache"], cache)
        }
        None => remove_tree(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{DirEvidence, HostContext};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.npm/_cacache";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_npm() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["npm".to_string()]),
            ..HostContext::default()
        }
    }

    #[test]
    fn claims_only_the_default_cache_in_home() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.npm/_cacache/index-v5",
            "/home/ana/.npm",
            "/home/ana/.npm/_npx",
            "/home/bea/.npm/_cacache",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn cleans_through_npm_with_the_cache_pinned_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_npm(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: [
                    "npm",
                    "cache",
                    "clean",
                    "--force",
                    "--cache",
                    "/home/ana/.npm"
                ]
                .map(String::from)
                .to_vec(),
            }
        );
    }

    #[test]
    fn removes_the_tree_without_npm() {
        let item = item_at(&DETECTOR, &cache(PATH), &HostContext::default(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
    }

    #[test]
    fn removes_the_tree_when_the_path_has_no_parent() {
        let item = item_at(&DETECTOR, &cache("/"), &with_npm(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/")
            }
        );
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_npm(), 10);
        assert_eq!(item.detector, "npm");
        assert_eq!(item.label, "npm cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert!(!item.orphaned);
        assert_eq!(item.note, None);
    }
}
