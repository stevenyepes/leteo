//! The parser for what `journalctl --disk-usage` prints, and the classifier
//! for its stderr.
//!
//! The journal [detector](crate::detectors::journal::DETECTOR) probes
//! `/usr/bin/journalctl --disk-usage`, which prints one sentence:
//! `Archived and active journals take up 3.9G in the file system.` on current
//! systemd, `Journals take up 3.9G on disk.` on older ones. The size is
//! systemd's `format_bytes`: IEC units (`B`, `K`, `M`, `G`, `T`, `P`, `E`,
//! each 1024 times the last) with at most one decimal digit.

use std::fmt;

/// `journalctl --disk-usage` output that could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// No `take up ` followed by a size.
    MissingSize,
    /// A size that is not a number, at most one decimal digit and a unit.
    InvalidSize {
        /// The size as printed.
        value: String,
    },
    /// A size too large for a `u64` byte count.
    Overflow {
        /// The size as printed.
        value: String,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSize => write!(f, "journalctl --disk-usage printed no size"),
            Self::InvalidSize { value } => {
                write!(f, "journalctl --disk-usage: invalid size {value:?}")
            }
            Self::Overflow { value } => {
                write!(f, "journalctl --disk-usage: size {value:?} is too large")
            }
        }
    }
}

impl std::error::Error for ParseError {}

/// The bytes the journals take up, read from the token after `take up `.
pub fn parse_disk_usage(stdout: &str) -> Result<u64, ParseError> {
    let (_, rest) = stdout
        .split_once("take up ")
        .ok_or(ParseError::MissingSize)?;
    let value = rest
        .split_whitespace()
        .next()
        .ok_or(ParseError::MissingSize)?;
    parse_size(value)
}

/// One `format_bytes` size, such as `3.9G` or `512B`, in bytes. Computed in
/// integers as `(whole * 10 + tenth) * factor / 10`.
fn parse_size(value: &str) -> Result<u64, ParseError> {
    let invalid = || ParseError::InvalidSize {
        value: value.to_string(),
    };
    let overflow = || ParseError::Overflow {
        value: value.to_string(),
    };
    let split = value.len().checked_sub(1).ok_or_else(invalid)?;
    let (number, unit) = value.split_at_checked(split).ok_or_else(invalid)?;
    let power = match unit {
        "B" => 0,
        "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        "P" => 5,
        "E" => 6,
        _ => return Err(invalid()),
    };
    let (whole, tenth) = match number.split_once('.') {
        Some((whole, tenth)) if tenth.len() == 1 => (whole, tenth),
        Some(_) => return Err(invalid()),
        None => (number, "0"),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(tenth) {
        return Err(invalid());
    }
    let whole: u64 = whole.parse().map_err(|_| overflow())?;
    let tenth: u64 = tenth.parse().map_err(|_| invalid())?;
    let factor = 1024u64.checked_pow(power).ok_or_else(overflow)?;
    whole
        .checked_mul(10)
        .and_then(|n| n.checked_add(tenth))
        .and_then(|n| n.checked_mul(factor))
        .map(|n| n / 10)
        .ok_or_else(overflow)
}

/// Whether a `journalctl` or `coredumpctl` stderr says the user may not read
/// the journal files: `… insufficient permissions.` or `Permission denied`.
pub fn is_permission_denied(stderr: &str) -> bool {
    stderr.contains("insufficient permissions") || stderr.contains("Permission denied")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shapes journalctl prints; not captured verbatim.
    const DISK_USAGE: &str = include_str!("fixtures/journalctl-disk-usage.txt");
    const DISK_USAGE_LEGACY: &str = include_str!("fixtures/journalctl-disk-usage-legacy.txt");
    const PERMISSION_DENIED: &str = include_str!("fixtures/journalctl-permission-denied.txt");

    #[test]
    fn the_current_wording_parses_with_iec_units() {
        assert_eq!(
            parse_disk_usage(DISK_USAGE),
            Ok(39 * 1024 * 1024 * 1024 / 10)
        );
    }

    #[test]
    fn the_legacy_wording_parses() {
        assert_eq!(parse_disk_usage(DISK_USAGE_LEGACY), Ok(120 * 1024 * 1024));
    }

    #[test]
    fn bytes_and_whole_units_parse() {
        assert_eq!(parse_disk_usage("Journals take up 512B on disk."), Ok(512));
        assert_eq!(parse_disk_usage("Journals take up 8K on disk."), Ok(8192));
        assert_eq!(
            parse_disk_usage("Journals take up 1.5E on disk."),
            Ok(3 * (1u64 << 59))
        );
    }

    #[test]
    fn garbage_is_an_error() {
        assert_eq!(
            parse_disk_usage("No journal files were found."),
            Err(ParseError::MissingSize)
        );
        assert_eq!(
            parse_disk_usage("Journals take up "),
            Err(ParseError::MissingSize)
        );
        for value in [
            "3.9g", "3.9", "G", ".5G", "3.G", "3.95G", "-1G", "3,9G", "3.9Q",
        ] {
            assert_eq!(
                parse_disk_usage(&format!("Journals take up {value} on disk.")),
                Err(ParseError::InvalidSize {
                    value: value.to_string()
                }),
                "{value}"
            );
        }
    }

    #[test]
    fn a_size_past_u64_is_an_overflow() {
        for value in ["16.0E", "99999999999999999999B"] {
            assert_eq!(
                parse_disk_usage(&format!("Journals take up {value} on disk.")),
                Err(ParseError::Overflow {
                    value: value.to_string()
                }),
                "{value}"
            );
        }
    }

    #[test]
    fn the_denied_fixture_is_a_permission_denial() {
        assert!(is_permission_denied(PERMISSION_DENIED));
        assert!(is_permission_denied(
            "Failed to open /var/log/journal: Permission denied"
        ));
        assert!(!is_permission_denied("Failed to get journal disk usage"));
    }
}
