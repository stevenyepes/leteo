//! JetBrains IDE caches, `~/.cache/JetBrains/<product><version>`.
//!
//! Each IDE install keeps its indexes and caches in its own directory, which
//! it rebuilds on the next start.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims each `~/.cache/JetBrains/*` directory as its own Item, so every
/// product and version is chosen on its own. `~/.cache/JetBrains` itself is
/// never claimed.
pub const DETECTOR: Detector = Detector {
    id: "jetbrains",
    label: "JetBrains IDE cache",
    signature: Signature::PathPattern {
        patterns: &["~/.cache/JetBrains/*"],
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
    fn claims_each_product_dir_but_not_the_parent() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.cache/JetBrains/IntelliJIdea2025.2"
        ));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.cache/JetBrains/PyCharm2024.3"
        ));
        for path in [
            "/home/ana/.cache/JetBrains",
            "/home/ana/.cache/JetBrains/IntelliJIdea2025.2/caches",
            "/home/ana/.config/JetBrains/IntelliJIdea2025.2",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn item_regenerates_and_removes_the_tree() {
        let path = PathBuf::from("/home/ana/.cache/JetBrains/IntelliJIdea2025.2");
        let dir = DirEvidence {
            path: path.clone(),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 10);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.label, "JetBrains IDE cache");
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
    }
}
