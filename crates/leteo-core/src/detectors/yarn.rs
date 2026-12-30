//! yarn's package cache, `~/.cache/yarn` by default.
//!
//! yarn keeps a versioned cache, such as `v6`, inside it and downloads again
//! whatever is missing, so removing it costs only download time.

use super::{
    never_orphaned, remove_tree, store_root, tool_or_remove_tree, Candidate, Detector, Signature,
    StalenessSignal,
};
use crate::domain::{Category, CleanMethod, Safety, YARN_CACHE};

/// Claims the yarn cache as one Item: the path `yarn cache dir` reported,
/// when the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `yarn cache clean` when the
/// host has yarn 1, with `--cache-folder` pinned to the cache's root so yarn
/// cleans the cache shown and not one its config resolves (S5); otherwise the
/// tree is removed. Yarn 2 and later take no `--cache-folder`, so the host
/// lists `yarn` only when it is yarn 1.
pub const DETECTOR: Detector = Detector {
    id: "yarn",
    label: "yarn cache",
    signature: Signature::ToolPath {
        key: YARN_CACHE,
        default: "~/.cache/yarn",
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

/// `yarn cache clean --cache-folder <root>` when the host has `yarn`: the
/// root holds the versioned cache, such as `v6`, that `yarn cache dir`
/// reports. Otherwise `rm -rf` of the cache itself.
///
/// yarn removes the whole root, not only the versioned cache in it. A root
/// above the claimed directory that is not named `yarn`, as when the user
/// set the cache folder to `~/.cache`, may hold more than yarn's files, so
/// there too only the claimed directory is removed.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    let root = store_root(&c.dir.path);
    if root != c.dir.path && root.file_name() != Some("yarn".as_ref()) {
        return remove_tree(c);
    }
    tool_or_remove_tree(c, &["yarn", "cache", "clean", "--cache-folder"], root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{DirEvidence, HostContext, Staleness};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.cache/yarn";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_yarn() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["yarn".to_string()]),
            ..HostContext::default()
        }
    }

    fn clean(cache_folder: &str) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: ["yarn", "cache", "clean", "--cache-folder", cache_folder]
                .map(String::from)
                .to_vec(),
        }
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache/yarn/v6",
            "/home/ana/.cache",
            "/home/ana/.cache/yarn2",
            "/home/ana/.yarn",
            "/home/bea/.cache/yarn",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn cleans_through_yarn_with_the_cache_pinned_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_yarn(), 10);
        assert_eq!(item.clean, clean(PATH));
    }

    #[test]
    fn pins_the_cache_root_above_a_versioned_cache() {
        let item = item_at(&DETECTOR, &cache("/srv/yarn/v6"), &with_yarn(), 10);
        assert_eq!(item.clean, clean("/srv/yarn"));
        let item = item_at(&DETECTOR, &cache("/srv/yarn/v"), &with_yarn(), 10);
        assert_eq!(item.clean, clean("/srv/yarn/v"));
    }

    #[test]
    fn a_root_not_named_yarn_is_never_handed_to_yarn() {
        for path in ["/home/ana/.cache/v6", "/data/v6"] {
            let item = item_at(&DETECTOR, &cache(path), &with_yarn(), 10);
            let path = PathBuf::from(path);
            assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        }
    }

    #[test]
    fn removes_the_tree_without_yarn() {
        let item = item_at(&DETECTOR, &cache(PATH), &HostContext::default(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_yarn(), 10);
        assert_eq!(item.detector, "yarn");
        assert_eq!(item.label, "yarn cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
