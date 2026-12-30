//! pnpm's content-addressable store, `~/.local/share/pnpm/store` by default.
//!
//! pnpm hard-links packages from it into each project's `node_modules` and
//! fetches again whatever is missing, so removing it costs only download time.

use super::{
    never_orphaned, store_root, tool_or_remove_tree, Candidate, Detector, Signature,
    StalenessSignal,
};
use crate::domain::{Category, CleanMethod, Safety, PNPM_STORE};

/// Claims the pnpm store as one Item: the path `pnpm store path` reported,
/// when the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `pnpm store prune` when `pnpm`
/// is installed, with `--store-dir` pinned to the store's root so pnpm prunes
/// the store shown and not one its config resolves (S5); otherwise the tree
/// is removed.
pub const DETECTOR: Detector = Detector {
    id: "pnpm",
    label: "pnpm store",
    signature: Signature::ToolPath {
        key: PNPM_STORE,
        default: "~/.local/share/pnpm/store",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_store,
    orphaned: never_orphaned,
    note: Some(
        "pnpm store prune removes only packages no project references; rm removes the whole store.",
    ),
};

/// `pnpm store prune --store-dir <root>` when the host has `pnpm`: pnpm keeps
/// its versioned store, such as `v10`, inside the directory `--store-dir`
/// names. Otherwise `rm -rf` of the store itself.
fn clean_store(c: &Candidate<'_>) -> CleanMethod {
    tool_or_remove_tree(
        c,
        &["pnpm", "store", "prune", "--store-dir"],
        store_root(&c.dir.path),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{DirEvidence, HostContext, Staleness};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.local/share/pnpm/store";

    fn store(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_pnpm() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["pnpm".to_string()]),
            ..HostContext::default()
        }
    }

    fn prune(store_dir: &str) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: ["pnpm", "store", "prune", "--store-dir", store_dir]
                .map(String::from)
                .to_vec(),
        }
    }

    #[test]
    fn claims_only_the_default_store_when_the_host_gave_no_path() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.local/share/pnpm/store/v10",
            "/home/ana/.local/share/pnpm",
            "/home/ana/.local/share/pnpm/store2",
            "/home/bea/.local/share/pnpm/store",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn prunes_through_pnpm_with_the_store_pinned_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &store(PATH), &with_pnpm(), 10);
        assert_eq!(item.clean, prune(PATH));
    }

    #[test]
    fn pins_the_store_root_above_a_versioned_store() {
        let item = item_at(&DETECTOR, &store("/srv/pnpm/store/v10"), &with_pnpm(), 10);
        assert_eq!(item.clean, prune("/srv/pnpm/store"));
        let item = item_at(&DETECTOR, &store("/srv/pnpm/store/vx"), &with_pnpm(), 10);
        assert_eq!(item.clean, prune("/srv/pnpm/store/vx"));
    }

    #[test]
    fn removes_the_tree_without_pnpm() {
        let item = item_at(&DETECTOR, &store(PATH), &HostContext::default(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &store(PATH), &with_pnpm(), 10);
        assert_eq!(item.detector, "pnpm");
        assert_eq!(item.label, "pnpm store");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(
            item.note,
            Some("pnpm store prune removes only packages no project references; rm removes the whole store.")
        );
    }
}
