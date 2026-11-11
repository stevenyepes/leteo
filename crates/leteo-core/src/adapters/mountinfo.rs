//! The parser for the kernel's `/proc/<pid>/mountinfo`: the mount point of
//! every mount, in the kernel's order, its device and its filesystem type.
//!
//! A line is space-separated fields, the third the device and the fifth the
//! mount point, e.g.
//! `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw`; the
//! field after the lone `-` that ends the optional fields is the
//! filesystem type. In a path the kernel writes a space, tab, newline and
//! backslash as a `\` and three octal digits (`\040`, `\011`, `\012`,
//! `\134`), so a field never holds a space.

use std::fmt;
use std::path::Path;

/// A line of mountinfo that could not be parsed, e.g.
/// `mountinfo line 3: no mount point`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MountinfoError {
    /// A line with fewer than five fields, or an empty fifth one.
    NoMountPoint {
        /// The 1-based line number.
        line: usize,
    },
    /// A `\` in the mount point that does not start three octal digits of
    /// one byte.
    InvalidEscape {
        /// The 1-based line number.
        line: usize,
    },
    /// A line with no `-` separator after its mount options, or an empty
    /// field after it.
    NoFsType {
        /// The 1-based line number.
        line: usize,
    },
    /// A line whose third field, the device, is empty.
    NoDevice {
        /// The 1-based line number.
        line: usize,
    },
}

impl fmt::Display for MountinfoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMountPoint { line } => write!(f, "mountinfo line {line}: no mount point"),
            Self::InvalidEscape { line } => write!(f, "mountinfo line {line}: invalid escape"),
            Self::NoFsType { line } => write!(f, "mountinfo line {line}: no filesystem type"),
            Self::NoDevice { line } => write!(f, "mountinfo line {line}: no device"),
        }
    }
}

impl std::error::Error for MountinfoError {}

/// Parses the whole of a mountinfo file into its mount points, decoded, in
/// order. Blank lines are skipped.
///
/// A mount point whose decoded bytes are not UTF-8 is kept, its invalid
/// bytes replaced with U+FFFD, rather than skipped as findmnt's parser
/// skips one: the components before them are exact, so a path that holds
/// the mount is still seen to, and a mount point is only ever refused, so
/// a wrong match refuses too much, never too little.
///
/// # Errors
///
/// A [`MountinfoError`] naming the 1-based line if a line has no mount
/// point or a malformed escape in it.
pub fn mount_points(text: &str) -> Result<Vec<String>, MountinfoError> {
    let mut points = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_number = index + 1;
        let field = line
            .split(' ')
            .nth(4)
            .filter(|field| !field.is_empty())
            .ok_or(MountinfoError::NoMountPoint { line: line_number })?;
        let bytes = unescape(field).ok_or(MountinfoError::InvalidEscape { line: line_number })?;
        points.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    Ok(points)
}

/// One mount of a mountinfo file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// The mount point, decoded as [`mount_points`] decodes it.
    pub mount_point: String,
    /// The device of the filesystem's superblock, the third field verbatim,
    /// `major:minor`, e.g. `0:45`. Every subvolume and bind mount of one
    /// btrfs filesystem shares it, though `stat`'s `st_dev` differs per
    /// subvolume.
    pub device: String,
    /// The filesystem type, e.g. `ext4` or `vfat`, decoded the same way.
    pub fs_type: String,
}

/// Parses the whole of a mountinfo file into its mounts, in order, each
/// with its mount point as [`mount_points`] reads it, its device and its
/// filesystem type. Blank lines are skipped.
///
/// # Errors
///
/// Those of [`mount_points`], then, naming the 1-based line,
/// [`MountinfoError::NoDevice`] if a line's third field is empty and
/// [`MountinfoError::NoFsType`] if it has no `-` separator after its sixth
/// field or nothing after it.
pub fn mounts(text: &str) -> Result<Vec<Mount>, MountinfoError> {
    let points = mount_points(text)?;
    let lines = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty());
    lines
        .zip(points)
        .map(|((index, fields), mount_point)| {
            let line = index + 1;
            let device = fields
                .split(' ')
                .nth(2)
                .filter(|field| !field.is_empty())
                .ok_or(MountinfoError::NoDevice { line })?;
            let fs_type = fields
                .split(' ')
                .skip(6)
                .skip_while(|field| *field != "-")
                .nth(1)
                .filter(|field| !field.is_empty())
                .ok_or(MountinfoError::NoFsType { line })?;
            let bytes = unescape(fs_type).ok_or(MountinfoError::InvalidEscape { line })?;
            Ok(Mount {
                mount_point,
                device: device.to_owned(),
                fs_type: String::from_utf8_lossy(&bytes).into_owned(),
            })
        })
        .collect()
}

/// The mount that holds `path` among `mounts`: the one whose mount point is
/// the longest whole-component prefix of `path`, the last listed when
/// several share it, as the later mount is the one on top. `None` when no
/// mount holds `path`, such as a relative one.
pub fn mount_at<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|mount| path.starts_with(&mount.mount_point))
        .fold(None, |best: Option<&Mount>, mount| match best {
            Some(best) if best.mount_point.len() > mount.mount_point.len() => Some(best),
            _ => Some(mount),
        })
}

/// The filesystem type of the mount that holds `path` among `mounts`; see
/// [`mount_at`].
pub fn fs_type_at<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a str> {
    mount_at(mounts, path).map(|mount| mount.fs_type.as_str())
}

/// `field` with every `\ooo` octal escape decoded to its byte, or `None`
/// when a `\` does not start three octal digits of at most `\377`.
fn unescape(field: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(field.len());
    let mut rest = field.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first != b'\\' {
            bytes.push(first);
            rest = tail;
            continue;
        }
        let digits = tail.get(..3)?;
        let value = digits.iter().try_fold(0u16, |value, &digit| {
            matches!(digit, b'0'..=b'7').then(|| value * 8 + u16::from(digit - b'0'))
        })?;
        bytes.push(u8::try_from(value).ok()?);
        rest = &tail[3..];
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sanitised mountinfo: `/`, `/home`, a mount point with a space, and
    /// one with a tab, a newline and a backslash.
    const MOUNTINFO: &str = r"22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/mapper/root rw,subvol=/@
23 22 0:21 /@home /home rw,relatime shared:2 - btrfs /dev/mapper/root rw,subvol=/@home
41 23 8:17 / /home/ana/My\040Disk rw,nosuid shared:30 - ext4 /dev/sdb1 rw
42 23 8:18 / /mnt/a\011b\012c\134d rw shared:31 - ext4 /dev/sdb2 rw
";

    #[test]
    fn mount_points_are_the_fifth_fields_decoded_in_order() {
        assert_eq!(
            mount_points(MOUNTINFO),
            Ok(vec![
                "/".to_string(),
                "/home".to_string(),
                "/home/ana/My Disk".to_string(),
                "/mnt/a\tb\nc\\d".to_string(),
            ])
        );
    }

    #[test]
    fn blank_lines_are_skipped() {
        let text = format!("\n{MOUNTINFO}\n\n");
        assert_eq!(mount_points(&text).map(|points| points.len()), Ok(4));
    }

    #[test]
    fn empty_text_has_no_mount_points() {
        assert_eq!(mount_points(""), Ok(Vec::new()));
    }

    #[test]
    fn a_line_without_a_mount_point_is_an_error_with_its_line_number() {
        let text = format!("{MOUNTINFO}24 22 0:22 /\n");
        let error = mount_points(&text).unwrap_err();
        assert_eq!(error, MountinfoError::NoMountPoint { line: 5 });
        assert_eq!(error.to_string(), "mountinfo line 5: no mount point");
    }

    #[test]
    fn a_doubled_space_before_the_mount_point_is_an_error() {
        assert_eq!(
            mount_points("24 22 0:22 /  /x rw - ext4 /dev/sda1 rw"),
            Err(MountinfoError::NoMountPoint { line: 1 })
        );
    }

    #[test]
    fn a_malformed_escape_is_an_error_with_its_line_number() {
        for point in [r"/a\04", r"/a\", r"/a\x20", r"/a\048", r"/a\400"] {
            let text = format!("22 1 0:21 / / rw - btrfs /dev/root rw\n24 22 0:22 / {point} rw");
            let error = mount_points(&text).unwrap_err();
            assert_eq!(error, MountinfoError::InvalidEscape { line: 2 }, "{point}");
            assert_eq!(error.to_string(), "mountinfo line 2: invalid escape");
        }
    }

    #[test]
    fn an_escape_of_a_byte_that_is_not_utf8_is_replaced_and_its_prefix_kept() {
        assert_eq!(
            mount_points(r"24 22 0:22 / /a/\377b rw - ext4 /dev/sda1 rw"),
            Ok(vec!["/a/\u{FFFD}b".to_string()])
        );
    }

    #[test]
    fn mounts_pair_each_mount_point_with_the_type_after_the_separator() {
        let text = format!("\n{MOUNTINFO}24 22 0:30 / /mnt/usb rw - vfat /dev/sdc1 rw\n");
        let mounts = mounts(&text).unwrap();
        let types: Vec<(&str, &str)> = mounts
            .iter()
            .map(|m| (m.mount_point.as_str(), m.fs_type.as_str()))
            .collect();
        assert_eq!(
            types,
            vec![
                ("/", "btrfs"),
                ("/home", "btrfs"),
                ("/home/ana/My Disk", "ext4"),
                ("/mnt/a\tb\nc\\d", "ext4"),
                ("/mnt/usb", "vfat"),
            ]
        );
    }

    #[test]
    fn a_line_without_a_type_is_an_error_with_its_line_number() {
        for line in [
            "24 22 0:22 / /x rw shared:1",
            "24 22 0:22 / /x rw shared:1 -",
            // A `-` among the first six fields is no separator.
            "24 22 0:22 / - rw",
        ] {
            let text = format!("{MOUNTINFO}{line}\n");
            let error = mounts(&text).unwrap_err();
            assert_eq!(error, MountinfoError::NoFsType { line: 5 }, "{line}");
            assert_eq!(error.to_string(), "mountinfo line 5: no filesystem type");
        }
    }

    #[test]
    fn mounts_keep_each_device_verbatim() {
        let mounts = mounts(MOUNTINFO).unwrap();
        let devices: Vec<&str> = mounts.iter().map(|m| m.device.as_str()).collect();
        assert_eq!(devices, vec!["0:21", "0:21", "8:17", "8:18"]);
    }

    #[test]
    fn a_line_with_an_empty_device_is_an_error_with_its_line_number() {
        let text = format!("{MOUNTINFO}24 22  / /x rw - ext4 /dev/sda1 rw\n");
        let error = mounts(&text).unwrap_err();
        assert_eq!(error, MountinfoError::NoDevice { line: 5 });
        assert_eq!(error.to_string(), "mountinfo line 5: no device");
    }

    #[test]
    fn the_mount_at_a_path_is_its_longest_and_the_later_of_two_alike() {
        let text = format!(
            "{MOUNTINFO}50 22 8:33 / /mnt/usb rw - ext4 /dev/sdc1 rw\n\
             51 22 8:34 / /mnt/usb rw - vfat /dev/sdd1 rw\n"
        );
        let mounts = mounts(&text).unwrap();
        let at = |path: &str| mount_at(&mounts, Path::new(path)).map(|m| m.device.as_str());

        assert_eq!(at("/home/ana/vm.img"), Some("0:21"));
        assert_eq!(at("/srv/vm"), Some("0:21"));
        assert_eq!(at("/home/ana/My Disk/vm"), Some("8:17"));
        assert_eq!(at("/mnt/usb/folder"), Some("8:34"));
        assert_eq!(at("relative"), None);
    }

    #[test]
    fn a_line_without_a_mount_point_fails_mounts_as_it_fails_mount_points() {
        assert_eq!(
            mounts("24 22 0:22 /\n"),
            Err(MountinfoError::NoMountPoint { line: 1 })
        );
    }

    #[test]
    fn the_type_at_a_path_is_its_longest_mount_and_the_later_of_two_alike() {
        let text = format!(
            "{MOUNTINFO}50 22 8:33 / /mnt/usb rw - ext4 /dev/sdc1 rw\n\
             51 22 8:34 / /mnt/usb rw - vfat /dev/sdd1 rw\n"
        );
        let mounts = mounts(&text).unwrap();
        let at = |path: &str| fs_type_at(&mounts, Path::new(path));

        assert_eq!(at("/home/ana/My Disk/vm"), Some("ext4"));
        assert_eq!(at("/home/ana/My Diskette"), Some("btrfs"));
        assert_eq!(at("/mnt/usb"), Some("vfat"));
        assert_eq!(at("/mnt/usb/folder"), Some("vfat"));
        assert_eq!(at("/var"), Some("btrfs"));
        assert_eq!(at("relative"), None);
    }
}
