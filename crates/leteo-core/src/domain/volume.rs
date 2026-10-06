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
}
