//! Chromium-family browser caches: Chromium, Google Chrome and Brave, under
//! `~/.cache/<browser>/<profile>/`.
//!
//! Only `Cache` and `Code Cache` are claimed; the profile's own data in
//! `~/.config/<browser>` is never touched.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims each profile's `Cache` and `Code Cache` as Items of their own, with
/// a note to close the browser first: a running browser keeps writing to them.
pub const DETECTOR: Detector = Detector {
    id: "chromium",
    label: "Browser cache",
    signature: Signature::PathPattern {
        patterns: &[
            "~/.cache/chromium/*/Cache",
            "~/.cache/chromium/*/Code Cache",
            "~/.cache/google-chrome/*/Cache",
            "~/.cache/google-chrome/*/Code Cache",
            "~/.cache/BraveSoftware/Brave-Browser/*/Cache",
            "~/.cache/BraveSoftware/Brave-Browser/*/Code Cache",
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
    note: Some("Close the browser first."),
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{CleanMethod, DirEvidence, HostContext};
    use std::path::PathBuf;

    #[test]
    fn claims_the_caches_of_each_browser_and_profile() {
        for path in [
            "/home/ana/.cache/chromium/Default/Cache",
            "/home/ana/.cache/chromium/Profile 1/Code Cache",
            "/home/ana/.cache/google-chrome/Default/Cache",
            "/home/ana/.cache/BraveSoftware/Brave-Browser/Default/Code Cache",
        ] {
            assert!(matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn never_claims_the_profile_or_its_data() {
        for path in [
            "/home/ana/.cache/chromium",
            "/home/ana/.cache/chromium/Default",
            "/home/ana/.cache/chromium/Cache",
            "/home/ana/.config/chromium/Default/Cache",
            "/home/ana/.cache/BraveSoftware/Default/Cache",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn item_regenerates_and_says_to_close_the_browser() {
        let path = PathBuf::from("/home/ana/.cache/google-chrome/Default/Code Cache");
        let dir = DirEvidence {
            path: path.clone(),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 10);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.label, "Browser cache");
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert!(item.note.is_some());
    }
}
