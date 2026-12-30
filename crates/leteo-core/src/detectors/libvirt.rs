//! libvirt's disk images: the session's, in `~/.local/share/libvirt/images`,
//! and the system's, in `/var/lib/libvirt/images`.
//!
//! Not a [`Detector`](super::Detector) in the registry but a pass after the
//! walk, like [`cache_remainder`](super::cache_remainder) (D38): an image is a
//! file, and a detector classifies directories only. Each pass takes the
//! regular files the walk reached, as [`FileEntry`]s, and lists one Item per
//! file directly inside its images directory. A disk image is a whole virtual
//! machine's disk, so every Item is the user's call and none is pre-selected.
//! A file is skipped when its path is not valid UTF-8 or holds a control or
//! bidi formatting character, when its name starts with `-`, or when it lies
//! inside an Item another detector claimed.
//!
//! A session image that is a volume of the session's default pool is removed
//! by `virsh --connect qemu:///session vol-delete <path>`, so libvirt forgets
//! it too; any other is removed as a file. The engine asks with
//! [`VOL_LIST_ARGV`]. When it could not be asked, or its answer leaves a file
//! in doubt, that file is listed but unavailable: removing a volume behind
//! libvirt's back would leave its pool wrong, so doubt never becomes a plain
//! `rm`. With no `virsh` on the machine there is no libvirt client to forget
//! anything, and the file is removed as one. The Plan runs
//! the command only for the image's own path.
//!
//! A system image is root's. Leteo never removes it: its Item is unavailable,
//! naming the `sudo virsh --connect qemu:///system vol-delete <path>` the user
//! may run themselves, and the Category says permission was denied. That
//! command is never a [`PrivilegedOp`](crate::domain::PrivilegedOp), and the
//! Plan refuses it twice: the Item is unavailable, and `sudo` is a wrapper the
//! shell rule rejects.

use std::path::{Path, PathBuf};

use super::scan::Findings;
use super::{FileEntry, ProbeRun};
use crate::adapters::virsh::{is_volume, may_be_volume};
use crate::domain::{
    is_unsafe_display_char, Category, CleanMethod, DeniedReason, Item, Safety, Staleness,
};

/// The id of every Item [`session`] returns.
pub const SESSION_ID: &str = "libvirt-session";

/// The id of every Item [`system`] returns.
pub const SYSTEM_ID: &str = "libvirt-system";

/// The name the session's images are listed under.
pub const SESSION_LABEL: &str = "libvirt image";

/// The name the system's images are listed under.
pub const SYSTEM_LABEL: &str = "libvirt system image";

/// The rail screen every Item of both passes is listed under.
pub const CATEGORY: Category = Category::Containers;

/// The session's images directory, under home.
pub const SESSION_DIR: &str = "~/.local/share/libvirt/images";

/// The system's images directory.
pub const SYSTEM_DIR: &str = "/var/lib/libvirt/images";

/// What the engine runs to list the volumes of the session's default pool,
/// for [`session`]. It only reads.
pub const VOL_LIST_ARGV: &[&str] = &[
    "/usr/bin/virsh",
    "--connect",
    "qemu:///session",
    "-q",
    "vol-list",
    "--pool",
    "default",
];

/// Why a session image that may be a volume cannot be selected.
const UNVERIFIED: &str = "Leteo could not tell whether libvirt manages this image, \
     so it does not remove it.";

/// Why a system image cannot be selected.
const ROOT_OWNED: &str = "Root-owned: Leteo never removes it. Run the command yourself.";

/// The caution on every Item.
const NOTE: &str = "A virtual machine's whole disk. Everything on it is lost.";

/// The session's images directory under `home`.
pub fn session_dir(home: &Path) -> PathBuf {
    home.join(".local/share/libvirt/images")
}

/// One Item per regular file directly inside `home`'s
/// `.local/share/libvirt/images`, out of `files`.
///
/// `vol_list` is what came of running [`VOL_LIST_ARGV`]. A file it lists is
/// removed with `virsh … vol-delete`, any other as a tree, as every file is
/// when `virsh` is not installed. A file that may be a volume under another
/// spelling ([`may_be_volume`]) is unavailable, and so is every file when the
/// listing failed, which is then the Category's error. A file is skipped as
/// the module doc says.
pub fn session(
    home: &Path,
    files: &[FileEntry],
    claimed: &[Item],
    vol_list: ProbeRun<'_>,
) -> Findings {
    let (volumes, error) = match vol_list {
        ProbeRun::Printed { stdout } => (Some(stdout), None),
        ProbeRun::NotInstalled => (Some(""), None),
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => {
            (None, Some(message.to_string()))
        }
    };
    let items = images_in(&session_dir(home), files, claimed)
        .map(|file| {
            let vol_delete = || virsh("qemu:///session", &file.path, false);
            let (clean, unavailable) = match volumes {
                Some(list) if is_volume(list, &file.path) => (vol_delete(), None),
                Some(list) if !may_be_volume(list, &file.path) => {
                    let path = file.path.clone();
                    (CleanMethod::RemoveTree { path }, None)
                }
                _ => (vol_delete(), Some(UNVERIFIED)),
            };
            let item = item(file, SESSION_ID, SESSION_LABEL, clean, unavailable);
            (item, true)
        })
        .collect();
    Findings {
        items,
        error,
        ..Findings::default()
    }
}

/// One unavailable Item per regular file directly inside
/// `/var/lib/libvirt/images`, out of `files`, each naming the `sudo virsh`
/// command the user may run. When any is listed the Category is denied for
/// permission; when none is, nothing is reported. A file is skipped as the
/// module doc says.
pub fn system(files: &[FileEntry], claimed: &[Item]) -> Findings {
    system_in(Path::new(SYSTEM_DIR), files, claimed)
}

/// [`system`] with the system's images directory passed in.
pub fn system_in(dir: &Path, files: &[FileEntry], claimed: &[Item]) -> Findings {
    let items: Vec<(Item, bool)> = images_in(dir, files, claimed)
        .map(|file| {
            let clean = virsh("qemu:///system", &file.path, true);
            let item = item(file, SYSTEM_ID, SYSTEM_LABEL, clean, Some(ROOT_OWNED));
            (item, true)
        })
        .collect();
    if items.is_empty() {
        return Findings::default();
    }
    Findings {
        items,
        denied: Some(DeniedReason::PermissionDenied),
        ..Findings::default()
    }
}

/// The files in `files` directly inside `dir`, leaving out one whose path is
/// not valid UTF-8 or holds a control or bidi formatting character (as
/// [`classify_with`](super::classify_with) refuses), one whose name starts
/// with `-`, and one inside a `claimed` Item.
fn images_in<'a>(
    dir: &'a Path,
    files: &'a [FileEntry],
    claimed: &'a [Item],
) -> impl Iterator<Item = &'a FileEntry> {
    files.iter().filter(move |f| {
        f.path.parent() == Some(dir)
            && f.path
                .to_str()
                .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
            && f.path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with('-'))
            && !claimed.iter().any(|item| f.path.starts_with(&item.path))
    })
}

/// `virsh --connect <uri> vol-delete <path>`, behind `sudo` when `as_root`.
fn virsh(uri: &str, path: &Path, as_root: bool) -> CleanMethod {
    let mut argv: Vec<String> = if as_root {
        vec!["sudo".into(), "virsh".into()]
    } else {
        vec!["/usr/bin/virsh".into()]
    };
    argv.extend(["--connect".into(), uri.into(), "vol-delete".into()]);
    argv.push(path.to_string_lossy().into_owned());
    CleanMethod::ToolCommand { argv }
}

fn item(
    file: &FileEntry,
    id: &'static str,
    label: &'static str,
    clean: CleanMethod,
    unavailable: Option<&'static str>,
) -> Item {
    Item {
        path: file.path.clone(),
        category: CATEGORY,
        safety: Safety::YourCall,
        clean,
        size_bytes: file.size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: id,
        label,
        recurrence_tip: None,
        note: Some(NOTE),
        owner: None,
        unavailable,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{Tree, HOME};
    use crate::detectors::scan::category_result;
    use crate::domain::{ItemId, Plan, ScanResult, Settings};

    const VOL_LIST: ProbeRun<'static> = ProbeRun::Printed {
        stdout: include_str!("../adapters/fixtures/virsh-vol-list.txt"),
    };
    const NOW: i64 = 1_800_000_000;

    fn claimed(path: &str) -> Item {
        let file = FileEntry {
            path: PathBuf::from(path),
            size_bytes: 1,
            modified: None,
        };
        let clean = CleanMethod::RemoveTree {
            path: file.path.clone(),
        };
        Item {
            detector: "stub",
            ..item(&file, "stub", "Stub", clean, None)
        }
    }

    fn preselected(found: Findings, id: &'static str) -> Vec<bool> {
        category_result(id, CATEGORY, "libvirt", found, NOW, &Settings::default())
            .items
            .iter()
            .map(|i| i.preselected)
            .collect()
    }

    fn session_tree() -> Tree {
        Tree::new(HOME)
            .file(".local/share/libvirt/images/arch.qcow2", 20 << 30)
            .file(".local/share/libvirt/images/win 11.qcow2", 40 << 30)
            .file(".local/share/libvirt/images/scratch.raw", 1 << 30)
            .file(".local/share/libvirt/images/sub/x.qcow2", 5 << 30)
            .file(".local/share/libvirt/images/-rf", 1)
            .file("vms/other.qcow2", 3 << 30)
    }

    #[test]
    fn a_listed_session_volume_is_vol_deleted_and_any_other_file_removed() {
        let found = session(Path::new(HOME), &session_tree().files(), &[], VOL_LIST);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        let listed: Vec<_> = found
            .items
            .iter()
            .map(|(item, complete)| {
                assert!(complete);
                assert_eq!(item.detector, SESSION_ID);
                assert_eq!(item.label, SESSION_LABEL);
                assert_eq!(item.category, Category::Containers);
                assert_eq!(item.safety, Safety::YourCall);
                assert_eq!(item.staleness, Staleness::Unknown);
                assert_eq!(item.unavailable, None);
                assert!(!item.needs_root());
                (item.path.clone(), item.size_bytes, item.clean.clone())
            })
            .collect();
        let images = PathBuf::from("/home/ana/.local/share/libvirt/images");
        let vol_delete = |name: &str| CleanMethod::ToolCommand {
            argv: [
                "/usr/bin/virsh",
                "--connect",
                "qemu:///session",
                "vol-delete",
                images.join(name).to_str().unwrap(),
            ]
            .map(String::from)
            .to_vec(),
        };
        assert_eq!(
            listed,
            [
                (
                    images.join("arch.qcow2"),
                    20 << 30,
                    vol_delete("arch.qcow2")
                ),
                (
                    images.join("scratch.raw"),
                    1 << 30,
                    CleanMethod::RemoveTree {
                        path: images.join("scratch.raw")
                    }
                ),
                (
                    images.join("win 11.qcow2"),
                    40 << 30,
                    vol_delete("win 11.qcow2")
                ),
            ]
        );
        assert_eq!(preselected(found, SESSION_ID), [false, false, false]);
    }

    #[test]
    fn a_session_vol_delete_and_a_plain_file_are_both_plannable() {
        let found = session(Path::new(HOME), &session_tree().files(), &[], VOL_LIST);
        let items: Vec<Item> = found.items.into_iter().map(|(item, _)| item).collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let all = [ItemId(0), ItemId(1), ItemId(2)];
        let plan = Plan::from_selection(&scan, &all, &[]).expect("plans");
        assert_eq!(plan.steps().len(), 3);
        for step in plan.steps() {
            assert!(!step.needs_root());
            assert_eq!(step.removed_operands(), step.item_paths());
        }
    }

    #[test]
    fn a_session_file_inside_a_claimed_item_is_skipped() {
        let claim = [claimed("/home/ana/.local/share/libvirt")];
        let found = session(Path::new(HOME), &session_tree().files(), &claim, VOL_LIST);
        assert_eq!(found, Findings::default());
    }

    #[test]
    fn an_unsafe_path_is_skipped() {
        let files = [FileEntry {
            path: PathBuf::from("/var/lib/libvirt/images/a\u{202e}b.qcow2"),
            size_bytes: 1,
            modified: None,
        }];
        assert_eq!(system(&files, &[]), Findings::default());
    }

    #[test]
    fn a_system_image_is_unavailable_with_the_command_to_run_yourself() {
        let tree = Tree::new("/")
            .file("var/lib/libvirt/images/win11.qcow2", 64 << 30)
            .file("var/lib/libvirt/images/old/x.qcow2", 1 << 30);
        let found = system(&tree.files(), &[]);
        assert_eq!(found.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(found.error, None);
        assert_eq!(found.items.len(), 1, "{:?}", found.items);
        let item = &found.items[0].0;
        assert_eq!(
            item.path,
            PathBuf::from("/var/lib/libvirt/images/win11.qcow2")
        );
        assert_eq!(item.size_bytes, 64 << 30);
        assert_eq!(item.detector, SYSTEM_ID);
        assert_eq!(item.category, Category::Containers);
        assert_eq!(item.safety, Safety::YourCall);
        assert!(item.unavailable.is_some());
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: [
                    "sudo",
                    "virsh",
                    "--connect",
                    "qemu:///system",
                    "vol-delete",
                    "/var/lib/libvirt/images/win11.qcow2",
                ]
                .map(String::from)
                .to_vec()
            }
        );
        assert!(!matches!(item.clean, CleanMethod::Privileged { .. }));
        assert!(!item.needs_root());

        let scan = ScanResult::new(
            PathBuf::from(HOME),
            vec![PathBuf::from("/")],
            vec![item.clone()],
        );
        assert!(Plan::from_selection(&scan, &[ItemId(0)], &[]).is_err());
        let available = Item {
            unavailable: None,
            ..item.clone()
        };
        let scan = ScanResult::new(
            PathBuf::from(HOME),
            vec![PathBuf::from("/")],
            vec![available],
        );
        assert!(
            Plan::from_selection(&scan, &[ItemId(0)], &[]).is_err(),
            "sudo is refused even without the unavailable mark"
        );
        assert_eq!(preselected(found, SYSTEM_ID), [false]);
    }

    #[test]
    fn no_system_image_is_no_denial() {
        let tree = Tree::new("/").dir("var/lib/libvirt/images");
        assert_eq!(system(&tree.files(), &[]), Findings::default());
    }

    #[test]
    fn the_session_dir_is_the_one_named() {
        assert_eq!(
            session_dir(Path::new(HOME)),
            Path::new(HOME).join(SESSION_DIR.trim_start_matches("~/"))
        );
    }

    /// Each session Item's clean method kind and reason, from `vol_list`.
    fn session_with(vol_list: ProbeRun<'_>) -> (Findings, Vec<(bool, Option<&'static str>)>) {
        let found = session(Path::new(HOME), &session_tree().files(), &[], vol_list);
        let cleans = found
            .items
            .iter()
            .map(|(i, _)| {
                let as_file = matches!(i.clean, CleanMethod::RemoveTree { .. });
                (as_file, i.unavailable)
            })
            .collect();
        (found, cleans)
    }

    #[test]
    fn a_failed_listing_never_offers_an_image_as_a_plain_file() {
        let message = "virsh exited with status 1: error: boom";
        for run in [
            ProbeRun::Exited {
                stderr: "error: boom",
                message,
            },
            ProbeRun::Failed { message },
        ] {
            let (found, cleans) = session_with(run);
            assert_eq!(cleans, [(false, Some(UNVERIFIED)); 3]);
            assert_eq!(found.error.as_deref(), Some(message));
            assert_eq!(found.denied, None);
            let items = found.items.into_iter().map(|(item, _)| item).collect();
            let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
            assert!(Plan::from_selection(&scan, &[ItemId(0)], &[]).is_err());
        }
    }

    #[test]
    fn without_virsh_each_image_is_a_plain_file() {
        let (found, cleans) = session_with(ProbeRun::NotInstalled);
        assert_eq!(cleans, [(true, None); 3]);
        assert_eq!(found.error, None);
    }

    #[test]
    fn an_image_listed_under_another_path_is_unavailable() {
        let stdout = " arch.qcow2   /data/ana/.local/share/libvirt/images/arch.qcow2\n";
        let (found, cleans) = session_with(ProbeRun::Printed { stdout });
        assert_eq!(
            cleans,
            [(false, Some(UNVERIFIED)), (true, None), (true, None)]
        );
        assert_eq!(found.error, None);
    }

    #[test]
    fn the_listing_connects_as_the_vol_delete_does_and_only_lists() {
        let path = Path::new("/x");
        let CleanMethod::ToolCommand { argv } = virsh("qemu:///session", path, false) else {
            panic!("vol-delete is a tool command");
        };
        assert_eq!(VOL_LIST_ARGV[..3], argv[..3]);
        assert_eq!(VOL_LIST_ARGV[3..], ["-q", "vol-list", "--pool", "default"]);
    }
}
