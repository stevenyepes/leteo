//! The freedesktop thumbnail cache, `~/.cache/thumbnails`.
//!
//! File managers and image viewers write a small PNG per file they preview,
//! and write it again the next time that file is shown.

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims `~/.cache/thumbnails` as one Item.
///
/// Its staleness is [`StalenessSignal::Unknown`]: thumbnails are written as
/// files are previewed, so no one file dates the cache's last use. With
/// `Unknown`, and never orphaned, it is never pre-selected (D16).
pub const DETECTOR: Detector = Detector {
    id: "thumbnails",
    label: "Thumbnails",
    signature: Signature::KnownPath {
        path: "~/.cache/thumbnails",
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
    use crate::domain::{CleanMethod, DirEvidence, HostContext, Staleness};
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.cache/thumbnails";

    #[test]
    fn claims_only_the_thumbnail_dir_in_home() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cache/thumbnails/normal",
            "/home/ana/.thumbnails",
            "/home/bea/.cache/thumbnails",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn item_is_system_apps_regenerates_and_removes_the_tree() {
        let dir = DirEvidence {
            path: PathBuf::from(PATH),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 2048);
        assert_eq!(item.detector, "thumbnails");
        assert_eq!(item.label, "Thumbnails");
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
        assert_eq!(item.note, None);
    }
}
