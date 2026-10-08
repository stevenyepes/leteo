//! bun's global package cache, `~/.bun/install/cache`.
//!
//! bun fills it on every install and downloads again whatever is missing, so
//! removing it costs only download time.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims `~/.bun/install/cache` as one Item.
///
/// Its clean method depends on the host (D39): `bun pm cache rm` when `bun`
/// is installed; otherwise the tree is removed. Unlike npm, pnpm and yarn,
/// the command is not pinned to the tree shown (S5): no known
/// `bun pm cache rm` flag names the cache dir, and `BUN_INSTALL_CACHE_DIR` or
/// `install.cache.dir` in `bunfig.toml` can move what it removes. The Run has
/// to account for that (OPEN_QUESTIONS §7).
pub const DETECTOR: Detector = Detector {
    id: "bun",
    label: "bun cache",
    signature: Signature::KnownPath {
        path: "~/.bun/install/cache",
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

/// `bun pm cache rm` when the host has `bun`, else `rm -rf` of the cache.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    if !c.host.has_command("bun") {
        return remove_tree(c);
    }
    CleanMethod::ToolCommand {
        argv: ["bun", "pm", "cache", "rm"].map(String::from).to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{DirEvidence, HostContext, Staleness};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.bun/install/cache";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_bun() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["bun".to_string()]),
            ..HostContext::default()
        }
    }

    #[test]
    fn claims_only_the_default_cache_in_home() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.bun/install/cache/x",
            "/home/ana/.bun/install",
            "/home/ana/.bun",
            "/home/ana/.bun/bin",
            "/home/bea/.bun/install/cache",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn cleans_through_bun_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_bun(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: ["bun", "pm", "cache", "rm"].map(String::from).to_vec(),
            }
        );
    }

    #[test]
    fn removes_the_tree_without_bun() {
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
        let item = item_at(&DETECTOR, &cache(PATH), &with_bun(), 10);
        assert_eq!(item.detector, "bun");
        assert_eq!(item.label, "bun cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(item.note, None);
    }
}
