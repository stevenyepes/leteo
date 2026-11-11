//! Where an Item can be moved to, and whether it fits there (D266).
//!
//! A file fits on a target when `needed + MOVE_HEADROOM_BYTES <= avail`, so a
//! move never fills the target to the last byte; on `vfat` a file over
//! [`VFAT_MAX_FILE_BYTES`] never fits, whatever the space.

use super::{is_pseudo_fs, Volume};

/// Space a move leaves free on the target on top of the file itself (D266).
pub const MOVE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;

/// The largest file `vfat` can hold: 4 GiB − 1.
pub const VFAT_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024 - 1;

/// Whether a file of `needed` bytes fits on a filesystem of type `fs_type`
/// with `avail` bytes free: `needed + MOVE_HEADROOM_BYTES <= avail`, and never
/// on `vfat` when `needed` is over [`VFAT_MAX_FILE_BYTES`] (D266).
pub fn fits(needed: u64, avail: u64, fs_type: &str) -> bool {
    !too_large_for_fs(needed, fs_type)
        && needed
            .checked_add(MOVE_HEADROOM_BYTES)
            .is_some_and(|total| total <= avail)
}

/// Whether a filesystem of type `fs_type` cannot hold a file of `needed`
/// bytes at all, whatever its space: `vfat` over [`VFAT_MAX_FILE_BYTES`].
pub fn too_large_for_fs(needed: u64, fs_type: &str) -> bool {
    fs_type == "vfat" && needed > VFAT_MAX_FILE_BYTES
}

/// One Volume an Item could be moved to, with whether it fits there.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveTarget {
    /// The target Volume's UUID.
    pub uuid: String,
    /// The Volume's first mount target, the folder the picker pre-fills (D265).
    pub mount_point: String,
    /// Filesystem type, e.g. `ext4`, `vfat`.
    pub fs_type: String,
    /// Bytes available to an unprivileged user.
    pub avail_bytes: u64,
    /// Whether the Item fits, by [`fits`].
    pub fit: MoveFit,
}

/// Whether an Item fits on a [`MoveTarget`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum MoveFit {
    /// It fits, leaving this much free after the move.
    Fits {
        /// `avail - needed - MOVE_HEADROOM_BYTES`.
        left_after_bytes: u64,
    },
    /// It doesn't fit: this much more space is needed.
    Short {
        /// `needed + MOVE_HEADROOM_BYTES - avail`.
        short_bytes: u64,
    },
    /// The filesystem cannot hold a file this large (`vfat` over 4 GiB − 1).
    TooLargeForFs,
}

/// The Volumes an Item of `needed` bytes on the Volume `scanned_uuid` could
/// be moved to, in `volumes` order, each with its [`MoveFit`] (D266). Leaves
/// out the scanned Volume, every Volume whose mounts all carry `ro` (a Volume
/// with no mount has no folder to target), and every pseudo filesystem.
pub fn move_targets(volumes: &[Volume], scanned_uuid: &str, needed: u64) -> Vec<MoveTarget> {
    volumes
        .iter()
        .filter(|volume| volume.uuid != scanned_uuid && !is_pseudo_fs(&volume.fs_type))
        .filter(|volume| {
            !volume
                .mounts
                .iter()
                .all(|mount| mount.options.iter().any(|option| option == "ro"))
        })
        .filter_map(|volume| {
            let mount = volume.mounts.first()?;
            Some(MoveTarget {
                uuid: volume.uuid.clone(),
                mount_point: mount.target.clone(),
                fs_type: volume.fs_type.clone(),
                avail_bytes: volume.avail_bytes,
                fit: move_fit(needed, volume.avail_bytes, &volume.fs_type),
            })
        })
        .collect()
}

fn move_fit(needed: u64, avail: u64, fs_type: &str) -> MoveFit {
    let total = needed.saturating_add(MOVE_HEADROOM_BYTES);
    if too_large_for_fs(needed, fs_type) {
        MoveFit::TooLargeForFs
    } else if fits(needed, avail, fs_type) {
        MoveFit::Fits {
            left_after_bytes: avail - total,
        }
    } else {
        MoveFit::Short {
            short_bytes: total.saturating_sub(avail),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::VolumeMount;
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn volume(uuid: &str, fs_type: &str, avail_bytes: u64, mounts: &[(&str, &str)]) -> Volume {
        Volume {
            uuid: uuid.into(),
            fs_type: fs_type.into(),
            encrypted: false,
            size_bytes: 0,
            used_bytes: 0,
            avail_bytes,
            mounts: mounts
                .iter()
                .map(|&(target, options)| VolumeMount {
                    target: target.into(),
                    fsroot: "/".into(),
                    subvolume: None,
                    options: options.split(',').map(Into::into).collect(),
                })
                .collect(),
            contains_home: false,
        }
    }

    fn uuids(targets: &[MoveTarget]) -> Vec<&str> {
        targets.iter().map(|t| t.uuid.as_str()).collect()
    }

    #[test]
    fn the_scanned_volume_is_left_out() {
        let vs = [
            volume("home", "ext4", 10 * GIB, &[("/home", "rw")]),
            volume("usb", "ext4", 10 * GIB, &[("/mnt/usb", "rw")]),
        ];
        assert_eq!(uuids(&move_targets(&vs, "home", 1)), ["usb"]);
    }

    #[test]
    fn a_volume_whose_mounts_are_all_read_only_is_left_out() {
        let vs = [
            volume(
                "ro",
                "ext4",
                10 * GIB,
                &[("/a", "ro"), ("/b", "ro,noatime")],
            ),
            volume("mixed", "ext4", 10 * GIB, &[("/c", "ro"), ("/d", "rw")]),
        ];
        assert_eq!(uuids(&move_targets(&vs, "home", 1)), ["mixed"]);
    }

    #[test]
    fn a_volume_with_no_mount_is_left_out() {
        let vs = [volume("bare", "ext4", 10 * GIB, &[])];
        assert!(move_targets(&vs, "home", 1).is_empty());
    }

    #[test]
    fn a_pseudo_filesystem_volume_is_left_out() {
        let vs = [
            volume("tmp", "tmpfs", 10 * GIB, &[("/tmp", "rw")]),
            volume("portal", "fuse.portal", 10 * GIB, &[("/run/p", "rw")]),
            volume("ntfs", "fuseblk", 10 * GIB, &[("/mnt/win", "rw")]),
        ];
        assert_eq!(uuids(&move_targets(&vs, "home", 1)), ["ntfs"]);
    }

    #[test]
    fn the_mount_point_is_the_first_mount_target() {
        let vs = [volume(
            "d",
            "btrfs",
            10 * GIB,
            &[("/data", "rw"), ("/srv", "rw")],
        )];
        assert_eq!(move_targets(&vs, "home", 1)[0].mount_point, "/data");
    }

    #[test]
    fn a_file_fits_when_size_plus_headroom_equals_avail() {
        assert!(fits(GIB, GIB + MOVE_HEADROOM_BYTES, "ext4"));
    }

    #[test]
    fn a_file_one_byte_over_does_not_fit() {
        assert!(!fits(GIB + 1, GIB + MOVE_HEADROOM_BYTES, "ext4"));
    }

    #[test]
    fn a_four_gib_file_does_not_fit_on_vfat_but_fits_on_ext4_with_the_same_room() {
        let avail = 100 * GIB;
        assert!(!fits(4 * GIB, avail, "vfat"));
        assert!(fits(4 * GIB, avail, "ext4"));
        assert!(fits(VFAT_MAX_FILE_BYTES, avail, "vfat"));
    }

    #[test]
    fn a_size_near_the_u64_limit_never_fits() {
        assert!(!fits(u64::MAX, u64::MAX, "ext4"));
    }

    #[test]
    fn each_target_reports_left_after_or_short_bytes() {
        let vs = [
            volume("roomy", "ext4", 3 * GIB, &[("/a", "rw")]),
            volume("tight", "xfs", GIB, &[("/b", "rw")]),
            volume("fat", "vfat", 100 * GIB, &[("/c", "rw")]),
        ];
        let fit: Vec<_> = move_targets(&vs, "home", 4 * GIB)
            .into_iter()
            .map(|t| t.fit)
            .collect();
        assert_eq!(
            fit,
            [
                MoveFit::Short {
                    short_bytes: GIB + MOVE_HEADROOM_BYTES
                },
                MoveFit::Short {
                    short_bytes: 3 * GIB + MOVE_HEADROOM_BYTES
                },
                MoveFit::TooLargeForFs,
            ]
        );
        let fit = &move_targets(&vs, "home", GIB)[0].fit;
        assert_eq!(
            *fit,
            MoveFit::Fits {
                left_after_bytes: 2 * GIB - MOVE_HEADROOM_BYTES
            }
        );
    }

    #[test]
    fn a_move_target_serialises_to_camel_case_json_with_a_kind_tag() {
        let vs = [
            volume("a", "ext4", 200, &[("/a", "rw")]),
            volume("b", "vfat", 100, &[("/b", "rw")]),
        ];
        let json = serde_json::to_string(&move_targets(&vs, "home", 0)).unwrap();
        assert_eq!(
            json,
            format!(
                r#"[{{"uuid":"a","mountPoint":"/a","fsType":"ext4","availBytes":200,"fit":{{"kind":"short","shortBytes":{}}}}},{{"uuid":"b","mountPoint":"/b","fsType":"vfat","availBytes":100,"fit":{{"kind":"short","shortBytes":{}}}}}]"#,
                MOVE_HEADROOM_BYTES - 200,
                MOVE_HEADROOM_BYTES - 100,
            )
        );
        let fits = MoveFit::Fits {
            left_after_bytes: 7,
        };
        assert_eq!(
            serde_json::to_string(&fits).unwrap(),
            r#"{"kind":"fits","leftAfterBytes":7}"#
        );
        assert_eq!(
            serde_json::to_string(&MoveFit::TooLargeForFs).unwrap(),
            r#"{"kind":"too-large-for-fs"}"#
        );
    }
}
