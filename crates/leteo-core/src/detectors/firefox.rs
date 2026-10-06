//! Firefox's disk cache, `~/.cache/mozilla/firefox/<profile>/cache2`.
//!
//! Only `cache2` is claimed: the profile beside it, in `~/.mozilla`, holds the
//! user's bookmarks, history and passwords, and is never touched.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims each profile's `cache2` as its own Item, with a note to close
/// Firefox first: a running Firefox keeps writing to it.
pub const DETECTOR: Detector = Detector {
    id: "firefox",
    label: "Firefox cache",
    signature: Signature::PathPattern {
        patterns: &["~/.cache/mozilla/firefox/*/cache2"],
    },
    category: Category::SystemApps,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some("Close Firefox first."),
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
            "/home/ana/.cache/mozilla/firefox/abc123.default-release/cache2"
        ));
        for path in [
            "/home/ana/.cache/mozilla/firefox/abc123.default-release",
            "/home/ana/.cache/mozilla/firefox/abc123.default-release/startupCache",
            "/home/ana/.mozilla/firefox/abc123.default-release/cache2",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn item_regenerates_and_says_to_close_firefox() {
        let path = PathBuf::from("/home/ana/.cache/mozilla/firefox/abc.default/cache2");
        let dir = DirEvidence {
            path: path.clone(),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 10);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert_eq!(item.note, Some("Close Firefox first."));
    }
}
