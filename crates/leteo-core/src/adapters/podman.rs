//! The parser for what `podman system df` prints.
//!
//! The podman [detector](crate::detectors::podman::DETECTOR) probes
//! `/usr/bin/podman system df --format '{{.Type}}\t{{.Total}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}'`.
//! Podman prints the same rows as `docker system df`, with the same go-units
//! sizes, so the rows, their Types and the size parser are docker's
//! ([`DfRow`], [`DfKind`](crate::adapters::docker::DfKind),
//! [`parse_size`](crate::adapters::docker::parse_size));
//! only the place an error names differs.

use std::fmt;

use crate::adapters::docker::{parse_rows, DfRow, ParseReason};

/// `podman system df` output that could not be parsed, e.g.
/// `podman system df line 2: invalid size "1.2gb"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The 1-based line of `podman system df`'s output.
    pub line: usize,
    /// What was wrong.
    pub reason: ParseReason,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "podman system df line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for ParseError {}

/// The rows of `podman system df` output in the tab-separated format above,
/// read by docker's rules: blank lines and unknown Types are skipped; a row
/// without exactly 5 fields, a count or size that does not parse, or a Type
/// seen twice is an error.
pub fn parse_system_df(stdout: &str) -> Result<Vec<DfRow>, ParseError> {
    parse_rows(stdout).map_err(|(line, reason)| ParseError { line, reason })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::docker::DfKind;

    // Hand-written in the shape podman prints for the format above, like the
    // docker fixtures; not captured from a real podman.
    const SYSTEM_DF: &str = include_str!("fixtures/podman-system-df.txt");
    const SYSTEM_DF_EMPTY: &str = include_str!("fixtures/podman-system-df-empty.txt");

    fn row(kind: DfKind, total: u64, active: u64, size: u64, reclaimable: u64) -> DfRow {
        DfRow {
            kind,
            total_count: total,
            active,
            size_bytes: size,
            reclaimable_bytes: reclaimable,
        }
    }

    #[test]
    fn every_fixture_row_parses_with_dockers_units() {
        assert_eq!(
            parse_system_df(SYSTEM_DF),
            Ok(vec![
                row(DfKind::Images, 12, 3, 5_123_000_000, 3_900_000_000),
                row(DfKind::Containers, 4, 1, 120_500_000, 80_000_000),
                row(DfKind::LocalVolumes, 2, 1, 1_200_000_000, 600_000_000),
            ])
        );
    }

    #[test]
    fn an_empty_store_gives_three_zero_rows() {
        assert_eq!(
            parse_system_df(SYSTEM_DF_EMPTY),
            Ok(vec![
                row(DfKind::Images, 0, 0, 0, 0),
                row(DfKind::Containers, 0, 0, 0, 0),
                row(DfKind::LocalVolumes, 0, 0, 0, 0),
            ])
        );
    }

    #[test]
    fn a_malformed_line_is_an_error_naming_podman() {
        let err = parse_system_df("Images\t1\t0\t1B\t1B\nContainers\t1\t0\t1.2gb\t0B\n");
        assert_eq!(
            err,
            Err(ParseError {
                line: 2,
                reason: ParseReason::InvalidSize {
                    value: "1.2gb".to_string()
                }
            })
        );
        assert_eq!(
            err.map_err(|e| e.to_string()),
            Err("podman system df line 2: invalid size \"1.2gb\"".to_string())
        );
        assert_eq!(
            parse_system_df("Images\t12\t3\n").map_err(|e| e.to_string()),
            Err("podman system df line 1: expected 5 fields, found 3".to_string())
        );
    }

    #[test]
    fn an_unknown_type_is_skipped() {
        let text = "Images\t1\t0\t1B\t1B\nPods\t9\t9\tnot a size\t?\n";
        assert_eq!(
            parse_system_df(text),
            Ok(vec![row(DfKind::Images, 1, 0, 1, 1)])
        );
    }
}
