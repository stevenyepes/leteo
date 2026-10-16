//! The parser for `flatpak list --runtime --columns=application,branch,size`:
//! the runtimes of one Flatpak installation, with their installed sizes.
//!
//! The flatpak-user and flatpak-system detectors
//! ([user](crate::detectors::flatpak_user::DETECTOR),
//! [system](crate::detectors::flatpak_system::DETECTOR)) probe it with
//! `--user` and `--system`. flatpak prints its table tab-separated when stdout
//! is not a terminal, and writes sizes with GLib's `g_format_size` (D221).

use std::fmt;

/// One row of `flatpak list --runtime --columns=application,branch,size`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    /// The runtime's id, such as `org.gnome.Platform`.
    pub application: String,
    /// Its branch, such as `46`.
    pub branch: String,
    /// Its installed size in bytes, when the Size column parses.
    pub size_bytes: Option<u64>,
}

/// A row that does not split into exactly 3 tab-separated fields, e.g.
/// `flatpak list line 2: expected 3 fields, found 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The 1-based line of the output.
    pub line: usize,
    /// How many fields the row has.
    pub found: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "flatpak list line {}: expected 3 fields, found {}",
            self.line, self.found
        )
    }
}

impl std::error::Error for ParseError {}

/// The rows of `flatpak list --runtime --columns=application,branch,size`, in
/// output order.
///
/// Blank lines are skipped, so empty output gives no runtimes. A row without
/// exactly 3 tab-separated fields is an error. A Size that [`parse_size`]
/// does not read is no size, not an error.
pub fn parse_runtimes(stdout: &str) -> Result<Vec<Runtime>, ParseError> {
    let mut runtimes = Vec::new();
    for (index, line) in stdout.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [application, branch, size] = fields[..] else {
            return Err(ParseError {
                line: index + 1,
                found: fields.len(),
            });
        };
        runtimes.push(Runtime {
            application: application.trim().to_string(),
            branch: branch.trim().to_string(),
            size_bytes: parse_size(size),
        });
    }
    Ok(runtimes)
}

/// The decimal units GLib's `g_format_size` writes, and their power of 1000.
const UNITS: [(&str, u32); 7] = [
    ("byte", 0),
    ("bytes", 0),
    ("kB", 1),
    ("MB", 2),
    ("GB", 3),
    ("TB", 4),
    ("PB", 5),
];

/// The bytes in one size as GLib's `g_format_size` writes it, such as
/// `1.1 GB`, `17.0 kB` or `512 bytes`.
///
/// The value is `digits[.digits]`, with `,` accepted as the decimal separator
/// as a non-English locale writes it, then one space or U+00A0 (newer GLib
/// writes a no-break space), then a decimal unit from `bytes` to `PB`,
/// matched case-sensitively. It is computed in integers and truncated to whole
/// bytes; GLib rounds to one decimal, so the result is only as close as that.
/// Anything else, or a value too large for a `u64`, is `None`.
pub fn parse_size(s: &str) -> Option<u64> {
    let (mantissa, unit) = s.trim().split_once([' ', '\u{a0}'])?;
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
    let bytes = digits.checked_mul(1000u128.pow(power))? / scale;
    u64::try_from(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = include_str!("fixtures/flatpak-list-user-runtimes.txt");
    const SYSTEM: &str = include_str!("fixtures/flatpak-list-system-runtimes.txt");

    fn runtime(application: &str, branch: &str, size_bytes: Option<u64>) -> Runtime {
        Runtime {
            application: application.to_string(),
            branch: branch.to_string(),
            size_bytes,
        }
    }

    #[test]
    fn the_user_fixture_gives_three_runtimes_with_their_sizes() {
        assert_eq!(
            parse_runtimes(USER),
            Ok(vec![
                runtime("org.gnome.Platform", "46", Some(1_100_000_000)),
                runtime("org.freedesktop.Platform", "23.08", Some(520_300_000)),
                runtime(
                    "org.freedesktop.Platform.GL.default",
                    "23.08",
                    Some(140_700_000)
                ),
            ])
        );
    }

    #[test]
    fn the_system_fixture_gives_three_runtimes_with_their_sizes() {
        assert_eq!(
            parse_runtimes(SYSTEM),
            Ok(vec![
                runtime("org.kde.Platform", "6.7", Some(1_200_000_000)),
                runtime("org.freedesktop.Platform.Locale", "23.08", Some(17_000)),
                runtime(
                    "org.freedesktop.Platform.openh264",
                    "2.2.0",
                    Some(1_900_000)
                ),
            ])
        );
    }

    #[test]
    fn empty_output_has_no_runtimes() {
        for stdout in ["", "\n", "  \n\t\n"] {
            assert_eq!(parse_runtimes(stdout), Ok(vec![]), "{stdout:?}");
        }
    }

    #[test]
    fn blank_lines_are_skipped() {
        assert_eq!(
            parse_runtimes("\na\t1\t2 kB\n\n"),
            Ok(vec![runtime("a", "1", Some(2000))])
        );
    }

    #[test]
    fn a_size_that_does_not_parse_is_no_size() {
        assert_eq!(
            parse_runtimes("a\t1\t?\n"),
            Ok(vec![runtime("a", "1", None)])
        );
    }

    #[test]
    fn a_row_without_three_fields_is_an_error() {
        for (stdout, found) in [("a\t1\n", 2), ("a\n", 1), ("a\t1\t2 kB\textra\n", 4)] {
            assert_eq!(
                parse_runtimes(&format!("x\t1\t1 kB\n{stdout}")),
                Err(ParseError { line: 2, found }),
                "{stdout:?}"
            );
        }
        assert_eq!(
            ParseError { line: 2, found: 1 }.to_string(),
            "flatpak list line 2: expected 3 fields, found 1"
        );
    }

    #[test]
    fn sizes_are_decimal_and_truncated() {
        let cases = [
            ("0 bytes", Some(0)),
            ("1 byte", Some(1)),
            ("512 bytes", Some(512)),
            ("17.0 kB", Some(17_000)),
            ("17.0\u{a0}kB", Some(17_000)),
            ("1,1\u{a0}GB", Some(1_100_000_000)),
            ("520.3 MB", Some(520_300_000)),
            ("2.5 TB", Some(2_500_000_000_000)),
            ("1.5 PB", Some(1_500_000_000_000_000)),
            ("0.3333 kB", Some(333)),
            (" 1.0 kB ", Some(1000)),
        ];
        for (size, expected) in cases {
            assert_eq!(parse_size(size), expected, "{size:?}");
        }
    }

    #[test]
    fn other_sizes_do_not_parse() {
        for size in [
            "", "1.1", "GB", "1.1GB", "1.1 gb", "1.1 GiB", "1.1  GB", "1. GB", ".5 GB", "-1 kB",
            "1.1.1 GB", "1.0 EB", "99999 PB",
        ] {
            assert_eq!(parse_size(size), None, "{size:?}");
        }
    }
}
