//! The assembler that turns findmnt and lsblk output into [`Volume`]s: one
//! per filesystem UUID, listing every place it is mounted.

use std::path::Path;

use super::findmnt::{parse_findmnt, MountRow};
use super::lsblk::{parse_lsblk, sits_on_crypt, BlockRow};
use super::pairs::ParseError;
use crate::domain::{is_pseudo_fs, mark_home, Volume, VolumeMount};

/// Builds the Volumes of a machine from the text of
/// `findmnt -P -b -o TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS,UUID,SIZE,USED,AVAIL`
/// and `lsblk -P -b -s -o NAME,KNAME,PKNAME,TYPE,PATH`.
///
/// Pseudo filesystems and mounts without a UUID are dropped. The rest are
/// grouped by UUID, so btrfs subvolumes of one filesystem are one Volume;
/// Volumes come out in the order of their first mount, and mounts in
/// findmnt's order. The fs type, the LUKS flag and the sizes come from the
/// first mount of a group that has all three sizes; a group with none is
/// omitted. When `home` is given, the Volume holding it is flagged.
///
/// # Errors
///
/// The [`ParseError`] of the first malformed line of either output.
pub fn volumes(findmnt: &str, lsblk: &str, home: Option<&Path>) -> Result<Vec<Volume>, ParseError> {
    let mounts = parse_findmnt(findmnt)?;
    let blocks = parse_lsblk(lsblk)?;
    let mut groups: Vec<(String, Vec<MountRow>)> = Vec::new();
    for row in mounts {
        if row.uuid.is_empty() || is_pseudo_fs(&row.fs_type) {
            continue;
        }
        match groups.iter_mut().find(|(uuid, _)| *uuid == row.uuid) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((row.uuid.clone(), vec![row])),
        }
    }
    let mut volumes: Vec<Volume> = groups
        .into_iter()
        .filter_map(|(uuid, rows)| volume(uuid, &rows, &blocks))
        .collect();
    if let Some(home) = home {
        mark_home(&mut volumes, home);
    }
    Ok(volumes)
}

/// Builds the Volume of one filesystem from its mounts, or `None` when no
/// mount has all three sizes.
fn volume(uuid: String, rows: &[MountRow], blocks: &[BlockRow]) -> Option<Volume> {
    let (first, size, used, avail) = rows
        .iter()
        .find_map(|row| Some((row, row.size?, row.used?, row.avail?)))?;
    let btrfs = first.fs_type == "btrfs";
    Some(Volume {
        uuid,
        fs_type: first.fs_type.clone(),
        encrypted: sits_on_crypt(blocks, &first.source),
        size_bytes: size,
        used_bytes: used,
        avail_bytes: avail,
        mounts: rows.iter().map(|row| volume_mount(row, btrfs)).collect(),
        contains_home: false,
    })
}

/// One mount of a Volume. Its btrfs subvolume is the `subvol=` option,
/// falling back to the fsroot.
fn volume_mount(row: &MountRow, btrfs: bool) -> VolumeMount {
    let subvolume = btrfs.then(|| {
        row.options
            .iter()
            .find_map(|option| option.strip_prefix("subvol="))
            .unwrap_or(&row.fsroot)
            .to_string()
    });
    VolumeMount {
        target: row.target.clone(),
        fsroot: row.fsroot.clone(),
        subvolume,
        options: row.options.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sanitised machine: btrfs `/` and `/home` subvolumes on LUKS, a
    /// plain vfat `/boot`, a plain ext4 `/home2`, xfs on LVM-on-LUKS, an ext4
    /// disk whose mount point holds a space, eight pseudo mounts and an NFS
    /// mount without a UUID.
    const FINDMNT: &str = include_str!("fixtures/findmnt.txt");
    /// The `lsblk -s` chains of the block devices behind [`FINDMNT`].
    const LSBLK: &str = include_str!("fixtures/lsblk.txt");

    const BTRFS: &str = "11111111-2222-3333-4444-555555555555";
    const HOME2: &str = "22222222-3333-4444-5555-666666666666";
    const LVM: &str = "33333333-4444-5555-6666-777777777777";
    const SPACED: &str = "44444444-5555-6666-7777-888888888888";
    const BOOT: &str = "ABCD-1234";

    fn fixture(home: Option<&str>) -> Vec<Volume> {
        volumes(FINDMNT, LSBLK, home.map(Path::new)).unwrap()
    }

    fn by_uuid<'a>(volumes: &'a [Volume], uuid: &str) -> &'a Volume {
        volumes.iter().find(|v| v.uuid == uuid).unwrap()
    }

    fn targets(volume: &Volume) -> Vec<&str> {
        volume.mounts.iter().map(|m| m.target.as_str()).collect()
    }

    /// A findmnt line with every key; `sizes` is spliced in verbatim.
    fn mount(target: &str, fs_type: &str, uuid: &str, sizes: &str) -> String {
        format!(
            r#"TARGET="{target}" SOURCE="/dev/sda1" FSTYPE="{fs_type}" FSROOT="/" OPTIONS="rw" UUID="{uuid}" {sizes}"#
        )
    }

    #[test]
    fn the_fixture_yields_one_volume_per_filesystem_in_first_mount_order() {
        let uuids: Vec<_> = fixture(None).into_iter().map(|v| v.uuid).collect();
        assert_eq!(uuids, [BTRFS, BOOT, HOME2, LVM, SPACED]);
    }

    #[test]
    fn two_btrfs_subvolume_mounts_are_one_volume_listing_both() {
        let volumes = fixture(None);
        assert_eq!(volumes.iter().filter(|v| v.uuid == BTRFS).count(), 1);
        let btrfs = by_uuid(&volumes, BTRFS);
        assert_eq!(btrfs.fs_type, "btrfs");
        assert_eq!(targets(btrfs), ["/", "/home"]);
        let subvolumes: Vec<_> = btrfs
            .mounts
            .iter()
            .map(|m| m.subvolume.as_deref())
            .collect();
        assert_eq!(subvolumes, [Some("/@"), Some("/@home")]);
        let fsroots: Vec<_> = btrfs.mounts.iter().map(|m| m.fsroot.as_str()).collect();
        assert_eq!(fsroots, ["/@", "/@home"]);
    }

    #[test]
    fn btrfs_on_luks_with_a_bracketed_source_is_encrypted() {
        assert!(by_uuid(&fixture(None), BTRFS).encrypted);
    }

    #[test]
    fn lvm_on_luks_is_encrypted_and_plain_partitions_are_not() {
        let volumes = fixture(None);
        assert!(by_uuid(&volumes, LVM).encrypted);
        assert_eq!(by_uuid(&volumes, LVM).fs_type, "xfs");
        assert!(!by_uuid(&volumes, BOOT).encrypted);
        assert_eq!(by_uuid(&volumes, BOOT).fs_type, "vfat");
        assert!(!by_uuid(&volumes, HOME2).encrypted);
        assert_eq!(by_uuid(&volumes, HOME2).fs_type, "ext4");
    }

    #[test]
    fn pseudo_filesystems_and_uuid_less_mounts_give_no_volume() {
        let volumes = fixture(None);
        let pseudo = [
            "proc",
            "sysfs",
            "tmpfs",
            "devtmpfs",
            "cgroup2",
            "overlay",
            "squashfs",
            "fuse.portal",
        ];
        for volume in &volumes {
            assert!(!pseudo.contains(&volume.fs_type.as_str()), "{volume:?}");
            assert_ne!(volume.fs_type, "nfs4", "{volume:?}");
        }
        let all: Vec<_> = volumes.iter().flat_map(targets).collect();
        assert!(!all.contains(&"/mnt/nas"));
        assert!(!all.contains(&"/proc"));
        assert!(!all.contains(&"/var/lib/docker/overlay2/abc/merged"));
    }

    #[test]
    fn a_pseudo_filesystem_with_a_uuid_still_gives_no_volume() {
        let text = mount("/run", "tmpfs", "u", r#"SIZE="1" USED="0" AVAIL="1""#);
        assert_eq!(volumes(&text, "", None), Ok(Vec::new()));
    }

    #[test]
    fn an_escaped_space_in_a_mount_point_is_decoded() {
        assert_eq!(targets(by_uuid(&fixture(None), SPACED)), ["/mnt/My Disk"]);
    }

    #[test]
    fn sizes_and_options_are_the_fixture_values() {
        let volumes = fixture(None);
        let btrfs = by_uuid(&volumes, BTRFS);
        assert_eq!(
            (btrfs.size_bytes, btrfs.used_bytes, btrfs.avail_bytes),
            (1_999_844_147_200, 812_000_000_000, 1_186_000_000_000)
        );
        for mount in &btrfs.mounts {
            assert!(mount.options.iter().any(|o| o == "commit=120"));
            assert!(mount.options.iter().any(|o| o == "noatime"));
        }
        assert_eq!(
            btrfs.mounts[1].options.last().map(String::as_str),
            Some("subvol=/@home")
        );
        let boot = by_uuid(&volumes, BOOT);
        assert_eq!(
            (boot.size_bytes, boot.used_bytes, boot.avail_bytes),
            (1_071_624_192, 157_286_400, 914_337_792)
        );
        assert_eq!(boot.mounts[0].options[0], "rw");
        assert_eq!(boot.mounts[0].options.len(), 9);
    }

    #[test]
    fn non_btrfs_mounts_have_no_subvolume() {
        for volume in fixture(None).iter().filter(|v| v.fs_type != "btrfs") {
            for mount in &volume.mounts {
                assert_eq!(mount.subvolume, None, "{volume:?}");
            }
        }
    }

    #[test]
    fn a_btrfs_mount_without_subvol_falls_back_to_fsroot() {
        let text = r#"TARGET="/data" SOURCE="/dev/sda1[/@data]" FSTYPE="btrfs" FSROOT="/@data" OPTIONS="rw,subvolid=258" UUID="u" SIZE="3" USED="2" AVAIL="1""#;
        let volumes = volumes(text, "", None).unwrap();
        assert_eq!(volumes[0].mounts[0].subvolume.as_deref(), Some("/@data"));
    }

    #[test]
    fn home_flags_only_the_volume_whose_mount_holds_it() {
        let volumes = fixture(Some("/home/ana"));
        let flagged: Vec<_> = volumes
            .iter()
            .filter(|v| v.contains_home)
            .map(|v| v.uuid.as_str())
            .collect();
        assert_eq!(flagged, [BTRFS]);
        assert!(!by_uuid(&volumes, HOME2).contains_home);
    }

    #[test]
    fn no_home_flags_nothing() {
        assert!(fixture(None).iter().all(|v| !v.contains_home));
    }

    #[test]
    fn sizes_come_from_the_first_mount_that_has_all_three() {
        let text = [
            mount("/a", "ext4", "u", r#"SIZE="" USED="" AVAIL="""#),
            mount("/b", "ext4", "u", r#"SIZE="30" USED="20" AVAIL="10""#),
            mount("/c", "ext4", "u", r#"SIZE="31" USED="21" AVAIL="9""#),
        ]
        .join("\n");
        let volumes = volumes(&text, "", None).unwrap();
        assert_eq!(volumes.len(), 1);
        let volume = &volumes[0];
        assert_eq!(
            (volume.size_bytes, volume.used_bytes, volume.avail_bytes),
            (30, 20, 10)
        );
        assert_eq!(targets(volume), ["/a", "/b", "/c"]);
    }

    #[test]
    fn a_filesystem_with_no_sized_mount_is_omitted() {
        let text = [
            mount("/a", "ext4", "u", r#"SIZE="" USED="" AVAIL="""#),
            mount("/b", "ext4", "u", r#"SIZE="1" USED="" AVAIL="1""#),
            mount("/c", "ext4", "v", r#"SIZE="2" USED="1" AVAIL="1""#),
        ]
        .join("\n");
        let uuids: Vec<_> = volumes(&text, "", None)
            .unwrap()
            .into_iter()
            .map(|v| v.uuid)
            .collect();
        assert_eq!(uuids, ["v"]);
    }

    #[test]
    fn empty_input_gives_no_volumes() {
        assert_eq!(volumes("", "", None), Ok(Vec::new()));
        assert_eq!(
            volumes("", "", Some(Path::new("/home/ana"))),
            Ok(Vec::new())
        );
    }

    #[test]
    fn malformed_findmnt_output_is_an_error() {
        let unterminated = format!("{FINDMNT}TARGET=\"/x\n");
        assert_eq!(
            volumes(&unterminated, LSBLK, None).unwrap_err().to_string(),
            "findmnt line 16: unterminated quote"
        );
        let size = mount("/", "ext4", "u", r#"SIZE="1.9T" USED="1" AVAIL="1""#);
        assert!(volumes(&size, LSBLK, None).is_err());
        let escape = mount(r"/mnt/\q", "ext4", "u", r#"SIZE="1" USED="1" AVAIL="1""#);
        assert!(volumes(&escape, LSBLK, None).is_err());
    }

    #[test]
    fn malformed_lsblk_output_is_an_error() {
        let missing =
            format!("{LSBLK}NAME=\"sdc\" KNAME=\"sdc\" TYPE=\"disk\" PATH=\"/dev/sdc\"\n");
        assert_eq!(
            volumes(FINDMNT, &missing, None).unwrap_err().to_string(),
            "lsblk line 16: missing key PKNAME"
        );
    }
}
