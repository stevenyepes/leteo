//! Zen Browser's disk cache, `~/.cache/zen/<profile>/cache2`.
//!
//! Zen is a Firefox fork that keeps its profiles' caches straight under
//! `~/.cache/zen`, with no `firefox/` level. Only `cache2` is claimed: the
//! profile beside it, in `~/.zen`, holds the user's bookmarks, history and
//! passwords, and is never touched.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims each profile's `cache2` as its own Item, with a note to close Zen
/// first: a running Zen keeps writing to it.
pub const DETECTOR: Detector = Detector {
    id: "zen",
    label: "Zen cache",
    signature: Signature::PathPattern {
        patterns: &["~/.cache/zen/*/cache2"],
    },
    category: Category::SystemApps,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some("Close Zen first."),
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{CleanMethod, DirEvidence, HostContext};
    use std::path::PathBuf;

    #[test]
    fn claims_each_profiles_cache2_only() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.cache/zen/j5nrpslo.Default (release)/cache2"
        ));
        for path in [
            "/home/ana/.cache/zen",
            "/home/ana/.cache/zen/j5nrpslo.Default (release)",
            "/home/ana/.cache/zen/j5nrpslo.Default (release)/startupCache",
            "/home/ana/.cache/zen/j5nrpslo.Default (release)/cache2/entries",
            "/home/ana/.zen/j5nrpslo.Default (release)/cache2",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn item_regenerates_and_says_to_close_zen() {
        let path = PathBuf::from("/home/ana/.cache/zen/abc.Default (release)/cache2");
        let dir = DirEvidence {
            path: path.clone(),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 10);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert_eq!(item.note, Some("Close Zen first."));
    }
}
