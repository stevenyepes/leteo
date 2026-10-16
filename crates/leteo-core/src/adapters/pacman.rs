//! The parsers for `pacman -Qdtq`, the names of the installed packages that
//! were pulled in as dependencies and that nothing needs any more, and for
//! `pacman -Qi`, the fields of each installed package named.
//!
//! The pacman-orphans [detector](crate::detectors::pacman_orphans::DETECTOR)
//! probes `pacman -Qdti`, which prints the `-Qi` block of every orphan, and
//! reads it with [`package_info`] (D213). The helper re-checks the names it is
//! asked to remove against [`orphans`].

use std::collections::BTreeSet;
use std::fmt;

/// Parses the whole output of `pacman -Qdtq` into the set of orphan names.
///
/// Each line is one package name, trimmed. Blank and whitespace-only lines
/// are skipped, so empty output gives an empty set. Names are not checked
/// here: the caller compares them with the names it was asked to remove.
pub fn orphans(qdtq: &str) -> BTreeSet<String> {
    qdtq.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// One package's block of `pacman -Qi` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageInfo {
    /// The package name: the block's first field.
    pub name: String,
    /// The installed version, such as `1.2.3-1`: the block's second field.
    pub version: String,
    /// The `Installed Size`, in bytes, when the block has that English label
    /// and its value parses.
    pub installed_bytes: Option<u64>,
}

/// Why a block of `pacman -Qi` output could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseReason {
    /// A line that starts a field but holds no `:`.
    NotAField,
    /// A block with fewer than two fields, so no name and version.
    MissingNameOrVersion,
}

/// `pacman -Qi` output that could not be parsed, e.g.
/// `pacman -Qi line 3: not a "Label : value" field`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The 1-based line: the line itself for [`ParseReason::NotAField`], the
    /// block's first line for [`ParseReason::MissingNameOrVersion`].
    pub line: usize,
    /// What was wrong.
    pub reason: ParseReason,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.reason {
            ParseReason::NotAField => "not a \"Label : value\" field",
            ParseReason::MissingNameOrVersion => "a package without a name and version",
        };
        write!(f, "pacman -Qi line {}: {reason}", self.line)
    }
}

impl std::error::Error for ParseError {}

/// The label pacman gives the installed size, in English.
const INSTALLED_SIZE: &str = "Installed Size";

/// Parses the whole output of `pacman -Qi` (or `-Qdti`) into one
/// [`PackageInfo`] per block, in output order.
///
/// Blocks are separated by blank lines. A field is a line that does not start
/// with whitespace, `Label : value`, split at its first `:`, both sides
/// trimmed. A line that starts with whitespace continues the field above it,
/// such as the second optional dependency, and is skipped.
///
/// Labels are translated under a non-English locale, so the name and version
/// are read by position: pacman always prints them first and second. The size
/// is read from the `Installed Size` label only, with [`parse_installed_size`];
/// a block without it, or whose value does not parse, has no size rather than
/// failing, so the package is still listed. A field line without `:`, or a
/// block with fewer than two fields, is an error. Empty output gives no
/// packages.
pub fn package_info(qi: &str) -> Result<Vec<PackageInfo>, ParseError> {
    let mut packages = Vec::new();
    let mut fields: Vec<(&str, &str)> = Vec::new();
    let mut block_start = 0;
    for (index, line) in qi.lines().chain([""]).enumerate() {
        let line_number = index + 1;
        if line.trim().is_empty() {
            if !fields.is_empty() {
                packages.push(block(&fields, block_start)?);
                fields.clear();
            }
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let Some((label, value)) = line.split_once(':') else {
            return Err(ParseError {
                line: line_number,
                reason: ParseReason::NotAField,
            });
        };
        if fields.is_empty() {
            block_start = line_number;
        }
        fields.push((label.trim(), value.trim()));
    }
    Ok(packages)
}

/// The [`PackageInfo`] of one block's fields, which start at `line`.
fn block(fields: &[(&str, &str)], line: usize) -> Result<PackageInfo, ParseError> {
    let [(_, name), (_, version), ..] = fields else {
        return Err(ParseError {
            line,
            reason: ParseReason::MissingNameOrVersion,
        });
    };
    let installed_bytes = fields
        .iter()
        .find(|(label, _)| *label == INSTALLED_SIZE)
        .and_then(|(_, value)| parse_installed_size(value));
    Ok(PackageInfo {
        name: name.to_string(),
        version: version.to_string(),
        installed_bytes,
    })
}

/// The binary units pacman's `humanize_size` writes, and their power of 1024.
const UNITS: [(&str, u32); 6] = [
    ("B", 0),
    ("KiB", 1),
    ("MiB", 2),
    ("GiB", 3),
    ("TiB", 4),
    ("PiB", 5),
];

/// The bytes in one size as `pacman -Qi` writes it, such as `1.50 MiB` or
/// `512.00 B`.
///
/// The value is `digits[.digits]`, with `,` accepted as the decimal separator
/// as a non-English locale writes it, then one space, then a binary unit from
/// `B` to `PiB`, matched case-sensitively. It is computed in integers and
/// truncated to whole bytes. pacman rounds to two decimals, so the result is
/// as close as its output allows. Anything else, or a value too large for a
/// `u64`, is `None`.
pub fn parse_installed_size(s: &str) -> Option<u64> {
    let (mantissa, unit) = s.trim().split_once(' ')?;
    let power = UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|&(_, power)| power)?;
    let (whole, fraction) = mantissa.split_once(['.', ',']).unwrap_or((mantissa, ""));
    if whole.is_empty()
        || (mantissa.len() > whole.len() && fraction.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    // `whole.fraction` is `digits / 10^k`, `k` the fraction's length, so the
    // product is exact before the one division.
    let mut digits: u128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        digits = digits.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
    }
    let scale = 10u128.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    let bytes = digits.checked_mul(1024u128.pow(power))? / scale;
    u64::try_from(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const QI: &str = include_str!("fixtures/pacman-qi.txt");
    const QI_LOCALISED: &str = include_str!("fixtures/pacman-qi-localised.txt");
    const QDTQ: &str = include_str!("fixtures/pacman-qdtq.txt");

    fn info(name: &str, version: &str, installed_bytes: Option<u64>) -> PackageInfo {
        PackageInfo {
            name: name.to_string(),
            version: version.to_string(),
            installed_bytes,
        }
    }

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn orphans_reads_one_name_per_line() {
        assert_eq!(
            orphans("libfoo\npython-bar\nlib32-gcc-libs"),
            names(&["libfoo", "python-bar", "lib32-gcc-libs"])
        );
    }

    #[test]
    fn orphans_keeps_names_with_plus_at_and_dot() {
        let cases = [
            ("gtk+\n", names(&["gtk+"])),
            ("foo@1.2_x\n", names(&["foo@1.2_x"])),
            ("python3.12-bar\n", names(&["python3.12-bar"])),
        ];
        for (case, expected) in cases {
            assert_eq!(orphans(case), expected, "{case:?}");
        }
    }

    #[test]
    fn orphans_ignores_a_trailing_newline() {
        assert_eq!(orphans("libfoo\nlibbar\n"), names(&["libfoo", "libbar"]));
    }

    #[test]
    fn orphans_ignores_blank_lines() {
        let cases = [
            "libfoo\n\nlibbar\n",
            "\nlibfoo\nlibbar",
            "libfoo\n   \n\t\nlibbar\n",
            "  libfoo  \nlibbar\r\n",
        ];
        for case in cases {
            assert_eq!(orphans(case), names(&["libfoo", "libbar"]), "{case:?}");
        }
    }

    #[test]
    fn orphans_of_empty_output_is_empty() {
        for case in ["", "\n", "  \n\t\n"] {
            assert_eq!(orphans(case), BTreeSet::new(), "{case:?}");
        }
    }

    #[test]
    fn the_qdtq_fixture_lists_three_orphans() {
        assert_eq!(orphans(QDTQ), names(&["gtk+", "libfoo", "python-bar"]));
    }

    #[test]
    fn package_info_reads_each_block_of_the_qi_fixture() {
        assert_eq!(
            package_info(QI),
            Ok(vec![
                info("libfoo", "1.2.3-1", Some(1_572_864)),
                info("python-bar", "0.9.1-3", Some(250_265)),
                info("gtk+", "1.2.10-15", Some(512)),
            ])
        );
    }

    #[test]
    fn the_qi_blocks_name_exactly_the_qdtq_orphans() {
        let found: BTreeSet<String> = package_info(QI)
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(found, orphans(QDTQ));
    }

    #[test]
    fn translated_labels_keep_the_name_and_version_but_lose_the_size() {
        assert_eq!(
            package_info(QI_LOCALISED),
            Ok(vec![info("libfoo", "1.2.3-1", None)])
        );
    }

    #[test]
    fn an_unparseable_installed_size_is_no_size_not_an_error() {
        let qi = "Name : a\nVersion : 1-1\nInstalled Size : lots\n";
        assert_eq!(package_info(qi), Ok(vec![info("a", "1-1", None)]));
    }

    #[test]
    fn continuation_lines_and_extra_blank_lines_are_skipped() {
        let qi = "\n\nName : a\nVersion : 1-1\nOptional Deps : b: why\n   c: x : y\n\
                  Installed Size : 2.00 KiB\n\n\n\nName : d\nVersion : 2-1\n";
        assert_eq!(
            package_info(qi),
            Ok(vec![info("a", "1-1", Some(2048)), info("d", "2-1", None)])
        );
    }

    #[test]
    fn a_value_holding_colons_is_split_at_the_first_one() {
        let qi = "Name : a\nVersion : 1:2.0-1\nURL : https://x.org\n";
        assert_eq!(package_info(qi), Ok(vec![info("a", "1:2.0-1", None)]));
    }

    #[test]
    fn empty_output_has_no_packages() {
        for qi in ["", "\n", "  \n\t\n"] {
            assert_eq!(package_info(qi), Ok(vec![]), "{qi:?}");
        }
    }

    #[test]
    fn a_line_without_a_colon_is_an_error() {
        let err = package_info("Name : a\nVersion : 1-1\ngarbage\n").unwrap_err();
        assert_eq!(
            err,
            ParseError {
                line: 3,
                reason: ParseReason::NotAField
            }
        );
        assert_eq!(
            err.to_string(),
            "pacman -Qi line 3: not a \"Label : value\" field"
        );
    }

    #[test]
    fn a_block_without_a_version_is_an_error() {
        assert_eq!(
            package_info("Name : a\nVersion : 1-1\n\nName : b\n"),
            Err(ParseError {
                line: 4,
                reason: ParseReason::MissingNameOrVersion
            })
        );
    }

    #[test]
    fn installed_sizes_are_binary_and_truncated() {
        let cases = [
            ("0.00 B", Some(0)),
            ("512.00 B", Some(512)),
            ("1.00 KiB", Some(1024)),
            ("244.40 KiB", Some(250_265)),
            ("1.50 MiB", Some(1_572_864)),
            ("1,50 MiB", Some(1_572_864)),
            ("2 GiB", Some(2_147_483_648)),
            ("1.00 TiB", Some(1_099_511_627_776)),
            ("3.25 PiB", Some(3_659_174_697_238_528)),
            (" 1.00 KiB ", Some(1024)),
        ];
        for (size, expected) in cases {
            assert_eq!(parse_installed_size(size), expected, "{size:?}");
        }
    }

    #[test]
    fn other_sizes_do_not_parse() {
        for size in [
            "",
            "1.50",
            "MiB",
            "1.50MiB",
            "1.50 mib",
            "1.50 MB",
            "1.50  MiB",
            "1. MiB",
            ".5 MiB",
            "-1.00 KiB",
            "1.5.0 KiB",
            "1,5,0 KiB",
            "1.50 EiB",
            "99999.00 PiB",
        ] {
            assert_eq!(parse_installed_size(size), None, "{size:?}");
        }
    }
}
