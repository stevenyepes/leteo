//! paru's AUR clone cache, `~/.cache/paru/clone`.
//!
//! paru clones each AUR package's build repository there and clones again
//! whatever is missing, so removing it costs only download and build time.
//!
//! There is no tool command: `paru -Sc` prompts, then runs `sudo pacman -Sc`,
//! and `--noconfirm` answers the prompts but keeps the sudo, which AGENTS §2
//! forbids. The clone cache is the user's own, so the tree is removed instead.
//!
//! Only `clone` is claimed, so the rest of `~/.cache/paru` overlaps a claimed
//! Item and leaves the `~/.cache` remainder, as `mozilla/` does around
//! Firefox's `cache2`.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims `~/.cache/paru/clone` as one Item and removes it as one tree.
pub const DETECTOR: Detector = Detector {
    id: "paru",
    label: "paru clone cache",
    signature: Signature::KnownPath {
        path: "~/.cache/paru/clone",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::domain::{CleanMethod, DirEvidence, HostContext, Staleness};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.cache/paru/clone";

    fn clone_cache() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(PATH),
            ..DirEvidence::default()
        }
    }

    #[test]
    fn claims_only_the_clone_cache_in_home() {
        assert_eq!(PATH, format!("{HOME}/.cache/paru/clone"));
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache",
            "/home/ana/.cache/paru",
            "/home/ana/.cache/paru/clone/yay-bin",
            "/home/ana/.cache/paru/diff",
            "/home/bea/.cache/paru/clone",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn removes_exactly_the_clone_cache_without_root_even_with_paru() {
        let with_paru = HostContext {
            commands: BTreeSet::from(["paru".to_string()]),
            ..HostContext::default()
        };
        for host in [HostContext::default(), with_paru] {
            let item = item_at(&DETECTOR, &clone_cache(), &host, 10);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(PATH)
                }
            );
            assert!(!item.clean.needs_root());
            assert_eq!(
                item.clean.display(),
                "rm -rf --one-file-system -- /home/ana/.cache/paru/clone"
            );
        }
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &clone_cache(), &HostContext::default(), 10);
        assert_eq!(item.detector, "paru");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(item.unavailable, None);
    }
}
