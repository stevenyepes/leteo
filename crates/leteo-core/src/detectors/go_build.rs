//! Go's build cache, `~/.cache/go-build` by default.
//!
//! go keeps compiled packages and test results there and rebuilds whatever
//! is missing, so removing it costs only build time.
//!
//! `go clean -cache` takes no path: go removes the cache it resolves from
//! `GOCACHE` and its env file. So it is used only when a probe of `go env
//! GOCACHE` reported the cache claimed, and the Step shows that path beside
//! the command (D280).

use super::{never_orphaned, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, GO_BUILD_CACHE};

/// Claims the Go build cache as one Item: the path `go env GOCACHE`
/// reported, when the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `go clean -cache` when `go`
/// is installed and the host reported this cache; otherwise the tree is
/// removed.
pub const DETECTOR: Detector = Detector {
    id: "go-build",
    label: "Go build cache",
    signature: Signature::ToolPath {
        key: GO_BUILD_CACHE,
        default: "~/.cache/go-build",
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

/// `go clean -cache`, shown with the cache it removes, when the host has
/// `go` and reported this cache; otherwise `rm -rf` of the cache itself.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("go") && c.host.tool_path(GO_BUILD_CACHE) == Some(c.dir.path.as_path()) {
        CleanMethod::ToolCommandAt {
            argv: ["go", "clean", "-cache"].map(String::from).to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        CleanMethod::RemoveTree {
            path: c.dir.path.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::domain::{DirEvidence, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const PATH: &str = "/home/ana/.cache/go-build";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn host(go: bool, reported: Option<&str>) -> HostContext {
        HostContext {
            commands: if go {
                BTreeSet::from(["go".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths: reported
                .map(|p| BTreeMap::from([(GO_BUILD_CACHE.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache/go-build/00",
            "/home/ana/.cache",
            "/home/ana/.cache/go-build-old",
            "/home/ana/go",
            "/home/bea/.cache/go-build",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_replaces_the_default() {
        let host = host(false, Some("/data/go-build"));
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
        assert!(matches("/data/go-build"));
        assert!(!matches(PATH));
        assert!(!matches("/data/go-build/00"));
    }

    #[test]
    fn cleans_through_go_at_the_reported_cache() {
        let item = item_at(
            &DETECTOR,
            &cache("/data/go-build"),
            &host(true, Some("/data/go-build")),
            10,
        );
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: ["go", "clean", "-cache"].map(String::from).to_vec(),
                path: PathBuf::from("/data/go-build"),
            }
        );
        assert_eq!(item.clean.display(), "go clean -cache  # /data/go-build");
    }

    #[test]
    fn removes_the_tree_without_go_or_without_a_reported_cache() {
        let tree = CleanMethod::RemoveTree {
            path: PathBuf::from(PATH),
        };
        for host in [host(true, None), host(false, None), host(false, Some(PATH))] {
            let item = item_at(&DETECTOR, &cache(PATH), &host, 10);
            assert_eq!(item.clean, tree, "{host:?}");
        }
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &cache(PATH), &host(true, None), 10);
        assert_eq!(item.detector, "go-build");
        assert_eq!(item.label, "Go build cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
