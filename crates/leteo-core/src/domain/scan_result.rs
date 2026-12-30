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

/// The separator of a qualified selection key, `path\0detector\0label`.
///
/// NUL can never occur in a Unix path, so a key holding it is never a plain
/// path, and splitting on it is unambiguous.
const KEY_SEPARATOR: char = '\0';

/// Why a selection key cannot be mapped to one Item of a [`ScanResult`].
///
/// Each variant holds the key as it was sent: a plain path, or a qualified
/// `path\0detector\0label` key (see [`ScanResult::ids_of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionError {
    /// No Item has this key.
    UnknownPath(PathBuf),
    /// More than one Item has this key, so it does not name one Item.
    AmbiguousPath(PathBuf),
}

impl fmt::Display for SelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (lead, key) = match self {
            Self::UnknownPath(key) => ("no Item in this Scan is", key),
            Self::AmbiguousPath(key) => ("more than one Item in this Scan is", key),
        };
        match qualified(key) {
            Some((path, detector, label)) => {
                write!(f, "{lead} the {label:?} of {detector} at {path:?}")
            }
            None => write!(f, "{lead} at {key:?}"),
        }
    }
}

/// The path, detector and label of a qualified key, or `None` for a plain
/// path. A key with other than exactly two separators is no qualified key,
/// and as a path names no Item.
fn qualified(key: &Path) -> Option<(&Path, &str, &str)> {
    let text = key.to_str()?;
    let mut parts = text.split(KEY_SEPARATOR);
    let (path, detector, label) = (parts.next()?, parts.next()?, parts.next()?);
    parts
        .next()
        .is_none()
        .then_some((Path::new(path), detector, label))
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

    /// The id of the one Item each of `keys` names, in the order given.
    ///
    /// A key is either a plain path, naming the one Item at that path, or a
    /// qualified `path\0detector\0label` key, NUL-separated, naming
    /// the one Item with that path, detector and label. The qualified form
    /// lets the user pick one of several Items that share a path, such as
    /// the Docker or Podman Items, which all sit at the engine's data root.
    ///
    /// # Errors
    ///
    /// [`SelectionError::UnknownPath`] if no Item has a key, and
    /// [`SelectionError::AmbiguousPath`] if more than one has.
    pub fn ids_of(&self, keys: &[PathBuf]) -> Result<Vec<ItemId>, SelectionError> {
        // One pass over the Items; `None` marks a key more than one Item has.
        let mut by_path: HashMap<&Path, Option<ItemId>> = HashMap::with_capacity(self.items.len());
        let mut by_triple: HashMap<(&Path, &str, &str), Option<ItemId>> =
            HashMap::with_capacity(self.items.len());
        for (id, item) in self.items() {
            by_path
                .entry(item.path.as_path())
                .and_modify(|found| *found = None)
                .or_insert(Some(id));
            by_triple
                .entry((item.path.as_path(), item.detector, item.label))
                .and_modify(|found| *found = None)
                .or_insert(Some(id));
        }
        keys.iter()
            .map(|key| {
                let found = match qualified(key) {
                    Some(triple) => by_triple.get(&triple),
                    None => by_path.get(key.as_path()),
                };
                match found {
                    Some(Some(id)) => Ok(*id),
                    Some(None) => Err(SelectionError::AmbiguousPath(key.clone())),
                    None => Err(SelectionError::UnknownPath(key.clone())),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Category, CleanMethod, Safety, Staleness};

    fn item(path: &str) -> Item {
        labelled(path, "test", "Test")
    }

    fn labelled(path: &str, detector: &'static str, label: &'static str) -> Item {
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
            detector,
            label,
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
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

    fn key(path: &str, detector: &str, label: &str) -> PathBuf {
        PathBuf::from(format!("{path}\0{detector}\0{label}"))
    }

    fn docker() -> ScanResult {
        ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/")],
            vec![
                labelled("/var/lib/docker", "docker", "Unused images"),
                labelled("/var/lib/docker", "docker", "Volumes"),
                labelled("/home/ana/a/target", "cargo", "Rust target"),
            ],
        )
    }

    #[test]
    fn a_qualified_key_names_one_of_several_items_at_a_path() {
        let scan = docker();
        assert_eq!(
            scan.ids_of(&[
                key("/var/lib/docker", "docker", "Volumes"),
                key("/var/lib/docker", "docker", "Unused images"),
            ]),
            Ok(vec![ItemId(1), ItemId(0)])
        );
        // A plain path still cannot pick one of them.
        assert_eq!(
            scan.ids_of(&[PathBuf::from("/var/lib/docker")]),
            Err(SelectionError::AmbiguousPath(PathBuf::from(
                "/var/lib/docker"
            )))
        );
    }

    #[test]
    fn a_qualified_key_also_names_an_item_alone_at_its_path() {
        let scan = docker();
        assert_eq!(
            scan.ids_of(&[key("/home/ana/a/target", "cargo", "Rust target")]),
            Ok(vec![ItemId(2)])
        );
    }

    #[test]
    fn a_qualified_key_no_item_has_is_refused() {
        let scan = docker();
        for unknown in [
            key("/var/lib/docker", "docker", "Build cache"),
            key("/var/lib/docker", "podman", "Volumes"),
            key("/var/lib/podman", "docker", "Volumes"),
            PathBuf::from("/var/lib/docker\0docker\0Volumes\0extra"),
            PathBuf::from("/var/lib/docker\0docker"),
        ] {
            assert_eq!(
                scan.ids_of(std::slice::from_ref(&unknown)),
                Err(SelectionError::UnknownPath(unknown.clone())),
                "{unknown:?}"
            );
        }
        assert_eq!(
            SelectionError::UnknownPath(key("/var/lib/docker", "docker", "Build cache"))
                .to_string(),
            "no Item in this Scan is the \"Build cache\" of docker at \"/var/lib/docker\""
        );
    }

    #[test]
    fn a_qualified_key_two_items_share_is_refused() {
        let scan = ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/")],
            vec![
                labelled("/var/lib/docker", "docker", "Volumes"),
                labelled("/var/lib/docker", "docker", "Volumes"),
            ],
        );
        let twice = key("/var/lib/docker", "docker", "Volumes");
        assert_eq!(
            scan.ids_of(std::slice::from_ref(&twice)),
            Err(SelectionError::AmbiguousPath(twice.clone()))
        );
        assert_eq!(
            SelectionError::AmbiguousPath(twice).to_string(),
            "more than one Item in this Scan is the \"Volumes\" of docker at \"/var/lib/docker\""
        );
    }
}
