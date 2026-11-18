//! The parser for `lsblk -P -b -s -o NAME,KNAME,PKNAME,TYPE,PATH`: one
//! [`BlockRow`] per line, and [`sits_on_crypt`] to tell whether a mounted
//! source device sits on LUKS.
//!
//! The columns are explicit because `-P` flattens the inverse tree `-s`
//! draws: with the default columns there is no way to tell where one chain
//! ends and the next begins (R2). `KNAME` and `PKNAME` link the rows instead.

use std::collections::BTreeSet;

use super::pairs::{parse_pairs, ParseError, ParseReason, Tool};

/// One line of `lsblk -s` output: a block device and the device above it in
/// the holder chain.
///
/// Adapter-internal data, not a domain type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRow {
    /// The device name, e.g. `luks-test` or `nvme0n1p2`.
    pub name: String,
    /// The kernel name, e.g. `dm-0`; what other rows' `pkname` refers to.
    pub kname: String,
    /// The kernel name of the device *above* this one in `-s` output, e.g.
    /// `dm-0` for the partition under a LUKS mapping. At the top of a chain
    /// a partition names its disk, e.g. `nvme0n1` for `nvme0n1p1`; any other
    /// device there, such as a `crypt` or `lvm` mapping, has it empty.
    pub pkname: String,
    /// The device type (`TYPE`), e.g. `crypt`, `lvm`, `part` or `disk`.
    pub kind: String,
    /// The device node, e.g. `/dev/mapper/luks-test`.
    pub path: String,
}

/// Parses the whole output of lsblk into [`BlockRow`]s, in lsblk's order.
///
/// Blank lines are skipped and keys other than the five requested are
/// ignored. A value that is not UTF-8 is an error rather than a skipped row:
/// dropping a `crypt` row would silently report a LUKS volume as plain.
///
/// # Errors
///
/// A [`ParseError`] naming the 1-based line if a line is malformed, is not
/// UTF-8, or lacks one of the five keys.
pub fn parse_lsblk(text: &str) -> Result<Vec<BlockRow>, ParseError> {
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row = parse_pairs(line).and_then(|pairs| block_row(&pairs));
        rows.push(row.map_err(|reason| reason.at(Tool::Lsblk, index + 1))?);
    }
    Ok(rows)
}

/// Builds a [`BlockRow`] from the pairs of one line.
fn block_row(pairs: &[(String, String)]) -> Result<BlockRow, ParseReason> {
    Ok(BlockRow {
        name: value(pairs, "NAME")?,
        kname: value(pairs, "KNAME")?,
        pkname: value(pairs, "PKNAME")?,
        kind: value(pairs, "TYPE")?,
        path: value(pairs, "PATH")?,
    })
}

/// The value of the first pair with `key`.
fn value(pairs: &[(String, String)], key: &str) -> Result<String, ParseReason> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .ok_or_else(|| ParseReason::MissingKey {
            key: key.to_string(),
        })
}

/// Whether the device at `source` is, or sits on, a `crypt` (LUKS) device.
///
/// Starts from the rows whose `path` is `source` and walks down: the devices
/// below device `X` are the rows whose `pkname` is `X`'s `kname`. Each kernel
/// name is visited once, so a malformed cycle ends. A `source` that matches
/// no row gives `false`.
///
/// From a plain top-level partition the walk reaches only its disk and the
/// disk's other top-level partitions: a partition under LUKS names its
/// `crypt` mapping as `pkname`, not the disk, so no `crypt` row is reached.
pub fn sits_on_crypt(rows: &[BlockRow], source: &str) -> bool {
    let mut visited = BTreeSet::new();
    let mut pending = Vec::new();
    for row in rows.iter().filter(|row| row.path == source) {
        if visited.insert(row.kname.as_str()) {
            pending.push(row);
        }
    }
    while let Some(device) = pending.pop() {
        if device.kind == "crypt" {
            return true;
        }
        for below in rows.iter().filter(|row| row.pkname == device.kname) {
            if visited.insert(below.kname.as_str()) {
                pending.push(below);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sanitised disk in `-s` order: btrfs directly on LUKS on the second
    /// partition, and a plain vfat first partition.
    const BTRFS_ON_LUKS: &str = r#"NAME="nvme0n1p1" KNAME="nvme0n1p1" PKNAME="nvme0n1" TYPE="part" PATH="/dev/nvme0n1p1"
NAME="nvme0n1" KNAME="nvme0n1" PKNAME="nvme0n1p1" TYPE="disk" PATH="/dev/nvme0n1"
NAME="luks-test" KNAME="dm-0" PKNAME="" TYPE="crypt" PATH="/dev/mapper/luks-test"
NAME="nvme0n1p2" KNAME="nvme0n1p2" PKNAME="dm-0" TYPE="part" PATH="/dev/nvme0n1p2"
NAME="nvme0n1" KNAME="nvme0n1" PKNAME="nvme0n1p2" TYPE="disk" PATH="/dev/nvme0n1"
"#;

    /// A sanitised LVM-on-LUKS disk: two logical volumes on one LUKS
    /// mapping on the second partition.
    const LVM_ON_LUKS: &str = r#"NAME="vg-root" KNAME="dm-1" PKNAME="" TYPE="lvm" PATH="/dev/mapper/vg-root"
NAME="luks-test" KNAME="dm-0" PKNAME="dm-1" TYPE="crypt" PATH="/dev/mapper/luks-test"
NAME="sda2" KNAME="sda2" PKNAME="dm-0" TYPE="part" PATH="/dev/sda2"
NAME="sda" KNAME="sda" PKNAME="sda2" TYPE="disk" PATH="/dev/sda"
NAME="vg-swap" KNAME="dm-2" PKNAME="" TYPE="lvm" PATH="/dev/mapper/vg-swap"
NAME="luks-test" KNAME="dm-0" PKNAME="dm-2" TYPE="crypt" PATH="/dev/mapper/luks-test"
NAME="sda2" KNAME="sda2" PKNAME="dm-0" TYPE="part" PATH="/dev/sda2"
NAME="sda" KNAME="sda" PKNAME="sda2" TYPE="disk" PATH="/dev/sda"
NAME="sda1" KNAME="sda1" PKNAME="sda" TYPE="part" PATH="/dev/sda1"
NAME="sda" KNAME="sda" PKNAME="sda1" TYPE="disk" PATH="/dev/sda"
"#;

    /// A sanitised disk with LUKS on its second and third partitions and a
    /// plain ext4 first partition.
    const TWO_LUKS_ONE_PLAIN: &str = r#"NAME="sdb1" KNAME="sdb1" PKNAME="sdb" TYPE="part" PATH="/dev/sdb1"
NAME="sdb" KNAME="sdb" PKNAME="sdb1" TYPE="disk" PATH="/dev/sdb"
NAME="luks-a" KNAME="dm-3" PKNAME="" TYPE="crypt" PATH="/dev/mapper/luks-a"
NAME="sdb2" KNAME="sdb2" PKNAME="dm-3" TYPE="part" PATH="/dev/sdb2"
NAME="sdb" KNAME="sdb" PKNAME="sdb2" TYPE="disk" PATH="/dev/sdb"
NAME="luks-b" KNAME="dm-4" PKNAME="" TYPE="crypt" PATH="/dev/mapper/luks-b"
NAME="sdb3" KNAME="sdb3" PKNAME="dm-4" TYPE="part" PATH="/dev/sdb3"
NAME="sdb" KNAME="sdb" PKNAME="sdb3" TYPE="disk" PATH="/dev/sdb"
"#;

    fn row(name: &str, kname: &str, pkname: &str, kind: &str, path: &str) -> BlockRow {
        BlockRow {
            name: name.to_string(),
            kname: kname.to_string(),
            pkname: pkname.to_string(),
            kind: kind.to_string(),
            path: path.to_string(),
        }
    }

    fn on_crypt(text: &str, source: &str) -> bool {
        sits_on_crypt(&parse_lsblk(text).unwrap(), source)
    }

    #[test]
    fn a_full_output_parses_into_rows_in_order() {
        let rows = parse_lsblk(BTRFS_ON_LUKS).unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(
            rows[0],
            row(
                "nvme0n1p1",
                "nvme0n1p1",
                "nvme0n1",
                "part",
                "/dev/nvme0n1p1"
            )
        );
        assert_eq!(
            rows[2],
            row("luks-test", "dm-0", "", "crypt", "/dev/mapper/luks-test")
        );
        assert_eq!(
            rows[3],
            row("nvme0n1p2", "nvme0n1p2", "dm-0", "part", "/dev/nvme0n1p2")
        );
    }

    #[test]
    fn a_source_that_is_itself_crypt_is_on_crypt() {
        assert!(on_crypt(BTRFS_ON_LUKS, "/dev/mapper/luks-test"));
    }

    #[test]
    fn a_plain_partition_is_not_on_crypt() {
        assert!(!on_crypt(BTRFS_ON_LUKS, "/dev/nvme0n1p1"));
    }

    #[test]
    fn a_partition_under_luks_is_not_on_crypt() {
        // The crypt device sits above the partition, not below it.
        assert!(!on_crypt(BTRFS_ON_LUKS, "/dev/nvme0n1p2"));
    }

    #[test]
    fn lvm_on_luks_is_on_crypt() {
        assert!(on_crypt(LVM_ON_LUKS, "/dev/mapper/vg-root"));
        assert!(on_crypt(LVM_ON_LUKS, "/dev/mapper/vg-swap"));
    }

    #[test]
    fn a_plain_partition_beside_lvm_on_luks_is_not_on_crypt() {
        assert!(!on_crypt(LVM_ON_LUKS, "/dev/sda1"));
    }

    #[test]
    fn luks_partitions_do_not_leak_into_a_plain_partition_on_the_same_disk() {
        assert!(on_crypt(TWO_LUKS_ONE_PLAIN, "/dev/mapper/luks-a"));
        assert!(on_crypt(TWO_LUKS_ONE_PLAIN, "/dev/mapper/luks-b"));
        assert!(!on_crypt(TWO_LUKS_ONE_PLAIN, "/dev/sdb1"));
    }

    #[test]
    fn a_plain_partition_whose_pkname_is_its_disk_is_not_on_crypt() {
        // Real `lsblk -s` names a top-level partition's disk as its PKNAME,
        // so the walk down from sdb1 reaches sdb and its other top-level
        // partitions, but never a crypt row.
        let rows = parse_lsblk(TWO_LUKS_ONE_PLAIN).unwrap();
        assert_eq!(rows[0], row("sdb1", "sdb1", "sdb", "part", "/dev/sdb1"));
        assert!(!sits_on_crypt(&rows, "/dev/sdb1"));
        assert!(sits_on_crypt(&rows, "/dev/mapper/luks-a"));
        assert!(sits_on_crypt(&rows, "/dev/mapper/luks-b"));
    }

    #[test]
    fn an_unknown_source_is_not_on_crypt() {
        assert!(!on_crypt(BTRFS_ON_LUKS, "/dev/sdz9"));
        assert!(!sits_on_crypt(&[], "/dev/mapper/luks-test"));
    }

    #[test]
    fn a_cyclic_chain_terminates() {
        let cyclic = r#"NAME="a" KNAME="dm-5" PKNAME="dm-6" TYPE="lvm" PATH="/dev/mapper/a"
NAME="b" KNAME="dm-6" PKNAME="dm-5" TYPE="lvm" PATH="/dev/mapper/b"
NAME="c" KNAME="dm-5" PKNAME="dm-5" TYPE="lvm" PATH="/dev/mapper/a"
"#;
        assert!(!on_crypt(cyclic, "/dev/mapper/a"));
        assert!(!on_crypt(cyclic, "/dev/mapper/b"));
    }

    #[test]
    fn a_crypt_device_inside_a_cycle_is_still_found() {
        let cyclic = r#"NAME="a" KNAME="dm-5" PKNAME="dm-7" TYPE="lvm" PATH="/dev/mapper/a"
NAME="b" KNAME="dm-7" PKNAME="dm-5" TYPE="crypt" PATH="/dev/mapper/b"
"#;
        assert!(on_crypt(cyclic, "/dev/mapper/a"));
    }

    #[test]
    fn an_escaped_path_decodes() {
        let text = r#"NAME="luks test" KNAME="dm-0" PKNAME="" TYPE="crypt" PATH="/dev/mapper/luks\x20test""#;
        assert!(on_crypt(text, "/dev/mapper/luks test"));
    }

    #[test]
    fn unknown_keys_are_ignored_and_blank_lines_skipped() {
        let text = r#"
NAME="sda1" KNAME="sda1" PKNAME="sda" TYPE="part" PATH="/dev/sda1" SIZE="1024"

NAME="sda" KNAME="sda" PKNAME="sda1" TYPE="disk" PATH="/dev/sda"
"#;
        let kinds: Vec<_> = parse_lsblk(text)
            .unwrap()
            .into_iter()
            .map(|r| r.kind)
            .collect();
        assert_eq!(kinds, ["part", "disk"]);
    }

    #[test]
    fn a_missing_key_is_an_error_naming_tool_line_and_key() {
        let text = r#"NAME="sda1" KNAME="sda1" PKNAME="sda" TYPE="part" PATH="/dev/sda1"

NAME="sda" KNAME="sda" TYPE="disk" PATH="/dev/sda"
"#;
        let error = parse_lsblk(text).unwrap_err();
        assert_eq!(
            error,
            ParseReason::MissingKey {
                key: "PKNAME".to_string()
            }
            .at(Tool::Lsblk, 3)
        );
        assert_eq!(error.to_string(), "lsblk line 3: missing key PKNAME");
    }

    #[test]
    fn a_non_utf8_value_is_an_error() {
        let text = r#"NAME="x" KNAME="dm-0" PKNAME="" TYPE="crypt" PATH="/dev/mapper/\xff""#;
        assert_eq!(
            parse_lsblk(text),
            Err(ParseReason::NotUtf8 {
                key: "PATH".to_string()
            }
            .at(Tool::Lsblk, 1))
        );
    }

    #[test]
    fn a_malformed_line_is_an_error_with_its_line_number() {
        let text = r#"NAME="sda1" KNAME="sda1" PKNAME="sda" TYPE="part" PATH="/dev/sda1"
NAME="sda"#;
        assert_eq!(
            parse_lsblk(text),
            Err(ParseReason::UnterminatedQuote.at(Tool::Lsblk, 2))
        );
    }

    #[test]
    fn empty_output_has_no_rows() {
        assert_eq!(parse_lsblk(""), Ok(Vec::new()));
    }
}
