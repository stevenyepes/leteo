//! poetry's cache, `~/.cache/pypoetry` by default: its `cache/` of package
//! metadata and its `artifacts/` of downloaded distributions.
//!
//! poetry downloads again whatever is missing, so removing either costs only
//! download time. The cache dir also holds `virtualenvs/`, the project venvs
//! poetry made; those are never claimed here, so `python-venv-unmanaged`
//! shows each as the user's call.
//!
//! Each child is removed with `rm`, not `poetry cache clear`: poetry has no
//! flag that pins the cache dir it clears, so it would clear whatever its
//! config or `POETRY_CACHE_DIR` resolves, and it clears only
//! `cache/repositories/<repo>`, never `artifacts/`, so the space shown and the
//! space freed would differ (D278).

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety, POETRY_CACHE};

/// Claims `cache/` and `artifacts/` of the poetry cache dir as one Item each:
/// under the path `poetry config cache-dir` reported, when the host supplied
/// it, else under the default.
pub const DETECTOR: Detector = Detector {
    id: "poetry",
    label: "poetry cache",
    signature: Signature::ToolPathChild {
        key: POETRY_CACHE,
        default: "~/.cache/pypoetry",
        accept: is_cache_child,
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

/// Whether `name` is a child of the cache dir poetry regenerates.
fn is_cache_child(name: &str) -> bool {
    matches!(name, "cache" | "artifacts")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::detectors::Candidate;
    use crate::domain::{CleanMethod, DirEvidence, HostContext, ProjectContext, Staleness};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const ROOT: &str = "/home/ana/.cache/pypoetry";

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    #[test]
    fn claims_cache_and_artifacts_of_the_default_cache_dir() {
        assert!(matches_at(&DETECTOR, &format!("{ROOT}/cache")));
        assert!(matches_at(&DETECTOR, &format!("{ROOT}/artifacts")));
        for path in [
            ROOT.to_string(),
            format!("{ROOT}/virtualenvs"),
            format!("{ROOT}/virtualenvs/app-x-py3.12"),
            format!("{ROOT}/cache/repositories"),
            format!("{ROOT}/artifacts/ab"),
            "/home/ana/.cache/cache".to_string(),
            "/home/bea/.cache/pypoetry/cache".to_string(),
        ] {
            assert!(!matches_at(&DETECTOR, &path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_dir_replaces_the_default() {
        let host = HostContext {
            tool_paths: BTreeMap::from([(
                POETRY_CACHE.to_string(),
                PathBuf::from("/data/pypoetry"),
            )]),
            ..HostContext::default()
        };
        let project = ProjectContext::default();
        let matches = |path: &str| {
            DETECTOR.matches(&Candidate {
                dir: &dir(path),
                parent: None,
                grandparent: None,
                project: &project,
                home: Path::new(HOME),
                host: &host,
            })
        };
        assert!(matches("/data/pypoetry/cache"));
        assert!(matches("/data/pypoetry/artifacts"));
        assert!(!matches(&format!("{ROOT}/cache")));
        assert!(!matches("/data/pypoetry/virtualenvs"));
    }

    #[test]
    fn removes_the_claimed_child_as_one_tree() {
        for name in ["cache", "artifacts"] {
            let path = format!("{ROOT}/{name}");
            let item = item_at(&DETECTOR, &dir(&path), &HostContext::default(), 10);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(&path)
                }
            );
        }
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(
            &DETECTOR,
            &dir(&format!("{ROOT}/cache")),
            &HostContext::default(),
            10,
        );
        assert_eq!(item.detector, "poetry");
        assert_eq!(item.label, "poetry cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
