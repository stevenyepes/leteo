//! yay's cache, `~/.cache/yay`.
//!
//! yay clones each AUR package's build repository there and clones again
//! whatever is missing, so removing it costs only download and build time.
//!
//! There is no tool command: `yay -Sc` prompts, then runs `sudo pacman -Sc`,
//! and `--noconfirm` answers the prompts but keeps the sudo, which AGENTS §2
//! forbids. The cache is the user's own, so the tree is removed instead.
//!
//! Claiming it moves `~/.cache/yay` out of the `~/.cache` remainder, from
//! System & apps to Package caches.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims `~/.cache/yay` as one Item and removes it as one tree.
pub const DETECTOR: Detector = Detector {
    id: "yay",
    label: "yay cache",
    signature: Signature::KnownPath {
        path: "~/.cache/yay",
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
    use crate::detectors::cache_remainder::remainder;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::REGISTRY;
    use crate::domain::{CleanMethod, DirEvidence, HostContext, ProjectContext, Staleness};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    const PATH: &str = "/home/ana/.cache/yay";

    fn cache() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(PATH),
            ..DirEvidence::default()
        }
    }

    #[test]
    fn claims_only_the_cache_in_home() {
        assert_eq!(PATH, format!("{HOME}/.cache/yay"));
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache",
            "/home/ana/.cache/yay/yay-bin",
            "/home/ana/.cache/yay2",
            "/home/bea/.cache/yay",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn removes_exactly_the_cache_without_root_even_with_yay() {
        let with_yay = HostContext {
            commands: BTreeSet::from(["yay".to_string()]),
            ..HostContext::default()
        };
        for host in [HostContext::default(), with_yay] {
            let item = item_at(&DETECTOR, &cache(), &host, 10);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(PATH)
                }
            );
            assert!(!item.clean.needs_root());
            assert_eq!(
                item.clean.display(),
                "rm -rf --one-file-system -- /home/ana/.cache/yay"
            );
        }
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &cache(), &HostContext::default(), 10);
        assert_eq!(item.detector, "yay");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(item.unavailable, None);
    }

    #[test]
    fn a_scan_claims_the_cache_for_yay_not_the_remainder() {
        let tree = Tree::new(HOME)
            .file(".cache/yay/yay-bin/PKGBUILD", 900)
            .file(".cache/other/blob", 20);
        let home = Path::new(HOME);
        let claimed = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            home,
            &HostContext::default(),
        );
        let yay: Vec<_> = claimed.iter().filter(|i| i.detector == "yay").collect();
        assert_eq!(yay.len(), 1, "{claimed:?}");
        assert_eq!(yay[0].path, PathBuf::from(PATH));
        assert_eq!(yay[0].size_bytes, 900);
        assert_eq!(yay[0].category, Category::PackageCaches);

        let rest = remainder(home, &tree.cache_entries(".cache"), &claimed);
        assert_eq!(rest.len(), 1, "{rest:?}");
        assert_eq!(
            rest[0].clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cache/other"
        );
    }
}
