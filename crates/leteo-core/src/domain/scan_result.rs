use std::path::{Path, PathBuf};

use super::Item;

/// Names one Item of a [`ScanResult`]: its position in Scan order.
///
/// An id is scoped to the one ScanResult it came from. Ids are not stable
/// across Scans: the same path may get a different id next time.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct ItemId(pub(crate) usize);

/// What one Scan found: the Items, plus the context a Plan is checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanResult {
    home: PathBuf,
    mount_points: Vec<PathBuf>,
    items: Vec<Item>,
}

impl ScanResult {
    /// Holds `items` in Scan order; `ItemId(i)` is the Item at position `i`.
    pub fn new(home: PathBuf, mount_points: Vec<PathBuf>, items: Vec<Item>) -> Self {
        Self {
            home,
            mount_points,
            items,
        }
    }

    /// The user's home directory.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Every mount point on the machine. The caller passes every
    /// [`VolumeMount::target`](super::VolumeMount::target) of every detected
    /// Volume.
    pub fn mount_points(&self) -> &[PathBuf] {
        &self.mount_points
    }

    /// The Item `id` names, or `None` if no Item is at that position.
    pub fn item(&self, id: ItemId) -> Option<&Item> {
        self.items.get(id.0)
    }

    /// Every Item with its id, in Scan order.
    pub fn items(&self) -> impl Iterator<Item = (ItemId, &Item)> {
        self.items
            .iter()
            .enumerate()
            .map(|(index, item)| (ItemId(index), item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Category, CleanMethod, Safety, Staleness};

    fn item(path: &str) -> Item {
        Item {
            path: PathBuf::from(path),
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            clean: CleanMethod::RemoveTree {
                path: PathBuf::from(path),
            },
            size_bytes: 1024,
            staleness: Staleness::Unknown,
            orphaned: false,
            project: None,
            detector: "test",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
        }
    }

    fn scan() -> ScanResult {
        ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/"), PathBuf::from("/home")],
            vec![item("/home/ana/a/target"), item("/home/ana/b/target")],
        )
    }

    #[test]
    fn ids_are_scan_positions() {
        let scan = scan();
        let ids: Vec<(ItemId, &Path)> = scan
            .items()
            .map(|(id, item)| (id, item.path.as_path()))
            .collect();
        assert_eq!(
            ids,
            vec![
                (ItemId(0), Path::new("/home/ana/a/target")),
                (ItemId(1), Path::new("/home/ana/b/target")),
            ]
        );
        for (id, item) in scan.items() {
            assert_eq!(scan.item(id), Some(item));
        }
        assert_eq!(scan.home(), Path::new("/home/ana"));
        assert_eq!(
            scan.mount_points(),
            [PathBuf::from("/"), PathBuf::from("/home")]
        );
    }

    #[test]
    fn an_out_of_range_id_finds_nothing() {
        let scan = scan();
        assert_eq!(scan.item(ItemId(2)), None);
        assert_eq!(scan.item(ItemId(usize::MAX)), None);
        let empty = ScanResult::new(PathBuf::from("/home/ana"), Vec::new(), Vec::new());
        assert_eq!(empty.item(ItemId(0)), None);
        assert_eq!(empty.items().count(), 0);
    }
}
