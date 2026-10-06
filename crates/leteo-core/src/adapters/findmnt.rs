//! The parser for `findmnt -P -b -o
//! TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS,UUID,SIZE,USED,AVAIL`: one
//! [`MountRow`] per mount, in findmnt's order.

use super::pairs::{parse_pairs, ParseError, ParseReason, Tool};

/// One line of findmnt output: a mount and the filesystem behind it.
///
/// Adapter-internal data, not a domain type; [`MountRow`]s are grouped into
/// Volumes by a later step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountRow {
    /// Where the filesystem is mounted, e.g. `/home`.
    pub target: String,
    /// The device behind the mount, with findmnt's trailing `[fsroot]`
    /// suffix stripped, e.g. `/dev/mapper/luks-test`.
    pub source: String,
    /// The filesystem type, e.g. `btrfs`.
    pub fs_type: String,
    /// The directory of the filesystem mounted at `target`, e.g. `/@home`
    /// for a btrfs subvolume or `/` for a whole filesystem.
    pub fsroot: String,
    /// The mount options, verbatim and in order, e.g. `subvol=/@home`.
    pub options: Vec<String>,
    /// The filesystem UUID; empty when the filesystem has none.
    pub uuid: String,
    /// The filesystem size in bytes; `None` when findmnt leaves it empty.
    pub size: Option<u64>,
    /// The bytes in use; `None` when findmnt leaves it empty.
    pub used: Option<u64>,
    /// The bytes available; `None` when findmnt leaves it empty.
    pub avail: Option<u64>,
}

/// Parses the whole output of findmnt into [`MountRow`]s.
///
/// Blank lines are skipped, and so is a row with a value that is not UTF-8:
/// Leteo shows exact paths, never lossy ones. Skipping the row drops its
/// mount, so a Volume whose only mount it was disappears, and a btrfs Volume
/// loses that mount, which a Scan then does not walk (D41). Keys other than
/// the nine requested are ignored.
///
/// # Errors
///
/// A [`ParseError`] naming the 1-based line if a line is malformed, lacks
/// one of the nine keys, or has a size that is neither empty nor decimal.
pub fn parse_findmnt(text: &str) -> Result<Vec<MountRow>, ParseError> {
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let pairs = match parse_pairs(line) {
            Ok(pairs) => pairs,
            Err(ParseReason::NotUtf8 { .. }) => continue,
            Err(reason) => return Err(reason.at(Tool::Findmnt, index + 1)),
        };
        rows.push(mount_row(&pairs).map_err(|reason| reason.at(Tool::Findmnt, index + 1))?);
    }
    Ok(rows)
}

/// Builds a [`MountRow`] from the pairs of one line.
fn mount_row(pairs: &[(String, String)]) -> Result<MountRow, ParseReason> {
    let fsroot = value(pairs, "FSROOT")?;
    let options = value(pairs, "OPTIONS")?;
    Ok(MountRow {
        target: value(pairs, "TARGET")?.to_string(),
        source: strip_fsroot(value(pairs, "SOURCE")?, fsroot).to_string(),
        fs_type: value(pairs, "FSTYPE")?.to_string(),
        fsroot: fsroot.to_string(),
        options: if options.is_empty() {
            Vec::new()
        } else {
            options.split(',').map(str::to_string).collect()
        },
        uuid: value(pairs, "UUID")?.to_string(),
        size: bytes(pairs, "SIZE")?,
        used: bytes(pairs, "USED")?,
        avail: bytes(pairs, "AVAIL")?,
    })
}

/// The value of the first pair with `key`.
fn value<'a>(pairs: &'a [(String, String)], key: &str) -> Result<&'a str, ParseReason> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .ok_or_else(|| ParseReason::MissingKey {
            key: key.to_string(),
        })
}

/// A byte count: `None` when empty, otherwise plain decimal digits.
fn bytes(pairs: &[(String, String)], key: &str) -> Result<Option<u64>, ParseReason> {
    let value = value(pairs, key)?;
    if value.is_empty() {
        return Ok(None);
    }
    let invalid = || ParseReason::InvalidNumber {
        key: key.to_string(),
        value: value.to_string(),
    };
    // `u64::from_str` also takes a leading `+`; findmnt never writes one.
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map(Some).map_err(|_| invalid())
}

/// Strips the trailing `[fsroot]` findmnt appends to SOURCE for a btrfs
/// subvolume or a bind mount (R3), e.g. `/dev/mapper/x[/@home]` becomes
/// `/dev/mapper/x`.
///
/// The suffix is matched against FSROOT first, so a fsroot that holds
/// brackets itself is stripped whole; otherwise from the last `[`.
fn strip_fsroot<'a>(source: &'a str, fsroot: &str) -> &'a str {
    if let Some(device) = source
        .strip_suffix(']')
        .and_then(|s| s.strip_suffix(fsroot))
        .and_then(|s| s.strip_suffix('['))
    {
        return device;
    }
    match source.strip_suffix(']').and_then(|s| s.rfind('[')) {
        Some(open) => &source[..open],
        None => source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sanitised three-mount system: btrfs root and home subvolumes on
    /// LUKS, and a Docker overlay with no sizes.
    const FINDMNT: &str = r#"TARGET="/" SOURCE="/dev/mapper/luks-test[/@]" FSTYPE="btrfs" FSROOT="/@" OPTIONS="rw,noatime,compress=zstd:3,ssd,space_cache=v2,commit=120,subvolid=256,subvol=/@" UUID="11111111-2222-3333-4444-555555555555" SIZE="1999844147200" USED="812000000000" AVAIL="1186000000000"
TARGET="/home" SOURCE="/dev/mapper/luks-test[/@home]" FSTYPE="btrfs" FSROOT="/@home" OPTIONS="rw,noatime,compress=zstd:3,ssd,space_cache=v2,commit=120,subvolid=257,subvol=/@home" UUID="11111111-2222-3333-4444-555555555555" SIZE="1999844147200" USED="812000000000" AVAIL="1186000000000"
TARGET="/var/lib/docker/overlay2/abc/merged" SOURCE="overlay" FSTYPE="overlay" FSROOT="/" OPTIONS="rw,relatime,lowerdir=/l/A:/l/B" UUID="" SIZE="" USED="" AVAIL=""
"#;

    fn row(
        target: &str,
        source: &str,
        fs_type: &str,
        fsroot: &str,
        options: &[&str],
        uuid: &str,
        sizes: Option<(u64, u64, u64)>,
    ) -> MountRow {
        MountRow {
            target: target.to_string(),
            source: source.to_string(),
            fs_type: fs_type.to_string(),
            fsroot: fsroot.to_string(),
            options: options.iter().map(|o| o.to_string()).collect(),
            uuid: uuid.to_string(),
            size: sizes.map(|s| s.0),
            used: sizes.map(|s| s.1),
            avail: sizes.map(|s| s.2),
        }
    }

    /// A one-line findmnt output with every key, `TARGET` and `SIZE` set.
    fn line(target: &str, size: &str) -> String {
        format!(
            r#"TARGET="{target}" SOURCE="/dev/sda1" FSTYPE="ext4" FSROOT="/" OPTIONS="rw" UUID="u" SIZE="{size}" USED="1" AVAIL="2""#
        )
    }

    #[test]
    fn a_full_output_parses_into_rows_in_order() {
        let sizes = Some((1_999_844_147_200, 812_000_000_000, 1_186_000_000_000));
        let uuid = "11111111-2222-3333-4444-555555555555";
        assert_eq!(
            parse_findmnt(FINDMNT),
            Ok(vec![
                row(
                    "/",
                    "/dev/mapper/luks-test",
                    "btrfs",
                    "/@",
                    &[
                        "rw",
                        "noatime",
                        "compress=zstd:3",
                        "ssd",
                        "space_cache=v2",
                        "commit=120",
                        "subvolid=256",
                        "subvol=/@"
                    ],
                    uuid,
                    sizes,
                ),
                row(
                    "/home",
                    "/dev/mapper/luks-test",
                    "btrfs",
                    "/@home",
                    &[
                        "rw",
                        "noatime",
                        "compress=zstd:3",
                        "ssd",
                        "space_cache=v2",
                        "commit=120",
                        "subvolid=257",
                        "subvol=/@home"
                    ],
                    uuid,
                    sizes,
                ),
                row(
                    "/var/lib/docker/overlay2/abc/merged",
                    "overlay",
                    "overlay",
                    "/",
                    &["rw", "relatime", "lowerdir=/l/A:/l/B"],
                    "",
                    None,
                ),
            ])
        );
    }

    #[test]
    fn the_fsroot_suffix_is_stripped_from_source() {
        let rows = parse_findmnt(FINDMNT).unwrap();
        assert_eq!(rows[1].source, "/dev/mapper/luks-test");
        assert_eq!(rows[1].fsroot, "/@home");
    }

    #[test]
    fn a_suffix_with_brackets_inside_is_stripped_whole() {
        let text = r#"TARGET="/b" SOURCE="/dev/sda1[/@a[1]]" FSTYPE="btrfs" FSROOT="/@a[1]" OPTIONS="" UUID="u" SIZE="1" USED="1" AVAIL="0""#;
        assert_eq!(parse_findmnt(text).unwrap()[0].source, "/dev/sda1");
    }

    #[test]
    fn a_suffix_that_is_not_the_fsroot_is_still_stripped() {
        let text = r#"TARGET="/b" SOURCE="/dev/sda1[/x]" FSTYPE="ext4" FSROOT="/" OPTIONS="" UUID="u" SIZE="1" USED="1" AVAIL="0""#;
        assert_eq!(parse_findmnt(text).unwrap()[0].source, "/dev/sda1");
    }

    #[test]
    fn options_are_kept_verbatim_and_in_order() {
        let options = &parse_findmnt(FINDMNT).unwrap()[1].options;
        assert_eq!(options[1], "noatime");
        assert_eq!(options[5], "commit=120");
        assert_eq!(options.last().map(String::as_str), Some("subvol=/@home"));
    }

    #[test]
    fn empty_options_give_an_empty_list() {
        let text = r#"TARGET="/" SOURCE="/dev/sda1" FSTYPE="ext4" FSROOT="/" OPTIONS="" UUID="u" SIZE="1" USED="1" AVAIL="0""#;
        assert_eq!(
            parse_findmnt(text).unwrap()[0].options,
            Vec::<String>::new()
        );
    }

    #[test]
    fn sizes_are_the_exact_byte_counts() {
        let home = &parse_findmnt(FINDMNT).unwrap()[1];
        assert_eq!(home.size, Some(1_999_844_147_200));
        assert_eq!(home.used, Some(812_000_000_000));
        assert_eq!(home.avail, Some(1_186_000_000_000));
    }

    #[test]
    fn an_overlay_with_empty_sizes_has_none() {
        let overlay = &parse_findmnt(FINDMNT).unwrap()[2];
        assert_eq!(overlay.fs_type, "overlay");
        assert_eq!(
            (overlay.size, overlay.used, overlay.avail),
            (None, None, None)
        );
    }

    #[test]
    fn an_escaped_space_in_target_decodes() {
        let rows = parse_findmnt(&line(r"/home/ana/My\x20Disk", "1")).unwrap();
        assert_eq!(rows[0].target, "/home/ana/My Disk");
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let text = format!(r#"{} LABEL="data""#, line("/", "1"));
        assert_eq!(parse_findmnt(&text).unwrap().len(), 1);
    }

    #[test]
    fn blank_lines_are_skipped() {
        let text = format!("\n{}\n\n{}\n\n", line("/", "1"), line("/home", "2"));
        let targets: Vec<_> = parse_findmnt(&text)
            .unwrap()
            .into_iter()
            .map(|r| r.target)
            .collect();
        assert_eq!(targets, ["/", "/home"]);
    }

    #[test]
    fn a_row_with_a_non_utf8_target_is_skipped() {
        let text = format!(
            "{}\n{}\n{}",
            line("/", "1"),
            line(r"/mnt/\xff", "2"),
            line("/home", "3")
        );
        let targets: Vec<_> = parse_findmnt(&text)
            .unwrap()
            .into_iter()
            .map(|r| r.target)
            .collect();
        assert_eq!(targets, ["/", "/home"]);
    }

    #[test]
    fn a_missing_key_is_an_error_naming_tool_line_and_key() {
        let text = format!(
            "{}\n\n{}",
            line("/", "1"),
            r#"TARGET="/home" SOURCE="/dev/sda2" FSTYPE="ext4" FSROOT="/" OPTIONS="rw" SIZE="1" USED="1" AVAIL="0""#
        );
        let error = parse_findmnt(&text).unwrap_err();
        assert_eq!(
            error,
            ParseReason::MissingKey {
                key: "UUID".to_string()
            }
            .at(Tool::Findmnt, 3)
        );
        assert_eq!(error.to_string(), "findmnt line 3: missing key UUID");
    }

    #[test]
    fn a_non_numeric_size_is_an_error() {
        let error = parse_findmnt(&line("/", "1.9T")).unwrap_err();
        assert_eq!(
            error,
            ParseReason::InvalidNumber {
                key: "SIZE".to_string(),
                value: "1.9T".to_string()
            }
            .at(Tool::Findmnt, 1)
        );
        assert_eq!(
            error.to_string(),
            "findmnt line 1: value of SIZE is not a number: \"1.9T\""
        );
        assert!(parse_findmnt(&line("/", "-1")).is_err());
        assert!(parse_findmnt(&line("/", " 1")).is_err());
    }

    #[test]
    fn a_malformed_line_is_an_error_with_its_line_number() {
        let text = format!("{}\n{}", line("/", "1"), r#"TARGET="/home"#);
        assert_eq!(
            parse_findmnt(&text),
            Err(ParseReason::UnterminatedQuote.at(Tool::Findmnt, 2))
        );
    }

    #[test]
    fn empty_output_has_no_rows() {
        assert_eq!(parse_findmnt(""), Ok(Vec::new()));
    }
}
