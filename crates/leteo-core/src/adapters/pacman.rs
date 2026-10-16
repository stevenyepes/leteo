//! The parsers for `pacman -Qdtq`, the names of the installed packages that
//! were pulled in as dependencies and that nothing needs any more, and for
//! `pacman -Qi`, the fields of each installed package named.
//!
//! The pacman-orphans [detector](crate::detectors::pacman_orphans::DETECTOR)
//! probes `pacman -Qdti`, which prints the `-Qi` block of every orphan, and
//! reads it with [`package_info`] (D220). The helper re-checks the names it is
//! asked to remove against [`orphans`].
//!
//! Also the parser for a listing of the pacman package cache, one
//! `<file name>\t<512-byte blocks>` line per file, and the rule that reads
//! from file names alone how much of the cache a trim to the newest version
//! of each package would reclaim. Versions compare as alpm compares them
//! ([`vercmp`]), never in string order.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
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

/// The compression suffixes a package file may carry, longest first so
/// `.pkg.tar.zst` is never read as the bare `.pkg.tar`.
const PACKAGE_SUFFIXES: [&str; 9] = [
    ".pkg.tar.zst",
    ".pkg.tar.xz",
    ".pkg.tar.gz",
    ".pkg.tar.bz2",
    ".pkg.tar.lz4",
    ".pkg.tar.lrz",
    ".pkg.tar.lzo",
    ".pkg.tar.Z",
    ".pkg.tar",
];

/// The version of a package file: `[epoch:]pkgver-pkgrel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkgVersion {
    /// The epoch, `0` when the file name has none.
    pub epoch: u64,
    /// The upstream version, without the epoch.
    pub pkgver: String,
    /// The packager's release, e.g. `1` or `1.1`.
    pub pkgrel: String,
}

/// A package file in the pacman cache, read from its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkgFile {
    /// The package name, which may hold hyphens (`lib32-gcc-libs`).
    pub name: String,
    /// The package version.
    pub version: PkgVersion,
    /// The architecture, e.g. `x86_64` or `any`.
    pub arch: String,
}

/// Reads a cache file name as `name-pkgver-pkgrel-arch.pkg.tar[.<ext>]`,
/// splitting from the right so the name may hold hyphens.
///
/// A `.sig` file reads as the package file it signs. A partial download
/// (`.part`), a `download-*` temporary and any name not of that shape are
/// `None`.
pub fn package_file(file_name: &str) -> Option<PkgFile> {
    if file_name.starts_with("download-") || file_name.ends_with(".part") {
        return None;
    }
    let signed = file_name.strip_suffix(".sig").unwrap_or(file_name);
    let stem = PACKAGE_SUFFIXES
        .iter()
        .find_map(|suffix| signed.strip_suffix(suffix))?;

    let mut parts = stem.rsplitn(4, '-');
    let arch = parts.next()?;
    let pkgrel = parts.next()?;
    let full_version = parts.next()?;
    let name = parts.next()?;

    let (epoch, pkgver) = match full_version.split_once(':') {
        Some((epoch, pkgver)) if is_digits(epoch) => (epoch.parse().ok()?, pkgver),
        Some(_) => return None,
        None => (0, full_version),
    };

    let name_ok = !name.is_empty() && !name.starts_with(['-', '.']);
    let pkgver_ok = !pkgver.is_empty() && !pkgver.contains(':');
    let pkgrel_ok = pkgrel.starts_with(|c: char| c.is_ascii_digit())
        && pkgrel.chars().all(|c| c.is_ascii_digit() || c == '.');
    let arch_ok = !arch.is_empty() && arch.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !(name_ok && pkgver_ok && pkgrel_ok && arch_ok) {
        return None;
    }

    Some(PkgFile {
        name: name.to_string(),
        version: PkgVersion {
            epoch,
            pkgver: pkgver.to_string(),
            pkgrel: pkgrel.to_string(),
        },
        arch: arch.to_string(),
    })
}

/// Compares two package versions as alpm's `alpm_pkg_vercmp` does: the
/// epoch first, then pkgver, then pkgrel, the last two by alpm's `rpmvercmp`
/// segment rules.
pub fn vercmp(a: &PkgVersion, b: &PkgVersion) -> Ordering {
    a.epoch
        .cmp(&b.epoch)
        .then_with(|| rpmvercmp(&a.pkgver, &b.pkgver))
        .then_with(|| rpmvercmp(&a.pkgrel, &b.pkgrel))
}

/// Compares two version strings segment by segment, as alpm's `rpmvercmp`.
///
/// Runs of ASCII letters or digits are the segments; anything else
/// separates them. Digit runs compare as numbers, letter runs as strings,
/// and a digit run is newer than a letter run. A longer separator wins.
/// When one side runs out, a remaining letter segment is older
/// (`1.0rc1 < 1.0`) and anything else is newer (`1.0 < 1.0.1`).
fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);

    while i < a.len() && j < b.len() {
        let (sep_a, sep_b) = (i, j);
        while i < a.len() && !a[i].is_ascii_alphanumeric() {
            i += 1;
        }
        while j < b.len() && !b[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if i == a.len() || j == b.len() {
            break;
        }
        if i - sep_a != j - sep_b {
            return (i - sep_a).cmp(&(j - sep_b));
        }

        let numeric = a[i].is_ascii_digit();
        let same_kind = |c: &u8| {
            if numeric {
                c.is_ascii_digit()
            } else {
                c.is_ascii_alphabetic()
            }
        };
        let end_a = i + a[i..].iter().take_while(|c| same_kind(c)).count();
        let end_b = j + b[j..].iter().take_while(|c| same_kind(c)).count();
        if end_b == j {
            return if numeric {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }

        let (mut seg_a, mut seg_b) = (&a[i..end_a], &b[j..end_b]);
        if numeric {
            seg_a = trim_leading_zeros(seg_a);
            seg_b = trim_leading_zeros(seg_b);
            let by_length = seg_a.len().cmp(&seg_b.len());
            if by_length != Ordering::Equal {
                return by_length;
            }
        }
        let by_value = seg_a.cmp(seg_b);
        if by_value != Ordering::Equal {
            return by_value;
        }
        (i, j) = (end_a, end_b);
    }

    let (rest_a, rest_b) = (a.get(i), b.get(j));
    match (rest_a, rest_b) {
        (None, None) => Ordering::Equal,
        (None, Some(c)) if !c.is_ascii_alphabetic() => Ordering::Less,
        (Some(c), _) if c.is_ascii_alphabetic() => Ordering::Less,
        _ => Ordering::Greater,
    }
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let zeros = digits.iter().take_while(|&&c| c == b'0').count();
    &digits[zeros..]
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit())
}

/// Why a package cache listing could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingError {
    /// A line is not a file name, one tab and a field; holds that line.
    NotTwoFields(String),
    /// A line's block count is not a whole number; holds that line.
    BadBlockCount(String),
}

impl fmt::Display for ListingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotTwoFields(line) => {
                write!(f, "cache listing line is not a name and a size: {line}")
            }
            Self::BadBlockCount(line) => {
                write!(f, "cache listing line has an unreadable size: {line}")
            }
        }
    }
}

impl std::error::Error for ListingError {}

/// Parses a package cache listing, one `<file name>\t<512-byte blocks>` line
/// per file, into `(file name, blocks)` pairs in listing order.
///
/// Blank lines are skipped, so a trailing newline is fine. Any other line
/// that is not a non-empty name, exactly one tab and a decimal number fails
/// the whole listing, so a size is never guessed from a line half read.
pub fn listing(stdout: &str) -> Result<Vec<(String, u64)>, ListingError> {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (name, blocks) = match line.split_once('\t') {
                Some((name, blocks)) if !name.is_empty() && !blocks.contains('\t') => {
                    (name, blocks)
                }
                _ => return Err(ListingError::NotTwoFields(line.to_string())),
            };
            if !is_digits(blocks) {
                return Err(ListingError::BadBlockCount(line.to_string()));
            }
            let blocks = blocks
                .parse()
                .map_err(|_| ListingError::BadBlockCount(line.to_string()))?;
            Ok((name.to_string(), blocks))
        })
        .collect()
}

/// The bytes a trim to the newest version of each package would reclaim
/// from the listed cache files, as `(file name, 512-byte blocks)`.
///
/// Files are grouped by package name and architecture. In each group every
/// file whose version is older than the newest is counted, `.sig` files
/// included; files of the newest version are kept. A name that
/// [`package_file`] cannot read is kept, never counted. Sums saturate.
pub fn reclaimable(files: &[(String, u64)]) -> u64 {
    let mut groups: BTreeMap<(String, String), Vec<(PkgVersion, u64)>> = BTreeMap::new();
    for (file_name, blocks) in files {
        if let Some(file) = package_file(file_name) {
            groups
                .entry((file.name, file.arch))
                .or_default()
                .push((file.version, *blocks));
        }
    }

    groups
        .values()
        .filter_map(|versions| {
            let newest = versions
                .iter()
                .map(|(version, _)| version)
                .max_by(|a, b| vercmp(a, b))?;
            Some(
                versions
                    .iter()
                    .filter(|(version, _)| vercmp(version, newest) == Ordering::Less)
                    .fold(0u64, |sum, (_, blocks)| {
                        sum.saturating_add(blocks.saturating_mul(512))
                    }),
            )
        })
        .fold(0, u64::saturating_add)
}

/// One package's block of `pacman -Qi` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageInfo {
    /// The package name: the block's `Name` field.
    pub name: String,
    /// The installed version, such as `1.2.3-1`: the block's `Version` field.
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
    /// A block without a `Name` or a `Version` field.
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

/// The label pacman gives the package name, in English.
const NAME: &str = "Name";

/// The label pacman gives the installed version, in English.
const VERSION: &str = "Version";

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
/// Fields are read by their English labels, never by position: pacman 7.1
/// prints `Installed From` before `Name`, and the probe runs under the C
/// locale so the labels are never translated (D222). The size is read with
/// [`parse_installed_size`]; a block without `Installed Size`, or whose value
/// does not parse, has no size rather than failing, so the package is still
/// listed. A field line without `:`, or a block without a `Name` or a
/// `Version`, such as one whose labels were translated, is an error. Empty
/// output gives no packages.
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
    let field = |wanted: &str| {
        fields
            .iter()
            .find(|(label, _)| *label == wanted)
            .map(|(_, value)| *value)
    };
    let (Some(name), Some(version)) = (field(NAME), field(VERSION)) else {
        return Err(ParseError {
            line,
            reason: ParseReason::MissingNameOrVersion,
        });
    };
    let installed_bytes = field(INSTALLED_SIZE).and_then(parse_installed_size);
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

    const LISTING: &str = include_str!("fixtures/pacman-pkg-listing.txt");
    const LISTING_MALFORMED: &str = include_str!("fixtures/pacman-pkg-listing-malformed.txt");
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

    fn version(epoch: u64, pkgver: &str, pkgrel: &str) -> PkgVersion {
        PkgVersion {
            epoch,
            pkgver: pkgver.to_string(),
            pkgrel: pkgrel.to_string(),
        }
    }

    fn pkg(name: &str, version: PkgVersion, arch: &str) -> PkgFile {
        PkgFile {
            name: name.to_string(),
            version,
            arch: arch.to_string(),
        }
    }

    /// Reads `[epoch:]pkgver-pkgrel` for the vercmp table.
    fn v(text: &str) -> PkgVersion {
        let (full, pkgrel) = text.rsplit_once('-').expect("pkgrel");
        match full.split_once(':') {
            Some((epoch, pkgver)) => version(epoch.parse().expect("epoch"), pkgver, pkgrel),
            None => version(0, full, pkgrel),
        }
    }

    fn files(list: &[(&str, u64)]) -> Vec<(String, u64)> {
        list.iter().map(|(n, b)| (n.to_string(), *b)).collect()
    }

    #[test]
    fn package_file_reads_name_version_and_arch() {
        let cases = [
            (
                "linux-6.10.1.arch1-1-x86_64.pkg.tar.zst",
                pkg("linux", version(0, "6.10.1.arch1", "1"), "x86_64"),
            ),
            (
                "lib32-gcc-libs-14.1.1-1-x86_64.pkg.tar.zst",
                pkg("lib32-gcc-libs", version(0, "14.1.1", "1"), "x86_64"),
            ),
            (
                "foo-1:2.0-1-any.pkg.tar.zst",
                pkg("foo", version(1, "2.0", "1"), "any"),
            ),
            (
                "foo-2.0-1.1-x86_64.pkg.tar.zst",
                pkg("foo", version(0, "2.0", "1.1"), "x86_64"),
            ),
            (
                "python-bar-0.3-2-any.pkg.tar.zst",
                pkg("python-bar", version(0, "0.3", "2"), "any"),
            ),
            (
                "foo-2.0-1-x86_64.pkg.tar.xz",
                pkg("foo", version(0, "2.0", "1"), "x86_64"),
            ),
            (
                "foo-2.0-1-x86_64.pkg.tar.gz",
                pkg("foo", version(0, "2.0", "1"), "x86_64"),
            ),
            (
                "foo-2.0-1-x86_64.pkg.tar",
                pkg("foo", version(0, "2.0", "1"), "x86_64"),
            ),
            (
                "foo-2.0-1-x86_64.pkg.tar.zst.sig",
                pkg("foo", version(0, "2.0", "1"), "x86_64"),
            ),
            (
                "gtk+-1:3.24.43-1-x86_64.pkg.tar.zst.sig",
                pkg("gtk+", version(1, "3.24.43", "1"), "x86_64"),
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(package_file(case), Some(expected), "{case:?}");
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
    fn translated_labels_are_an_error_not_a_guess() {
        assert_eq!(
            package_info(QI_LOCALISED),
            Err(ParseError {
                line: 1,
                reason: ParseReason::MissingNameOrVersion
            })
        );
    }

    #[test]
    fn name_and_version_are_read_by_label_not_position() {
        let qi = "Installed From : cachyos-v3\nDescription : x\nVersion : 1-1\nName : a\n";
        assert_eq!(package_info(qi), Ok(vec![info("a", "1-1", None)]));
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
    fn package_file_rejects_partial_temporary_and_unrecognised_names() {
        let cases = [
            "foo-2.0-1-x86_64.pkg.tar.zst.part",
            "foo-2.0-1-x86_64.pkg.tar.zst.sig.part",
            "download-xyz",
            "download-AbC123",
            "garbage",
            "",
            ".pkg.tar.zst",
            "foo.pkg.tar.zst",
            "foo-2.0-x86_64.pkg.tar.zst",
            "-2.0-1-x86_64.pkg.tar.zst",
            "foo-2.0-1-x86_64.tar.zst",
            "foo-2.0-1-x86_64.pkg.tar.rar",
            "foo-2.0-1-.pkg.tar.zst",
            "foo-2.0-x-x86_64.pkg.tar.zst",
            "foo-x:2.0-1-x86_64.pkg.tar.zst",
            "foo-:2.0-1-x86_64.pkg.tar.zst",
            "foo-1:-1-x86_64.pkg.tar.zst",
            "foo-2.0-1-x86_64.pkg.tar.zst.bak",
        ];
        for case in cases {
            assert_eq!(package_file(case), None, "{case:?}");
        }
    }

    #[test]
    fn vercmp_orders_versions_as_alpm_does() {
        let cases = [
            ("1.9-1", "1.10-1", Ordering::Less),
            ("1.10-1", "1.9-1", Ordering::Greater),
            ("20.9.0-1", "20.11.1-1", Ordering::Less),
            ("1.0-1", "1.0.1-1", Ordering::Less),
            ("1:0.1-1", "2.0-1", Ordering::Greater),
            ("2.0-1", "1:0.1-1", Ordering::Less),
            ("2.0-1", "2.0-2", Ordering::Less),
            ("2.0-1.1", "2.0-1", Ordering::Greater),
            ("2.0-10", "2.0-9", Ordering::Greater),
            ("1.0a-1", "1.0.1-1", Ordering::Less),
            ("1.0-1", "1.0rc1-1", Ordering::Greater),
            ("1.0rc1-1", "1.0-1", Ordering::Less),
            ("1.0alpha-1", "1.0beta-1", Ordering::Less),
            ("1.0.a-1", "1.0.1-1", Ordering::Less),
            ("1.01-1", "1.1-1", Ordering::Equal),
            ("1.0-1", "1.0-1", Ordering::Equal),
            ("1:2.3.4-5", "1:2.3.4-5", Ordering::Equal),
        ];
        for case in cases {
            let (a, b, expected) = case;
            assert_eq!(vercmp(&v(a), &v(b)), expected, "{case:?}");
        }
    }

    #[test]
    fn listing_reads_the_fixture_in_order() {
        assert_eq!(
            listing(LISTING),
            Ok(files(&[
                ("nodejs-lts-iron-20.10.0-1-x86_64.pkg.tar.zst", 61208),
                ("zstd-1.5.6-1-x86_64.pkg.tar.zst", 1104),
                ("nodejs-lts-iron-20.9.0-1-x86_64.pkg.tar.zst", 61000),
                ("nodejs-lts-iron-20.11.1-1-x86_64.pkg.tar.zst", 61432),
            ]))
        );
    }

    #[test]
    fn listing_skips_blank_lines_and_a_trailing_newline() {
        let expected = files(&[("a-1-1-any.pkg.tar.zst", 8), ("b-1-1-any.pkg.tar", 0)]);
        let cases = [
            "a-1-1-any.pkg.tar.zst\t8\nb-1-1-any.pkg.tar\t0",
            "a-1-1-any.pkg.tar.zst\t8\nb-1-1-any.pkg.tar\t0\n",
            "\na-1-1-any.pkg.tar.zst\t8\n\n  \nb-1-1-any.pkg.tar\t0\n\n",
        ];
        for case in cases {
            assert_eq!(listing(case), Ok(expected.clone()), "{case:?}");
        }
        for case in ["", "\n", " \n\t\n"] {
            assert_eq!(listing(case), Ok(Vec::new()), "{case:?}");
        }
    }

    #[test]
    fn listing_rejects_a_malformed_line() {
        assert_eq!(
            listing(LISTING_MALFORMED),
            Err(ListingError::NotTwoFields(
                "zstd-1.5.6-1-x86_64.pkg.tar.zst 1104".to_string()
            ))
        );
        let after_a_good_line = |line: &str| format!("b-1-1-any.pkg.tar.zst\t4\n{line}\n");
        let not_two_fields = [
            "a-1-1-any.pkg.tar.zst 8",
            "a-1-1-any.pkg.tar.zst",
            "a-1-1-any.pkg.tar.zst\t8\t9",
            "\t8",
        ];
        for line in not_two_fields {
            assert_eq!(
                listing(&after_a_good_line(line)),
                Err(ListingError::NotTwoFields(line.to_string())),
                "{line:?}"
            );
        }
        let bad_block_count = [
            "a-1-1-any.pkg.tar.zst\t8K",
            "a-1-1-any.pkg.tar.zst\t",
            "a-1-1-any.pkg.tar.zst\t-8",
            "a-1-1-any.pkg.tar.zst\t+8",
            "a-1-1-any.pkg.tar.zst\t 8",
            "a-1-1-any.pkg.tar.zst\t99999999999999999999",
        ];
        for line in bad_block_count {
            assert_eq!(
                listing(&after_a_good_line(line)),
                Err(ListingError::BadBlockCount(line.to_string())),
                "{line:?}"
            );
        }
    }

    #[test]
    fn reclaimable_of_the_fixture_is_the_two_older_versions() {
        let parsed = listing(LISTING).expect("fixture parses");
        assert_eq!(reclaimable(&parsed), (61000 + 61208) * 512);
    }

    #[test]
    fn reclaimable_counts_only_files_older_than_the_newest() {
        let cases = [
            (
                files(&[
                    ("a-1.0-1-any.pkg.tar.zst", 10),
                    ("b-1.0-1-any.pkg.tar.zst", 20),
                ]),
                0,
            ),
            (files(&[("a-1.0-1-any.pkg.tar.zst", 10)]), 0),
            (Vec::new(), 0),
            (
                files(&[
                    ("garbage", 1000),
                    ("a-1.0-1-any.pkg.tar.zst.part", 1000),
                    ("download-xyz", 1000),
                    ("a-1.0-1-any.pkg.tar.zst", 10),
                ]),
                0,
            ),
            (
                files(&[
                    ("a-1.0-1-any.pkg.tar.zst", 10),
                    ("a-1.0-1-any.pkg.tar.zst.sig", 1),
                    ("a-1.1-1-any.pkg.tar.zst", 12),
                    ("a-1.1-1-any.pkg.tar.zst.sig", 1),
                ]),
                11 * 512,
            ),
            (
                files(&[
                    ("a-1.0-1-x86_64.pkg.tar.zst", 10),
                    ("a-1.1-1-i686.pkg.tar.zst", 12),
                ]),
                0,
            ),
            (
                files(&[
                    ("a-1.0-1-x86_64.pkg.tar.zst", 10),
                    ("a-1.1-1-i686.pkg.tar.zst", 12),
                    ("a-0.9-1-i686.pkg.tar.zst", 7),
                ]),
                7 * 512,
            ),
            (
                files(&[
                    ("a-1:0.1-1-any.pkg.tar.zst", 10),
                    ("a-2.0-1-any.pkg.tar.zst", 12),
                    ("a-2.0-2-any.pkg.tar.zst", 14),
                ]),
                (12 + 14) * 512,
            ),
            (
                files(&[
                    ("a-1.0-1-any.pkg.tar.zst", u64::MAX),
                    ("a-1.0-1-any.pkg.tar.zst.sig", u64::MAX),
                    ("a-2.0-1-any.pkg.tar.zst", 1),
                ]),
                u64::MAX,
            ),
        ];
        for case in cases {
            let (list, expected) = &case;
            assert_eq!(reclaimable(list), *expected, "{case:?}");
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
