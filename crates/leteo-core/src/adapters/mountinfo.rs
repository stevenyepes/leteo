//! The parser for the kernel's `/proc/<pid>/mountinfo`: the mount point of
//! every mount, in the kernel's order.
//!
//! A line is space-separated fields, the fifth the mount point, e.g.
//! `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw`. In a
//! path the kernel writes a space, tab, newline and backslash as a `\`
//! and three octal digits (`\040`, `\011`, `\012`, `\134`), so a field
//! never holds a space.

use std::fmt;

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
}

impl fmt::Display for MountinfoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMountPoint { line } => write!(f, "mountinfo line {line}: no mount point"),
            Self::InvalidEscape { line } => write!(f, "mountinfo line {line}: invalid escape"),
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
}
