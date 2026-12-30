//! The largest unclaimed files: regular files over 512 MiB on disk that no
//! other Item holds, the [`LIMIT`] largest first.
//!
//! Not a [`Detector`](super::Detector) in the registry but a pass after the
//! walk, like [`vm_image`](super::vm_image): a file is not a directory, and a
//! detector classifies directories only. A file already inside an Item,
//! including a VM image that pass listed, is that Item's, never this one's.
//!
//! Neither is a file another app keeps: one in either libvirt images
//! directory, whose pool libvirt tracks, as [`vm_image`](super::vm_image)
//! leaves out too, or one in a Steam library or Steam's own directories,
//! which Steam owns and Leteo never edits (D17).

use std::path::{Component, Path};

use super::libvirt::{self, SYSTEM_DIR};
use super::{file_staleness, FileEntry};
use crate::domain::{is_unsafe_display_char, Category, CleanMethod, Item, Safety};

/// The id of every Item [`largest`] returns.
pub const ID: &str = "large-file";

/// The name the files are listed under.
pub const LABEL: &str = "Large unclaimed file";

/// The rail screen every Item [`largest`] returns is listed under.
pub const CATEGORY: Category = Category::LargeFilesGames;

/// The on-disk size above which a file is listed: 512 MiB. Exactly 512 MiB
/// is not. A sparse file is measured by the blocks it holds.
pub const THRESHOLD_BYTES: u64 = 512 << 20;

/// The most files listed, the largest kept.
pub const LIMIT: usize = 50;

/// The caution on every Item.
const NOTE: &str = "No tool owns this file, so nothing will bring it back. \
     Check what it is before removing it. It can be moved to another disk \
     instead.";

/// One amber Item per unclaimed file in `files` above [`THRESHOLD_BYTES`]
/// on disk, at most [`LIMIT`] of them: [`largest_with`] at the production
/// threshold and limit.
pub fn largest(home: &Path, files: &[FileEntry], claimed: &[Item]) -> Vec<Item> {
    largest_with(home, files, claimed, THRESHOLD_BYTES, LIMIT)
}

/// One amber Item per file in `files` above `threshold_bytes` on disk,
/// removed as a tree: the `limit` largest, ties by path ascending.
///
/// A file is left out when it is inside a `claimed` Item (by path component,
/// so `/a/b2` is not inside `/a/b`); when it lies in either libvirt images
/// directory, the session's under `home` or the system's; when it is
/// Steam's (D17): any component of its path is `steamapps`, ignoring ASCII
/// case, or it lies under `home`'s `.local/share/Steam` or `.steam`; or when
/// its path is not valid UTF-8 or holds a control or bidi formatting
/// character (as [`classify_with`](super::classify_with) refuses). An Item's
/// staleness is the file's own mtime when the walk read it, and Unknown
/// otherwise. Every Item is Your call, so none is pre-selected, however old
/// (D16).
pub fn largest_with(
    home: &Path,
    files: &[FileEntry],
    claimed: &[Item],
    threshold_bytes: u64,
    limit: usize,
) -> Vec<Item> {
    let session = libvirt::session_dir(home);
    let mut kept: Vec<&FileEntry> = files
        .iter()
        .filter(|f| {
            f.size_bytes > threshold_bytes
                && !f.path.starts_with(&session)
                && !f.path.starts_with(SYSTEM_DIR)
                && !is_steams(home, &f.path)
                && f.path
                    .to_str()
                    .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
                && !claimed.iter().any(|item| f.path.starts_with(&item.path))
        })
        .collect();
    kept.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    kept.truncate(limit);
    kept.into_iter()
        .map(|f| Item {
            path: f.path.clone(),
            category: CATEGORY,
            safety: Safety::YourCall,
            clean: CleanMethod::RemoveTree {
                path: f.path.clone(),
            },
            size_bytes: f.size_bytes,
            staleness: file_staleness(f),
            orphaned: false,
            project: None,
            detector: ID,
            label: LABEL,
            recurrence_tip: None,
            note: Some(NOTE),
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        })
        .collect()
}

/// Whether `path` is a file Steam keeps, which Leteo never edits (D17): one
/// under a `steamapps` component, matched ignoring ASCII case, where every
/// Steam library folder keeps its games, the default, the Flatpak's and any
/// other `libraryfolders.vdf` lists alike; or one under Steam's own
/// directories in `home`, `.local/share/Steam` and `.steam`.
fn is_steams(home: &Path, path: &Path) -> bool {
    path.starts_with(home.join(".local/share/Steam"))
        || path.starts_with(home.join(".steam"))
        || path.components().any(|c| match c {
            Component::Normal(name) => name.eq_ignore_ascii_case("steamapps"),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{Tree, HOME};
    use crate::detectors::scan::{category_result, Findings};
    use crate::domain::{Settings, Staleness};
    use std::path::PathBuf;

    const GIB: u64 = 1 << 30;

    fn listed(files: &[FileEntry], claimed: &[Item]) -> Vec<PathBuf> {
        largest(Path::new(HOME), files, claimed)
            .into_iter()
            .map(|item| item.path)
            .collect()
    }

    fn entry(path: &str, size_bytes: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size_bytes,
            modified: None,
        }
    }

    #[test]
    fn a_2_gib_file_is_one_amber_item_removed_as_a_tree() {
        let tree = Tree::new(HOME).file("isos/arch.iso", 2 * GIB);
        let items = largest(Path::new(HOME), &tree.files(), &[]);
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        let path = PathBuf::from("/home/ana/isos/arch.iso");
        assert_eq!(item.path, path);
        assert_eq!(item.size_bytes, 2 * GIB);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.category, Category::LargeFilesGames);
        assert_eq!(item.detector, "large-file");
        assert_eq!(item.label, LABEL);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert!(!item.orphaned);
        assert_eq!(item.note, Some(NOTE));
        assert!(NOTE.contains("moved to another disk"), "{NOTE}");
        assert_eq!(item.project, None);
        assert_eq!(item.recurrence_tip, None);
        assert_eq!(item.owner, None);
        assert_eq!(item.unavailable, None);
        assert_eq!(item.toolchain, None);
        assert_eq!(item.snapshot, None);
    }

    #[test]
    fn exactly_the_threshold_is_not_listed_and_one_byte_more_is() {
        let tree = Tree::new(HOME)
            .file("at.bin", THRESHOLD_BYTES)
            .file("over.bin", THRESHOLD_BYTES + 1);
        assert_eq!(
            listed(&tree.files(), &[]),
            [PathBuf::from("/home/ana/over.bin")]
        );
    }

    #[test]
    fn largest_with_compares_against_the_given_threshold_and_limit() {
        let tree = Tree::new(HOME)
            .file("at.bin", 4096)
            .file("big.bin", 8192)
            .file("over.bin", 4097);
        let paths: Vec<_> = largest_with(Path::new(HOME), &tree.files(), &[], 4096, 1)
            .into_iter()
            .map(|item| item.path)
            .collect();
        assert_eq!(paths, [PathBuf::from("/home/ana/big.bin")]);
    }

    #[test]
    fn a_file_inside_a_claimed_item_is_skipped_but_its_prefix_sibling_is_not() {
        // Only the claim's path matters, so any Item at `/a/b` will do.
        let claimed = largest(Path::new(HOME), &[entry("/a/b", 2 * GIB)], &[]);
        let tree = Tree::new("/")
            .file("a/b/inside.bin", 2 * GIB)
            .file("a/b2/sibling.bin", 2 * GIB);
        assert_eq!(
            listed(&tree.files(), &claimed),
            [PathBuf::from("/a/b2/sibling.bin")]
        );
    }

    #[test]
    fn a_claimed_file_itself_is_skipped() {
        let files = [entry("/home/ana/x.bin", 2 * GIB)];
        let claimed = largest(Path::new(HOME), &files, &[]);
        assert_eq!(largest(Path::new(HOME), &files, &claimed), []);
    }

    #[test]
    fn more_than_limit_candidates_keep_the_largest_with_ties_by_path() {
        let mut tree = Tree::new(HOME);
        for i in 0..LIMIT + 5 {
            tree = tree.file(&format!("f{i:02}.bin"), THRESHOLD_BYTES + 1 + i as u64);
        }
        tree = tree
            .file("tie-b.bin", THRESHOLD_BYTES + 1000)
            .file("tie-a.bin", THRESHOLD_BYTES + 1000);
        let items = largest(Path::new(HOME), &tree.files(), &[]);
        assert_eq!(items.len(), LIMIT);
        let names: Vec<_> = items
            .iter()
            .map(|i| i.path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(names[0], "tie-a.bin");
        assert_eq!(names[1], "tie-b.bin");
        assert_eq!(names[2], format!("f{:02}.bin", LIMIT + 4));
        assert_eq!(names[LIMIT - 1], "f07.bin");
        assert!(items
            .windows(2)
            .all(|w| w[0].size_bytes > w[1].size_bytes || w[0].path < w[1].path));
    }

    #[test]
    fn equal_sizes_are_ordered_by_path_whatever_the_input_order() {
        let files = [
            entry("/home/ana/c.bin", 2 * GIB),
            entry("/home/ana/a.bin", 2 * GIB),
            entry("/home/ana/b.bin", 2 * GIB),
        ];
        assert_eq!(
            listed(&files, &[]),
            ["/home/ana/a.bin", "/home/ana/b.bin", "/home/ana/c.bin"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_path_with_a_bidi_or_control_character_is_skipped() {
        let files = [
            entry("/home/ana/a\u{202e}b.bin", 2 * GIB),
            entry("/home/ana/a\nb.bin", 2 * GIB),
            entry("/home/ana/a\u{1b}b.bin", 2 * GIB),
        ];
        assert_eq!(largest(Path::new(HOME), &files, &[]), []);
    }

    #[test]
    fn a_file_in_a_steam_library_or_steams_own_directories_is_skipped() {
        let tree = Tree::new("/")
            .file("home/ana/.local/share/Steam/steamapps/common/Game/data.pak", 2 * GIB)
            .file("home/ana/.local/share/Steam/ubuntu12_32/runtime.tar", 2 * GIB)
            .file("mnt/games/SteamLibrary/steamapps/common/Game/data.pak", 2 * GIB)
            .file("mnt/games/SteamLibrary/SteamApps/common/Old/data.pak", 2 * GIB)
            .file(
                "home/ana/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Game/a.bin",
                2 * GIB,
            )
            .file("home/ana/.steam/debian-installation/big.bin", 2 * GIB)
            .file("home/ana/videos/steamapps-notes.bin", 2 * GIB)
            .file("home/ana/.steamy/kept.bin", 2 * GIB);
        assert_eq!(
            listed(&tree.files(), &[]),
            [
                "/home/ana/.steamy/kept.bin",
                "/home/ana/videos/steamapps-notes.bin"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn a_file_in_either_libvirt_images_directory_is_skipped() {
        let tree = Tree::new("/")
            .file("home/ana/.local/share/libvirt/images/disk.raw", 2 * GIB)
            .file("var/lib/libvirt/images/disk.raw", 2 * GIB)
            .file("home/ana/vms/disk.raw", 2 * GIB);
        assert_eq!(
            listed(&tree.files(), &[]),
            [PathBuf::from("/home/ana/vms/disk.raw")]
        );
    }

    // A non-UTF-8 path needs `std::os`, which this crate may not use;
    // src-tauri's scan tests cover it.

    #[test]
    fn staleness_is_the_file_mtime_when_read_and_unknown_otherwise() {
        let tree = Tree::new(HOME)
            .file("old.bin", 2 * GIB)
            .mtime("old.bin", 1_500_000_000)
            .file("unread.bin", 2 * GIB);
        let staleness: Vec<_> = largest(Path::new(HOME), &tree.files(), &[])
            .into_iter()
            .map(|item| item.staleness)
            .collect();
        assert_eq!(
            staleness,
            [
                Staleness::EvidenceMtime {
                    file: "old.bin".into(),
                    at: 1_500_000_000,
                },
                Staleness::Unknown,
            ]
        );
    }

    #[test]
    fn the_listed_command_is_rm_one_file_system_and_nothing_is_preselected() {
        let tree = Tree::new(HOME)
            .file("isos/arch.iso", 2 * GIB)
            .mtime("isos/arch.iso", 1_500_000_000);
        let items = largest(Path::new(HOME), &tree.files(), &[]);
        let found = Findings {
            items: items.into_iter().map(|i| (i, true)).collect(),
            ..Findings::default()
        };
        let result = category_result(
            ID,
            CATEGORY,
            LABEL,
            found,
            1_800_000_000,
            &Settings::default(),
        );
        assert_eq!(result.items.len(), 1);
        assert_eq!(
            result.items[0].command,
            "rm -rf --one-file-system -- /home/ana/isos/arch.iso"
        );
        assert!(!result.items[0].preselected);
    }
}
