//! pip's cache, `~/.cache/pip` by default.
//!
//! pip keeps the wheels it built and the HTTP responses it downloaded there,
//! and downloads or builds again whatever is missing, so removing it costs
//! only download and build time.
//!
//! The clean command pins its tree: the pip row in the Plan's allowlist
//! requires `--cache-dir`, so a bare `pip cache purge`, which purges whatever
//! cache pip's config or `PIP_CACHE_DIR` resolves, is refused.

use super::{never_orphaned, tool_or_remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, PIP_CACHE};

/// Claims the pip cache as one Item: the path `pip cache dir` reported, when
/// the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `pip cache purge` when `pip`
/// is installed, with `--cache-dir` pinned to the cache shown so pip purges
/// that cache and not one its config resolves (S5); otherwise the tree is
/// removed.
pub const DETECTOR: Detector = Detector {
    id: "pip",
    label: "pip cache",
    signature: Signature::ToolPath {
        key: PIP_CACHE,
        default: "~/.cache/pip",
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

/// `pip cache purge --cache-dir <cache>` when the host has `pip`, otherwise
/// `rm -rf` of the cache itself.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    tool_or_remove_tree(c, &["pip", "cache", "purge", "--cache-dir"], &c.dir.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::domain::{DirEvidence, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const PATH: &str = "/home/ana/.cache/pip";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_pip() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["pip".to_string()]),
            ..HostContext::default()
        }
    }

    fn clean(cache_dir: &str) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: ["pip", "cache", "purge", "--cache-dir", cache_dir]
                .map(String::from)
                .to_vec(),
        }
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache/pip/wheels",
            "/home/ana/.cache",
            "/home/ana/.cache/pipx",
            "/home/ana/.local/share/pip",
            "/home/bea/.cache/pip",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_replaces_the_default() {
        let host = HostContext {
            tool_paths: BTreeMap::from([(PIP_CACHE.to_string(), PathBuf::from("/data/pip"))]),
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
        assert!(matches("/data/pip"));
        assert!(!matches(PATH));
        assert!(!matches("/data/pip/wheels"));
    }

    #[test]
    fn cleans_through_pip_with_the_cache_pinned_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_pip(), 10);
        assert_eq!(item.clean, clean(PATH));
        let item = item_at(&DETECTOR, &cache("/data/pip"), &with_pip(), 10);
        assert_eq!(item.clean, clean("/data/pip"));
    }

    #[test]
    fn removes_the_tree_without_pip() {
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
        let item = item_at(&DETECTOR, &cache(PATH), &with_pip(), 10);
        assert_eq!(item.detector, "pip");
        assert_eq!(item.label, "pip cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
