//! Go's module cache, `~/go/pkg/mod` by default.
//!
//! go keeps the module sources it downloaded there and downloads again
//! whatever is missing, so removing it costs only download time.
//!
//! go writes the module cache read-only, so a plain `rm -rf` fails partway:
//! the fallback makes the tree writable by its owner first. `go clean
//! -modcache` takes no path, so it is used only when a probe of `go env
//! GOMODCACHE` reported the cache claimed, and the Step shows that path
//! beside the command (D280).

use super::{never_orphaned, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, GO_MOD_CACHE};

/// Claims the Go module cache as one Item: the path `go env GOMODCACHE`
/// reported, when the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `go clean -modcache` when
/// `go` is installed and the host reported this cache; otherwise `chmod -R
/// u+w` then `rm -rf` of the tree.
pub const DETECTOR: Detector = Detector {
    id: "go-mod",
    label: "Go module cache",
    signature: Signature::ToolPath {
        key: GO_MOD_CACHE,
        default: "~/go/pkg/mod",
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

/// `go clean -modcache`, shown with the cache it removes, when the host has
/// `go` and reported this cache; otherwise the read-only tree is made
/// writable and removed.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("go") && c.host.tool_path(GO_MOD_CACHE) == Some(c.dir.path.as_path()) {
        CleanMethod::ToolCommandAt {
            argv: ["go", "clean", "-modcache"].map(String::from).to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        CleanMethod::RemoveReadOnlyTree {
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

    const PATH: &str = "/home/ana/go/pkg/mod";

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
                .map(|p| BTreeMap::from([(GO_MOD_CACHE.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/go/pkg/mod/cache",
            "/home/ana/go/pkg",
            "/home/ana/go",
            "/home/ana/go/pkg/sumdb",
            "/home/ana/go/bin",
            "/home/bea/go/pkg/mod",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_replaces_the_default() {
        let host = host(false, Some("/data/gomod"));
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
        assert!(matches("/data/gomod"));
        assert!(!matches(PATH));
        assert!(!matches("/data/gomod/cache"));
    }

    #[test]
    fn cleans_through_go_at_the_reported_cache() {
        let item = item_at(
            &DETECTOR,
            &cache("/data/gomod"),
            &host(true, Some("/data/gomod")),
            10,
        );
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: ["go", "clean", "-modcache"].map(String::from).to_vec(),
                path: PathBuf::from("/data/gomod"),
            }
        );
        assert_eq!(item.clean.display(), "go clean -modcache  # /data/gomod");
    }

    #[test]
    fn makes_the_tree_writable_then_removes_it_without_go_or_a_reported_cache() {
        let fallback = CleanMethod::RemoveReadOnlyTree {
            path: PathBuf::from(PATH),
        };
        for host in [host(true, None), host(false, None), host(false, Some(PATH))] {
            let item = item_at(&DETECTOR, &cache(PATH), &host, 10);
            assert_eq!(item.clean, fallback, "{host:?}");
        }
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &cache(PATH), &host(true, None), 10);
        assert_eq!(item.detector, "go-mod");
        assert_eq!(item.label, "Go module cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
