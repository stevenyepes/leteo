//! VS Code caches, for each of its builds: Microsoft's `Code`, `Code - OSS`
//! and `VSCodium`.
//!
//! Only the cache directories under `~/.config/<build>/` are claimed; the
//! settings, extensions and workspace state beside them never are.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims `Cache`, `CachedData` and `CachedExtensionVSIXs` under each build's
/// config directory, each as its own Item.
pub const DETECTOR: Detector = Detector {
    id: "vscode",
    label: "VS Code cache",
    signature: Signature::PathPattern {
        patterns: &[
            "~/.config/Code/Cache",
            "~/.config/Code/CachedData",
            "~/.config/Code/CachedExtensionVSIXs",
            "~/.config/Code - OSS/Cache",
            "~/.config/Code - OSS/CachedData",
            "~/.config/Code - OSS/CachedExtensionVSIXs",
            "~/.config/VSCodium/Cache",
            "~/.config/VSCodium/CachedData",
            "~/.config/VSCodium/CachedExtensionVSIXs",
        ],
    },
    category: Category::SystemApps,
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
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{CleanMethod, DirEvidence, HostContext};
    use std::path::PathBuf;

    #[test]
    fn claims_the_caches_of_each_build() {
        for path in [
            "/home/ana/.config/Code/Cache",
            "/home/ana/.config/Code - OSS/CachedData",
            "/home/ana/.config/VSCodium/CachedExtensionVSIXs",
        ] {
            assert!(matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn never_claims_settings_or_the_config_dir() {
        for path in [
            "/home/ana/.config/Code",
            "/home/ana/.config/Code/User",
            "/home/ana/.config/Code/Cache/Cache_Data",
            "/home/ana/.vscode/extensions",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn item_regenerates_and_removes_the_tree() {
        let path = PathBuf::from("/home/ana/.config/Code - OSS/Cache");
        let dir = DirEvidence {
            path: path.clone(),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 10);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.label, "VS Code cache");
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
    }
}
