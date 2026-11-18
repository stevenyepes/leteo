//! The parsers for what the `docker` CLI prints: the rows of
//! `docker system df`, the human sizes in them, and the stderr of a command
//! that failed.
//!
//! The docker [detector](crate::detectors::docker::DETECTOR) probes
//! `/usr/bin/docker --host unix:///var/run/docker.sock system df --format '{{.Type}}\t{{.TotalCount}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}'`.
//! Its `read` gives the stdout of a run that succeeded to [`parse_system_df`],
//! and the stderr of a run that failed to [`classify_failure`] (D103, D107).

use std::fmt;

/// One row of `docker system df --format '{{.Type}}\t{{.TotalCount}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}'`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DfRow {
    /// The Type column.
    pub kind: DfKind,
    /// How many objects of this Type exist.
    pub total_count: u64,
    /// How many of them are in use.
    pub active: u64,
    /// The space they take, in bytes.
    pub size_bytes: u64,
    /// The space docker says a prune would free, in bytes.
    pub reclaimable_bytes: u64,
}

/// The Type of a `docker system df` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DfKind {
    /// `Images`.
    Images,
    /// `Containers`.
    Containers,
    /// `Local Volumes`.
    LocalVolumes,
    /// `Build Cache`.
    BuildCache,
}

impl DfKind {
    /// The kind whose Type column reads exactly `name`, if any.
    fn from_type(name: &str) -> Option<Self> {
        match name {
            "Images" => Some(Self::Images),
            "Containers" => Some(Self::Containers),
            "Local Volumes" => Some(Self::LocalVolumes),
            "Build Cache" => Some(Self::BuildCache),
            _ => None,
        }
    }
}

/// Why a line or a size failed to parse, without saying where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseReason {
    /// A row that does not split into exactly 5 tab-separated fields.
    FieldCount {
        /// How many fields the row has.
        found: usize,
    },
    /// A TotalCount or Active field that is not a decimal `u64`.
    InvalidCount {
        /// The field as docker wrote it.
        value: String,
    },
    /// A size that is not `digits[.digits]` followed by `B`, `kB`, `MB`,
    /// `GB`, `TB` or `PB`, with at most one well-formed ` (NN%)` suffix.
    InvalidSize {
        /// The field as docker wrote it.
        value: String,
    },
    /// A size too large for a `u64` count of bytes.
    SizeOverflow {
        /// The field as docker wrote it.
        value: String,
    },
    /// A Type that already had a row.
    DuplicateType {
        /// The Type column, as written.
        kind: String,
    },
}

impl ParseReason {
    /// Places this reason at 1-based `line` of `docker system df`'s output.
    fn at(self, line: usize) -> ParseError {
        ParseError {
            line: Some(line),
            reason: self,
        }
    }
}

/// `docker` output that could not be parsed, e.g.
/// `docker system df line 2: invalid size "1.2gb"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The 1-based line of `docker system df`'s output, or `None` for a size
    /// given to [`parse_size`] on its own.
    pub line: Option<usize>,
    /// What was wrong.
    pub reason: ParseReason,
}

impl fmt::Display for ParseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FieldCount { found } => write!(f, "expected 5 fields, found {found}"),
            Self::InvalidCount { value } => write!(f, "invalid count {value:?}"),
            Self::InvalidSize { value } => write!(f, "invalid size {value:?}"),
            Self::SizeOverflow { value } => write!(f, "size {value:?} is too large"),
            Self::DuplicateType { kind } => write!(f, "duplicate Type {kind:?}"),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "docker system df line {line}: {}", self.reason),
            None => write!(f, "docker: {}", self.reason),
        }
    }
}

impl std::error::Error for ParseError {}

/// What a failed `docker` command's stderr says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The user may not open the daemon's socket.
    SocketPermissionDenied,
    /// Anything else: the daemon is down, a context is wrong, a remote host
    /// is unreachable, or the wording is one Leteo does not know.
    Other,
}

/// The decimal units go-units `HumanSize` writes, and their power of 1000.
const UNITS: [(&str, u32); 6] = [
    ("B", 0),
    ("kB", 1),
    ("MB", 2),
    ("GB", 3),
    ("TB", 4),
    ("PB", 5),
];

/// The bytes in one human size written by go-units `HumanSize`, such as
/// `12.29kB` or `2.345GB (51%)`.
///
/// Units are decimal (`1kB` is 1000 bytes) and matched case-sensitively. One
/// ` (NN%)` suffix, with 1 to 3 digits, is ignored. The mantissa is
/// `digits[.digits]`, computed in integers and truncated to whole bytes. A
/// value too large for a `u64` is an error.
pub fn parse_size(s: &str) -> Result<u64, ParseError> {
    size(s).map_err(|reason| ParseError { line: None, reason })
}

/// [`parse_size`], without the place.
fn size(s: &str) -> Result<u64, ParseReason> {
    let invalid = || ParseReason::InvalidSize {
        value: s.to_string(),
    };
    let overflow = || ParseReason::SizeOverflow {
        value: s.to_string(),
    };

    let value = match s.split_once(" (") {
        Some((value, percent)) => {
            let digits = percent.strip_suffix("%)").ok_or_else(invalid)?;
            if !(1..=3).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            value
        }
        None => s,
    };

    let unit_start = value
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .ok_or_else(invalid)?;
    let (mantissa, unit) = value.split_at(unit_start);
    let power = UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|&(_, power)| power)
        .ok_or_else(invalid)?;

    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || (mantissa.contains('.') && fraction.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }

    // `whole.fraction` is `digits / 10^k`, where `digits` is both parts
    // run together and `k` is the fraction's length. The product is taken in
    // `u128` so a value that fits a `u64` only after the division, such as
    // `123.4PB`, still parses.
    let mut digits: u128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        digits = digits
            .checked_mul(10)
            .and_then(|d| d.checked_add(u128::from(b - b'0')))
            .ok_or_else(overflow)?;
    }
    let k = u32::try_from(fraction.len()).map_err(|_| overflow())?;
    let scale = 10u128.checked_pow(k).ok_or_else(overflow)?;
    let unit_bytes = 1000u128.checked_pow(power).ok_or_else(overflow)?;
    let bytes = digits.checked_mul(unit_bytes).ok_or_else(overflow)? / scale;
    u64::try_from(bytes).map_err(|_| overflow())
}

/// The rows of `docker system df` output in the tab-separated format above.
///
/// Blank lines are skipped, and so is a row whose Type Leteo does not know,
/// so a newer docker that adds one still parses. A row without exactly 5
/// fields, a count or size that does not parse, or a Type seen twice is an
/// error.
pub fn parse_system_df(stdout: &str) -> Result<Vec<DfRow>, ParseError> {
    parse_rows(stdout).map_err(|(line, reason)| reason.at(line))
}

/// [`parse_system_df`], with a failure given as its 1-based line and reason,
/// so `podman system df`, which prints the same rows, can place it in its own
/// [`ParseError`](crate::adapters::podman::ParseError).
pub(crate) fn parse_rows(stdout: &str) -> Result<Vec<DfRow>, (usize, ParseReason)> {
    let mut rows: Vec<DfRow> = Vec::new();
    for (index, line) in stdout.lines().enumerate() {
        let line_number = index + 1;
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [kind, total_count, active, size_field, reclaimable] = fields[..] else {
            return Err((
                line_number,
                ParseReason::FieldCount {
                    found: fields.len(),
                },
            ));
        };
        let Some(kind_value) = DfKind::from_type(kind) else {
            continue;
        };
        if rows.iter().any(|row| row.kind == kind_value) {
            return Err((
                line_number,
                ParseReason::DuplicateType {
                    kind: kind.to_string(),
                },
            ));
        }
        rows.push(DfRow {
            kind: kind_value,
            total_count: count(total_count).map_err(|r| (line_number, r))?,
            active: count(active).map_err(|r| (line_number, r))?,
            size_bytes: size(size_field).map_err(|r| (line_number, r))?,
            reclaimable_bytes: size(reclaimable).map_err(|r| (line_number, r))?,
        });
    }
    Ok(rows)
}

/// A TotalCount or Active field: decimal digits only.
fn count(field: &str) -> Result<u64, ParseReason> {
    let invalid = || ParseReason::InvalidCount {
        value: field.to_string(),
    };
    if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    field.parse().map_err(|_| invalid())
}

/// What a failed `docker` command's stderr says, ignoring ASCII case.
///
/// Only the socket-permission wordings are
/// [`Failure::SocketPermissionDenied`]: Docker 28+'s
/// `permission denied while trying to connect to the docker API …`, the older
/// `… to the Docker daemon socket …`, and a dial error that names
/// `docker.sock` and ends in `connect: permission denied`. A daemon that is
/// down is [`Failure::Other`].
pub fn classify_failure(stderr: &str) -> Failure {
    let stderr = stderr.to_ascii_lowercase();
    let denied = stderr.contains("permission denied while trying to connect to the docker")
        || (stderr.contains("docker.sock") && stderr.contains("connect: permission denied"));
    if denied {
        Failure::SocketPermissionDenied
    } else {
        Failure::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM_DF: &str = include_str!("fixtures/docker-system-df.txt");
    const SYSTEM_DF_EMPTY: &str = include_str!("fixtures/docker-system-df-empty.txt");
    const PERMISSION_DENIED: &str = include_str!("fixtures/docker-permission-denied.txt");
    const PERMISSION_DENIED_API: &str = include_str!("fixtures/docker-permission-denied-api.txt");
    const DAEMON_DOWN: &str = include_str!("fixtures/docker-daemon-down.txt");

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
    fn every_fixture_row_parses_to_exact_counts_and_bytes() {
        assert_eq!(
            parse_system_df(SYSTEM_DF),
            Ok(vec![
                row(DfKind::Images, 12, 3, 4_567_000_000, 2_345_000_000),
                row(DfKind::Containers, 5, 1, 350_500_000, 999),
                row(DfKind::LocalVolumes, 4, 2, 1_200_000_000, 800_000_000),
                row(DfKind::BuildCache, 87, 0, 12_290, 12_290),
            ])
        );
    }

    #[test]
    fn an_empty_daemon_gives_four_zero_rows() {
        assert_eq!(
            parse_system_df(SYSTEM_DF_EMPTY),
            Ok(vec![
                row(DfKind::Images, 0, 0, 0, 0),
                row(DfKind::Containers, 0, 0, 0, 0),
                row(DfKind::LocalVolumes, 0, 0, 0, 0),
                row(DfKind::BuildCache, 0, 0, 0, 0),
            ])
        );
    }

    #[test]
    fn sizes_are_decimal_and_truncated_to_whole_bytes() {
        let cases = [
            ("0B", 0),
            ("999B", 999),
            ("12.29kB", 12_290),
            ("350.5MB", 350_500_000),
            ("1.234GB", 1_234_000_000),
            ("2.345GB (51%)", 2_345_000_000),
            ("1TB", 1_000_000_000_000),
            ("1.5PB", 1_500_000_000_000_000),
            ("999B (0%)", 999),
            ("1.2GB (100%)", 1_200_000_000),
            ("1.2345kB", 1_234),
            ("123.4PB", 123_400_000_000_000_000),
            ("18446.744073709551615PB", u64::MAX),
            ("1.00000000000000000000B", 1),
        ];
        for (input, bytes) in cases {
            assert_eq!(parse_size(input), Ok(bytes), "{input}");
        }
    }

    #[test]
    fn malformed_sizes_are_errors() {
        for input in [
            "12KiB",
            "1.2gb",
            "abc",
            "",
            "1.2GB (51",
            "1.2GB (51%",
            "1.2GB (%)",
            "1.2GB (1000%)",
            "1.2GB (5a%)",
            "1.2GB (51%) (51%)",
            "GB",
            "12",
            ".5GB",
            "5.GB",
            "1.2.3GB",
            "-1GB",
            "1 GB",
        ] {
            assert!(
                matches!(
                    parse_size(input),
                    Err(ParseError {
                        line: None,
                        reason: ParseReason::InvalidSize { .. }
                    })
                ),
                "{input:?}"
            );
        }
    }

    #[test]
    fn a_size_too_large_for_u64_is_an_overflow_error() {
        for input in [
            "99999999PB",
            "18446.744073709551616PB",
            "99999999999999999999B",
            "1.0000000000000000000000000000000000000000B",
        ] {
            assert_eq!(
                parse_size(input),
                Err(ParseError {
                    line: None,
                    reason: ParseReason::SizeOverflow {
                        value: input.to_string()
                    }
                }),
                "{input:?}"
            );
        }
    }

    #[test]
    fn a_row_with_fewer_than_five_fields_is_an_error() {
        assert_eq!(
            parse_system_df("Images\t12\t3\t4.567GB\n"),
            Err(ParseReason::FieldCount { found: 4 }.at(1))
        );
        assert_eq!(
            parse_system_df("Images 12 3 4.567GB 2.345GB\n"),
            Err(ParseReason::FieldCount { found: 1 }.at(1))
        );
    }

    #[test]
    fn a_row_with_more_than_five_fields_is_an_error() {
        assert_eq!(
            parse_system_df("Images\t12\t3\t4.567GB\t2.345GB\textra\n"),
            Err(ParseReason::FieldCount { found: 6 }.at(1))
        );
    }

    #[test]
    fn a_duplicate_type_is_an_error_on_its_second_line() {
        let text = "Images\t1\t0\t1B\t1B\nContainers\t0\t0\t0B\t0B\nImages\t2\t0\t2B\t2B\n";
        assert_eq!(
            parse_system_df(text),
            Err(ParseReason::DuplicateType {
                kind: "Images".to_string()
            }
            .at(3))
        );
    }

    #[test]
    fn a_non_numeric_count_is_an_error() {
        assert_eq!(
            parse_system_df("Images\tmany\t3\t1B\t1B\n"),
            Err(ParseReason::InvalidCount {
                value: "many".to_string()
            }
            .at(1))
        );
        assert_eq!(
            parse_system_df("Images\t12\t-1\t1B\t1B\n"),
            Err(ParseReason::InvalidCount {
                value: "-1".to_string()
            }
            .at(1))
        );
    }

    #[test]
    fn a_bad_size_in_a_row_is_an_error_at_that_line() {
        assert_eq!(
            parse_system_df("Images\t1\t0\t1B\t1B\nContainers\t1\t0\t1.2gb\t0B\n"),
            Err(ParseReason::InvalidSize {
                value: "1.2gb".to_string()
            }
            .at(2))
        );
    }

    #[test]
    fn an_unknown_type_is_skipped() {
        let text = "Images\t1\t0\t1B\t1B\nSnapshots\t9\t9\tnot a size\t?\n";
        assert_eq!(
            parse_system_df(text),
            Ok(vec![row(DfKind::Images, 1, 0, 1, 1)])
        );
    }

    #[test]
    fn types_match_exactly() {
        assert_eq!(parse_system_df("images\t1\t0\t1B\t1B\n"), Ok(Vec::new()));
        assert_eq!(
            parse_system_df("LocalVolumes\t1\t0\t1B\t1B\n"),
            Ok(Vec::new())
        );
    }

    #[test]
    fn blank_lines_are_ignored_but_counted() {
        let text = "\nImages\t1\t0\t1B\t1B\n   \n\nBuild Cache\t2\t0\t2kB\t1kB\n\n";
        assert_eq!(
            parse_system_df(text),
            Ok(vec![
                row(DfKind::Images, 1, 0, 1, 1),
                row(DfKind::BuildCache, 2, 0, 2_000, 1_000),
            ])
        );
        assert_eq!(
            parse_system_df("\n\nImages\t1\n"),
            Err(ParseReason::FieldCount { found: 2 }.at(3))
        );
    }

    #[test]
    fn empty_output_has_no_rows() {
        assert_eq!(parse_system_df(""), Ok(Vec::new()));
    }

    #[test]
    fn both_socket_permission_wordings_are_permission_denied() {
        assert_eq!(
            classify_failure(PERMISSION_DENIED),
            Failure::SocketPermissionDenied
        );
        assert_eq!(
            classify_failure(PERMISSION_DENIED_API),
            Failure::SocketPermissionDenied
        );
    }

    #[test]
    fn a_daemon_that_is_down_is_other() {
        assert_eq!(classify_failure(DAEMON_DOWN), Failure::Other);
        assert_eq!(classify_failure(""), Failure::Other);
    }

    #[test]
    fn a_dial_error_on_the_socket_is_permission_denied() {
        assert_eq!(
            classify_failure("dial unix /var/run/docker.sock: connect: permission denied"),
            Failure::SocketPermissionDenied
        );
        assert_eq!(
            classify_failure("open /home/ana/.docker/config.json: permission denied"),
            Failure::Other
        );
    }

    #[test]
    fn classification_ignores_case() {
        assert_eq!(
            classify_failure(&PERMISSION_DENIED_API.to_ascii_uppercase()),
            Failure::SocketPermissionDenied
        );
        assert_eq!(
            classify_failure("DIAL UNIX /VAR/RUN/DOCKER.SOCK: CONNECT: PERMISSION DENIED"),
            Failure::SocketPermissionDenied
        );
    }

    #[test]
    fn errors_display_their_line_and_reason() {
        assert_eq!(
            ParseReason::FieldCount { found: 4 }.at(3).to_string(),
            "docker system df line 3: expected 5 fields, found 4"
        );
        assert_eq!(
            parse_size("1.2gb").map_err(|e| e.to_string()),
            Err("docker: invalid size \"1.2gb\"".to_string())
        );
    }
}
