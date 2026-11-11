use std::collections::HashMap;
use std::fmt;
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

/// Why a selected path cannot be mapped to one Item of a [`ScanResult`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionError {
    /// No Item has this path.
    UnknownPath(PathBuf),
    /// More than one Item has this path, so it does not name one Item.
    AmbiguousPath(PathBuf),
}

impl fmt::Display for SelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownPath(path) => write!(f, "no Item in this Scan is at {path:?}"),
            Self::AmbiguousPath(path) => {
                write!(f, "more than one Item in this Scan is at {path:?}")
            }
        }
    }
}

impl std::error::Error for SelectionError {}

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

    /// The id of the one Item at each of `paths`, in the order given.
    ///
    /// # Errors
    ///
    /// [`SelectionError::UnknownPath`] if no Item is at a path, and
    /// [`SelectionError::AmbiguousPath`] if more than one is.
    pub fn ids_of(&self, paths: &[PathBuf]) -> Result<Vec<ItemId>, SelectionError> {
        // One pass over the Items; `None` marks a path more than one Item has.
        let mut by_path: HashMap<&Path, Option<ItemId>> = HashMap::with_capacity(self.items.len());
        for (id, item) in self.items() {
            by_path
                .entry(item.path.as_path())
                .and_modify(|found| *found = None)
                .or_insert(Some(id));
        }
        paths
            .iter()
            .map(|path| match by_path.get(path.as_path()) {
                Some(Some(id)) => Ok(*id),
                Some(None) => Err(SelectionError::AmbiguousPath(path.clone())),
                None => Err(SelectionError::UnknownPath(path.clone())),
            })
            .collect()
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
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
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

    #[test]
    fn ids_of_maps_each_path_to_its_item_in_the_order_given() {
        let scan = scan();
        let paths = [
            PathBuf::from("/home/ana/b/target"),
            PathBuf::from("/home/ana/a/target"),
        ];
        assert_eq!(scan.ids_of(&paths), Ok(vec![ItemId(1), ItemId(0)]));
        assert_eq!(scan.ids_of(&[]), Ok(Vec::new()));
    }

    #[test]
    fn ids_of_maps_a_path_named_twice_to_its_item_twice() {
        let scan = scan();
        let paths = [
            PathBuf::from("/home/ana/a/target"),
            PathBuf::from("/home/ana/b/target"),
            PathBuf::from("/home/ana/a/target"),
        ];
        assert_eq!(
            scan.ids_of(&paths),
            Ok(vec![ItemId(0), ItemId(1), ItemId(0)])
        );
    }

    #[test]
    fn ids_of_refuses_a_path_no_item_has() {
        let scan = scan();
        let unknown = PathBuf::from("/home/ana/c/target");
        assert_eq!(
            scan.ids_of(&[PathBuf::from("/home/ana/a/target"), unknown.clone()]),
            Err(SelectionError::UnknownPath(unknown.clone()))
        );
        assert_eq!(
            SelectionError::UnknownPath(unknown).to_string(),
            "no Item in this Scan is at \"/home/ana/c/target\""
        );
    }

    #[test]
    fn ids_of_refuses_a_path_more_than_one_item_has() {
        let twice = PathBuf::from("/home/ana/a/target");
        let scan = ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/")],
            vec![
                item("/home/ana/a/target"),
                item("/home/ana/b/target"),
                item("/home/ana/a/target"),
            ],
        );
        assert_eq!(
            scan.ids_of(&[PathBuf::from("/home/ana/b/target"), twice.clone()]),
            Err(SelectionError::AmbiguousPath(twice.clone()))
        );
        assert_eq!(
            SelectionError::AmbiguousPath(twice).to_string(),
            "more than one Item in this Scan is at \"/home/ana/a/target\""
        );
    }
}
