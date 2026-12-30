//! Loose virtual machine disk images: `.qcow2`, `.vdi`, `.vmdk`, `.vhd` and
//! `.vhdx` files over 1 GiB that libvirt does not keep.
//!
//! Not a [`Detector`](super::Detector) in the registry but a pass after the
//! walk, like [`libvirt`] (D38): an image is a file, and a
//! detector classifies directories only. Images in libvirt's images
//! directories are that pass's, never this one's. A loose image belongs to
//! Large files & games, beside the other files the user decides on (D238).

use std::path::Path;

use super::libvirt::{self, SYSTEM_DIR};
use super::{file_staleness, FileEntry};
use crate::domain::{is_unsafe_display_char, Category, CleanMethod, Item, Safety};

/// The id of every Item [`images`] returns.
pub const ID: &str = "vm-image";

/// The name the images are listed under.
pub const LABEL: &str = "VM disk image";

/// The rail screen every Item [`images`] returns is listed under.
pub const CATEGORY: Category = Category::LargeFilesGames;

/// The on-disk size above which an image is listed: 1 GiB. Exactly 1 GiB is
/// not. A sparse image is measured by the blocks it holds, not by the length
/// it could grow to (D252).
pub const THRESHOLD_BYTES: u64 = 1 << 30;

/// The extensions of a disk image, matched ignoring ASCII case.
pub const EXTENSIONS: [&str; 5] = ["qcow2", "vdi", "vmdk", "vhd", "vhdx"];

/// The caution on every Item. A move keeps the image but breaks any VM
/// definition that names its path, so the note says so.
const NOTE: &str = "A virtual machine's whole disk. Everything on it is lost. \
     It can be moved to another disk instead, but a VM defined in \
     virt-manager, GNOME Boxes or VirtualBox that points at this path will \
     break, and the VM must be shut down first.";

/// One amber Item per file in `files` with an image extension and above
/// [`THRESHOLD_BYTES`] on disk, removed as a tree: [`images_over`] at the
/// production threshold.
pub fn images(home: &Path, files: &[FileEntry], claimed: &[Item]) -> Vec<Item> {
    images_over(home, files, claimed, THRESHOLD_BYTES)
}

/// One amber Item per file in `files` with an image extension and above
/// `threshold_bytes` on disk, removed as a tree.
///
/// A file is left out when it lies in either libvirt images directory, the
/// session's under `home` or the system's, when it is inside a `claimed`
/// Item, or when its path is not valid UTF-8 or holds a control or bidi
/// formatting character (as [`classify_with`](super::classify_with) refuses).
/// An Item's staleness is the image's own mtime when the walk read it, and
/// Unknown otherwise. Every Item is Your call, so none is pre-selected,
/// however old (D16).
pub fn images_over(
    home: &Path,
    files: &[FileEntry],
    claimed: &[Item],
    threshold_bytes: u64,
) -> Vec<Item> {
    let session = libvirt::session_dir(home);
    files
        .iter()
        .filter(|f| {
            f.size_bytes > threshold_bytes
                && is_image(&f.path)
                && !f.path.starts_with(&session)
                && !f.path.starts_with(SYSTEM_DIR)
                && f.path
                    .to_str()
                    .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
                && !claimed.iter().any(|item| f.path.starts_with(&item.path))
        })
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

/// Whether `path` ends in one of the [`EXTENSIONS`].
fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{Tree, HOME};
    use crate::detectors::scan::{category_result, Findings};
    use crate::domain::{ItemId, Plan, ScanResult, Settings, Staleness};
    use std::path::PathBuf;

    const GIB: u64 = 1 << 30;

    fn listed(tree: &Tree, claimed: &[Item]) -> Vec<PathBuf> {
        images(Path::new(HOME), &tree.files(), claimed)
            .into_iter()
            .map(|item| item.path)
            .collect()
    }

    #[test]
    fn a_2_gib_qcow2_is_one_amber_item_and_a_100_mib_one_is_none() {
        let tree = Tree::new(HOME)
            .file("vms/arch.qcow2", 2 << 30)
            .file("vms/small.qcow2", 100 << 20);
        let items = images(Path::new(HOME), &tree.files(), &[]);
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        let path = PathBuf::from("/home/ana/vms/arch.qcow2");
        assert_eq!(item.path, path);
        assert_eq!(item.size_bytes, 2 << 30);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.category, Category::LargeFilesGames);
        assert_eq!(item.detector, ID);
        assert_eq!(item.label, LABEL);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/vms/arch.qcow2"
        );
    }

    #[test]
    fn exactly_the_threshold_is_not_listed_and_one_byte_more_is() {
        let tree = Tree::new(HOME)
            .file("at.qcow2", THRESHOLD_BYTES)
            .file("over.qcow2", THRESHOLD_BYTES + 1);
        assert_eq!(listed(&tree, &[]), [PathBuf::from("/home/ana/over.qcow2")]);
    }

    #[test]
    fn images_over_compares_against_the_given_threshold() {
        let tree = Tree::new(HOME)
            .file("at.qcow2", 4096)
            .file("over.qcow2", 4097);
        let paths: Vec<_> = images_over(Path::new(HOME), &tree.files(), &[], 4096)
            .into_iter()
            .map(|item| item.path)
            .collect();
        assert_eq!(paths, [PathBuf::from("/home/ana/over.qcow2")]);
    }

    #[test]
    fn staleness_is_the_image_mtime_when_read_and_unknown_otherwise() {
        let tree = Tree::new(HOME)
            .file("old.qcow2", 2 * GIB)
            .mtime("old.qcow2", 1_500_000_000)
            .file("unread.qcow2", 2 * GIB);
        let staleness: Vec<_> = images(Path::new(HOME), &tree.files(), &[])
            .into_iter()
            .map(|item| item.staleness)
            .collect();
        assert_eq!(
            staleness,
            [
                Staleness::EvidenceMtime {
                    file: "old.qcow2".into(),
                    at: 1_500_000_000,
                },
                Staleness::Unknown,
            ]
        );
    }

    #[test]
    fn every_image_extension_matches_in_any_case_and_others_do_not() {
        let tree = Tree::new(HOME)
            .file("a.qcow2", 2 * GIB)
            .file("b.vdi", 2 * GIB)
            .file("c.vmdk", 2 * GIB)
            .file("d.vhd", 2 * GIB)
            .file("e.vhdx", 2 * GIB)
            .file("f.VMDK", 2 * GIB)
            .file("g.iso", 2 * GIB)
            .file("h.img", 2 * GIB)
            .file("qcow2", 2 * GIB);
        let names: Vec<_> = listed(&tree, &[])
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["a.qcow2", "b.vdi", "c.vmdk", "d.vhd", "e.vhdx", "f.VMDK"]
        );
    }

    #[test]
    fn libvirt_images_and_claimed_files_are_skipped() {
        let tree = Tree::new("/")
            .file("home/ana/.local/share/libvirt/images/arch.qcow2", 2 * GIB)
            .file("var/lib/libvirt/images/win11.qcow2", 2 * GIB)
            .file("home/ana/proj/target/disk.vmdk", 2 * GIB)
            .file("home/ana/vms/keep.vdi", 2 * GIB);
        let claimed = images(
            Path::new(HOME),
            &[FileEntry {
                path: PathBuf::from("/home/ana/proj/target/disk.vmdk"),
                size_bytes: 2 * GIB,
                modified: None,
            }],
            &[],
        );
        let claimed = [Item {
            path: PathBuf::from("/home/ana/proj/target"),
            ..claimed[0].clone()
        }];
        assert_eq!(
            listed(&tree, &claimed),
            [PathBuf::from("/home/ana/vms/keep.vdi")]
        );
    }

    #[test]
    fn an_unsafe_path_is_skipped() {
        let files = [FileEntry {
            path: PathBuf::from("/home/ana/a\u{202e}b.qcow2"),
            size_bytes: 2 * GIB,
            modified: None,
        }];
        assert_eq!(images(Path::new(HOME), &files, &[]), []);
    }

    #[test]
    fn no_image_is_preselected_but_each_is_plannable() {
        let tree = Tree::new(HOME)
            .file("vms/arch.qcow2", 2 * GIB)
            .mtime("vms/arch.qcow2", 1_500_000_000);
        let items = images(Path::new(HOME), &tree.files(), &[]);
        let found = Findings {
            items: items.iter().cloned().map(|i| (i, true)).collect(),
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
        assert!(!result.items[0].preselected);
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        assert!(Plan::from_selection(&scan, &[ItemId(0)], &[]).is_ok());
    }

    #[test]
    fn the_note_offers_a_move_and_warns_a_vm_definition_breaks() {
        let tree = Tree::new(HOME).file("vms/arch.qcow2", 2 * GIB);
        let items = images(Path::new(HOME), &tree.files(), &[]);
        let note = items[0].note.unwrap_or_default();
        assert!(!note.contains("planned"), "{note}");
        assert!(note.contains("moved to another disk"), "{note}");
        for manager in ["virt-manager", "GNOME Boxes", "VirtualBox"] {
            assert!(note.contains(manager), "{note}");
        }
        assert!(note.contains("shut down"), "{note}");
    }
}
