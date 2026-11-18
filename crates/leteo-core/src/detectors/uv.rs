//! uv's package cache, `~/.cache/uv` by default.
//!
//! uv keeps the wheels, source archives and git checkouts it downloaded or
//! built there, and fetches or builds again whatever is missing, so removing
//! it costs only download and build time.
//!
//! The clean command pins its tree: the uv row in the Plan's allowlist
//! requires `--cache-dir`, so a bare `uv cache clean`, which cleans whatever
//! cache uv's config resolves, is refused.

use super::{never_orphaned, tool_or_remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, UV_CACHE};

/// Claims the uv cache as one Item: the path `uv cache dir` reported, when
/// the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `uv cache clean` when `uv` is
/// installed, with `--cache-dir` pinned to the cache shown so uv cleans that
/// cache and not one its config resolves (S5); otherwise the tree is removed.
pub const DETECTOR: Detector = Detector {
    id: "uv",
    label: "uv cache",
    signature: Signature::ToolPath {
        key: UV_CACHE,
        default: "~/.cache/uv",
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

/// `uv cache clean --cache-dir <cache>` when the host has `uv`, otherwise
/// `rm -rf` of the cache itself.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    tool_or_remove_tree(c, &["uv", "cache", "clean", "--cache-dir"], &c.dir.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::domain::{DirEvidence, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const PATH: &str = "/home/ana/.cache/uv";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_uv() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["uv".to_string()]),
            ..HostContext::default()
        }
    }

    fn clean(cache_dir: &str) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: ["uv", "cache", "clean", "--cache-dir", cache_dir]
                .map(String::from)
                .to_vec(),
        }
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache/uv/wheels-v5",
            "/home/ana/.cache",
            "/home/ana/.cache/uvx",
            "/home/ana/.local/share/uv",
            "/home/bea/.cache/uv",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_replaces_the_default() {
        let host = HostContext {
            tool_paths: BTreeMap::from([(UV_CACHE.to_string(), PathBuf::from("/data/uv"))]),
            ..HostContext::default()
        };
        let project = ProjectContext::default();
        let matches = |path: &str| {
            DETECTOR.matches(&Candidate {
                dir: &cache(path),
                parent: None,
                grandparent: None,
                project: &project,
                home: Path::new(HOME),
                host: &host,
            })
        };
        assert!(matches("/data/uv"));
        assert!(!matches(PATH));
        assert!(!matches("/data/uv/wheels-v5"));
    }

    #[test]
    fn cleans_through_uv_with_the_cache_pinned_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_uv(), 10);
        assert_eq!(item.clean, clean(PATH));
        let item = item_at(&DETECTOR, &cache("/data/uv"), &with_uv(), 10);
        assert_eq!(item.clean, clean("/data/uv"));
    }

    #[test]
    fn removes_the_tree_without_uv() {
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
        let item = item_at(&DETECTOR, &cache(PATH), &with_uv(), 10);
        assert_eq!(item.detector, "uv");
        assert_eq!(item.label, "uv cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
