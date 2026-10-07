use std::path::Path;

/// One mounted filesystem, identified by its UUID — the unit a Scan is bounded by.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    /// Filesystem UUID as findmnt reports it (lower-case hex with dashes for
    /// most fs; vfat short form kept verbatim).
    pub uuid: String,
    /// Filesystem type, e.g. `btrfs`, `ext4`, `vfat`, `xfs`.
    pub fs_type: String,
    /// True when the mounted source device sits on a `TYPE="crypt"` (LUKS) device.
    pub encrypted: bool,
    /// Filesystem size in bytes (statvfs, per filesystem not per mount).
    pub size_bytes: u64,
    /// Bytes used.
    pub used_bytes: u64,
    /// Bytes available to an unprivileged user.
    pub avail_bytes: u64,
    /// Where this filesystem is mounted, in findmnt order (never empty).
    pub mounts: Vec<VolumeMount>,
    /// True for the one Volume whose mount point holds the user's home directory.
    pub contains_home: bool,
}

/// One place a Volume is mounted.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeMount {
    /// Mount point (decoded findmnt TARGET), e.g. `/home`.
    pub target: String,
    /// Path inside the filesystem mounted here (findmnt FSROOT), e.g. `/@home`;
    /// `/` for a whole-fs mount.
    pub fsroot: String,
    /// btrfs subvolume path: the `subvol=` option value, falling back to
    /// `fsroot`; `None` on non-btrfs.
    pub subvolume: Option<String>,
    /// Mount options, comma-split, verbatim and in order (e.g. `rw`,
    /// `noatime`, `commit=120`, `subvol=/@home`).
    pub options: Vec<String>,
}

/// Filesystem types that are virtual, in-memory or read-only images: none of
/// them holds reclaimable space.
const PSEUDO_FS: &[&str] = &[
    "proc",
    "sysfs",
    "tmpfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "overlay",
    "squashfs",
    "efivarfs",
    "securityfs",
    "pstore",
    "bpf",
    "autofs",
    "debugfs",
    "tracefs",
    "hugetlbfs",
    "configfs",
    "mqueue",
    "fusectl",
    "binfmt_misc",
    "ramfs",
    "nsfs",
    "rpc_pipefs",
    "fuse",
];

/// Whether `fs_type` is a pseudo filesystem, which is never listed as a
/// Volume. Every `fuse.*` type counts; `fuseblk` (a real block device such as
/// NTFS through FUSE) does not.
pub fn is_pseudo_fs(fs_type: &str) -> bool {
    PSEUDO_FS.contains(&fs_type) || fs_type.starts_with("fuse.")
}

/// Sets `contains_home` on the one Volume holding `home` and clears it on the
/// rest. That Volume owns the mount whose target is the longest
/// ancestor-or-equal of `home`, compared component by component; on a tie the
/// later mount wins, as it is the visible overmount. A relative or empty
/// `home` flags nothing.
pub fn mark_home(volumes: &mut [Volume], home: &Path) {
    let mut best: Option<(usize, usize)> = None;
    if home.is_absolute() {
        for (index, volume) in volumes.iter().enumerate() {
            for mount in &volume.mounts {
                let target = Path::new(&mount.target);
                if !home.starts_with(target) {
                    continue;
                }
                let depth = target.components().count();
                if best.is_none_or(|(_, best_depth)| depth >= best_depth) {
                    best = Some((index, depth));
                }
            }
        }
    }
    for (index, volume) in volumes.iter_mut().enumerate() {
        volume.contains_home = best.is_some_and(|(owner, _)| owner == index);
    }
}

/// Last fsroot components of the snapshot containers D49 names: snapper's
/// nested `.snapshots`, the Arch Wiki's `@snapshots` and archinstall's
/// `@.snapshots`.
const SNAPSHOT_CONTAINERS: &[&str] = &[".snapshots", "@snapshots", "@.snapshots"];

/// The mounts of `volume` a Scan walks, so that no byte is counted twice
/// (D41, D59, D63). A mount is dropped when another mount on the same
/// subvolume has an fsroot that is a strict ancestor of its own, compared
/// component by component — a bind of `/@home/ana/share` sits under `/@home`.
/// On btrfs a different subvolume is never covered by an ancestor fsroot: the
/// top level (`/`) does not cover `/@`, whose walk it cannot enter. Non-btrfs
/// mounts have no subvolume, so any ancestor fsroot covers them. Of mounts
/// with equal `fsroot`s only the first is kept. A btrfs snapshot container
/// (`/@/.snapshots`, `/@snapshots`, `/@.snapshots`) is never walked; a
/// snapshot booted as `/` is. Kept mounts stay in findmnt order.
pub fn walk_mounts(volume: &Volume) -> Vec<&VolumeMount> {
    let btrfs = volume.fs_type == "btrfs";
    let mounts = &volume.mounts;
    mounts
        .iter()
        .enumerate()
        .filter(|&(index, mount)| {
            let fsroot = Path::new(&mount.fsroot);
            let container = fsroot
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| SNAPSHOT_CONTAINERS.contains(&name));
            if btrfs && container {
                return false;
            }
            !mounts.iter().enumerate().any(|(other_index, other)| {
                let other_fsroot = Path::new(&other.fsroot);
                if other_fsroot == fsroot {
                    other_index < index
                } else {
                    other.subvolume == mount.subvolume && fsroot.starts_with(other_fsroot)
                }
            })
        })
        .map(|(_, mount)| mount)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(uuid: &str, targets: &[&str]) -> Volume {
        Volume {
            uuid: uuid.into(),
            fs_type: "ext4".into(),
            encrypted: false,
            size_bytes: 0,
            used_bytes: 0,
            avail_bytes: 0,
            mounts: targets
                .iter()
                .map(|t| VolumeMount {
                    target: (*t).into(),
                    fsroot: "/".into(),
                    subvolume: None,
                    options: vec!["rw".into()],
                })
                .collect(),
            contains_home: false,
        }
    }

    /// A Volume whose mounts have the given fsroots. On btrfs each mount's
    /// subvolume is its fsroot, as the volumes adapter falls back to when a
    /// mount has no `subvol=` option.
    fn with_fsroots(fs_type: &str, mounts: &[(&str, &str)]) -> Volume {
        let btrfs = fs_type == "btrfs";
        let mounts: Vec<_> = mounts
            .iter()
            .map(|&(target, fsroot)| (target, fsroot, btrfs.then_some(fsroot)))
            .collect();
        with_subvolumes(fs_type, &mounts)
    }

    fn with_subvolumes(fs_type: &str, mounts: &[(&str, &str, Option<&str>)]) -> Volume {
        Volume {
            fs_type: fs_type.into(),
            mounts: mounts
                .iter()
                .map(|(target, fsroot, subvolume)| VolumeMount {
                    target: (*target).into(),
                    fsroot: (*fsroot).into(),
                    subvolume: subvolume.map(Into::into),
                    options: vec!["rw".into()],
                })
                .collect(),
            ..volume("u", &[])
        }
    }

    fn walked(volume: &Volume) -> Vec<&str> {
        walk_mounts(volume)
            .iter()
            .map(|m| m.target.as_str())
            .collect()
    }

    fn flagged(volumes: &[Volume]) -> Vec<&str> {
        volumes
            .iter()
            .filter(|v| v.contains_home)
            .map(|v| v.uuid.as_str())
            .collect()
    }

    #[test]
    fn serialises_to_camel_case_json() {
        let v = Volume {
            uuid: "1234-abcd".into(),
            fs_type: "btrfs".into(),
            encrypted: true,
            size_bytes: 1,
            used_bytes: 1,
            avail_bytes: 0,
            mounts: vec![VolumeMount {
                target: "/".into(),
                fsroot: "/@".into(),
                subvolume: Some("/@".into()),
                options: vec!["rw".into(), "noatime".into()],
            }],
            contains_home: false,
        };
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(
            json,
            r#"{"uuid":"1234-abcd","fsType":"btrfs","encrypted":true,"sizeBytes":1,"usedBytes":1,"availBytes":0,"mounts":[{"target":"/","fsroot":"/@","subvolume":"/@","options":["rw","noatime"]}],"containsHome":false}"#
        );
    }

    #[test]
    fn subvolume_none_serialises_as_null() {
        let json = serde_json::to_string(&volume("u", &["/boot"]).mounts[0]).unwrap();
        assert_eq!(
            json,
            r#"{"target":"/boot","fsroot":"/","subvolume":null,"options":["rw"]}"#
        );
    }

    #[test]
    fn pseudo_filesystems_are_recognised() {
        for fs in [
            "proc",
            "sysfs",
            "tmpfs",
            "devtmpfs",
            "devpts",
            "cgroup",
            "cgroup2",
            "overlay",
            "squashfs",
            "efivarfs",
            "securityfs",
            "pstore",
            "bpf",
            "autofs",
            "debugfs",
            "tracefs",
            "hugetlbfs",
            "configfs",
            "mqueue",
            "fusectl",
            "binfmt_misc",
            "ramfs",
            "nsfs",
            "rpc_pipefs",
            "fuse",
            "fuse.portal",
            "fuse.gvfsd-fuse",
        ] {
            assert!(is_pseudo_fs(fs), "{fs} should be pseudo");
        }
    }

    #[test]
    fn real_filesystems_are_not_pseudo() {
        for fs in ["btrfs", "ext4", "vfat", "xfs", "fuseblk", "f2fs", ""] {
            assert!(!is_pseudo_fs(fs), "{fs} should not be pseudo");
        }
    }

    #[test]
    fn mark_home_prefers_the_deepest_ancestor_mount() {
        let mut vs = vec![volume("root", &["/"]), volume("home", &["/home"])];
        mark_home(&mut vs, Path::new("/home/ana"));
        assert_eq!(flagged(&vs), ["home"]);
    }

    #[test]
    fn mark_home_matches_whole_components_only() {
        let mut vs = vec![volume("root", &["/"]), volume("home2", &["/home2"])];
        mark_home(&mut vs, Path::new("/home/ana"));
        assert_eq!(flagged(&vs), ["root"]);
    }

    #[test]
    fn mark_home_matches_a_mount_equal_to_home() {
        let mut vs = vec![volume("root", &["/"]), volume("ana", &["/home/ana"])];
        mark_home(&mut vs, Path::new("/home/ana"));
        assert_eq!(flagged(&vs), ["ana"]);
    }

    #[test]
    fn mark_home_gives_an_overmount_tie_to_the_later_mount() {
        let mut vs = vec![
            volume("root", &["/"]),
            volume("first", &["/home"]),
            volume("over", &["/home"]),
        ];
        mark_home(&mut vs, Path::new("/home/ana"));
        assert_eq!(flagged(&vs), ["over"]);
    }

    #[test]
    fn mark_home_considers_every_mount_of_a_volume() {
        let mut vs = vec![volume("root", &["/"]), volume("btrfs", &["/srv", "/home"])];
        mark_home(&mut vs, Path::new("/home/ana"));
        assert_eq!(flagged(&vs), ["btrfs"]);
    }

    #[test]
    fn mark_home_flags_nothing_for_a_relative_or_empty_home() {
        for home in ["home/ana", ""] {
            let mut vs = vec![volume("root", &["/"]), volume("home", &["/home"])];
            mark_home(&mut vs, Path::new(home));
            assert!(flagged(&vs).is_empty(), "{home:?} flagged something");
        }
    }

    #[test]
    fn mark_home_clears_a_stale_flag() {
        let mut vs = vec![volume("root", &["/"]), volume("home", &["/home"])];
        vs[0].contains_home = true;
        mark_home(&mut vs, Path::new("/home/ana"));
        assert_eq!(flagged(&vs), ["home"]);

        vs[0].contains_home = true;
        mark_home(&mut vs, Path::new("relative"));
        assert!(flagged(&vs).is_empty());
    }

    #[test]
    fn walk_mounts_keeps_sibling_btrfs_subvolumes() {
        let v = with_fsroots("btrfs", &[("/", "/@"), ("/home", "/@home")]);
        assert_eq!(walked(&v), ["/", "/home"]);
    }

    #[test]
    fn walk_mounts_drops_a_bind_mount_under_the_root_in_either_order() {
        let v = with_fsroots("ext4", &[("/", "/"), ("/srv/x", "/home/u/x")]);
        assert_eq!(walked(&v), ["/"]);
        let v = with_fsroots("ext4", &[("/srv/x", "/home/u/x"), ("/", "/")]);
        assert_eq!(walked(&v), ["/"]);
    }

    #[test]
    fn walk_mounts_keeps_the_first_of_equal_fsroots() {
        let v = with_fsroots("ext4", &[("/data", "/"), ("/mnt/data", "/")]);
        assert_eq!(walked(&v), ["/data"]);
    }

    #[test]
    fn walk_mounts_drops_a_nested_subvolume() {
        let v = with_fsroots("btrfs", &[("/", "/@"), ("/.snapshots", "/@/.snapshots")]);
        assert_eq!(walked(&v), ["/"]);
    }

    #[test]
    fn walk_mounts_keeps_subvolumes_beside_a_mounted_btrfs_top_level() {
        let mounts = [
            ("/", "/@"),
            ("/home", "/@home"),
            ("/run/timeshift/backup", "/"),
        ];
        let v = with_fsroots("btrfs", &mounts);
        assert_eq!(walked(&v), ["/", "/home", "/run/timeshift/backup"]);

        let v = with_fsroots("btrfs", &[mounts[2], mounts[0], mounts[1]]);
        assert_eq!(walked(&v), ["/run/timeshift/backup", "/", "/home"]);
    }

    #[test]
    fn walk_mounts_never_walks_a_nested_snapshot_container() {
        let v = with_fsroots(
            "btrfs",
            &[
                ("/.snapshots", "/@/.snapshots"),
                ("/", "/@"),
                ("/home", "/@home"),
            ],
        );
        assert_eq!(walked(&v), ["/", "/home"]);
    }

    #[test]
    fn walk_mounts_never_walks_a_flat_snapshot_container() {
        for container in ["/@snapshots", "/@.snapshots"] {
            let v = with_fsroots(
                "btrfs",
                &[("/", "/@"), ("/home", "/@home"), ("/.snapshots", container)],
            );
            assert_eq!(walked(&v), ["/", "/home"], "{container}");
        }
    }

    #[test]
    fn walk_mounts_walks_a_booted_snapshot_but_not_its_container() {
        let v = with_fsroots(
            "btrfs",
            &[
                ("/", "/@snapshots/42/snapshot"),
                ("/home", "/@home"),
                ("/.snapshots", "/@snapshots"),
            ],
        );
        assert_eq!(walked(&v), ["/", "/home"]);
    }

    #[test]
    fn walk_mounts_drops_a_subdirectory_bind_on_the_same_subvolume() {
        let v = with_subvolumes(
            "btrfs",
            &[
                ("/srv/share", "/@home/ana/share", Some("/@home")),
                ("/", "/@", Some("/@")),
                ("/home", "/@home", Some("/@home")),
            ],
        );
        assert_eq!(walked(&v), ["/", "/home"]);
    }

    #[test]
    fn walk_mounts_keeps_a_subvolume_nested_under_another_mounted_one() {
        let v = with_fsroots("btrfs", &[("/home", "/@home"), ("/vm", "/@home/ana/vm")]);
        assert_eq!(walked(&v), ["/home", "/vm"]);
    }

    #[test]
    fn walk_mounts_keeps_a_snapshot_named_directory_off_btrfs() {
        let v = with_fsroots("ext4", &[("/data", "/"), ("/mnt/snap", "/.snapshots")]);
        assert_eq!(walked(&v), ["/data"]);
        let v = with_fsroots("ext4", &[("/mnt/snap", "/.snapshots")]);
        assert_eq!(walked(&v), ["/mnt/snap"]);
    }
}
