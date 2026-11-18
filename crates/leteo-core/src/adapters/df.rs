//! The parser for `df -B1 --output=avail -- <mount point>...`: the bytes
//! available to an unprivileged user on each filesystem named, in operand
//! order.
//!
//! df prints one header line and then one right-aligned value per operand.
//! The header is localised (`Avail`, `Disp`, …), so it is dropped by its
//! position, as the first non-blank line, and its text is never read.

use std::fmt;

/// Why the output of df could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DfError {
    /// The output has no non-blank line, not even the header.
    Empty,
    /// A value line is not a whole number of bytes; holds that line.
    Unrecognised(String),
}

impl fmt::Display for DfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "df printed nothing"),
            Self::Unrecognised(line) => write!(f, "df printed an unrecognised value: {line}"),
        }
    }
}

impl std::error::Error for DfError {}

/// Parses the whole output of `df -B1 --output=avail -- <mount point>...`
/// into the available bytes of each operand, in operand order.
///
/// The first non-blank line is the header and is skipped whatever it says.
/// Every later non-blank line, trimmed, must be a `u64`. A header with no
/// value line gives an empty list. Output with no non-blank line is
/// [`DfError::Empty`]; a value line that is not a `u64` is
/// [`DfError::Unrecognised`].
pub fn parse_avail(text: &str) -> Result<Vec<u64>, DfError> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    if lines.next().is_none() {
        return Err(DfError::Empty);
    }
    lines
        .map(|line| {
            line.parse()
                .map_err(|_| DfError::Unrecognised(line.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AVAIL: &str = include_str!("fixtures/df-avail.txt");
    const AVAIL_TWO: &str = include_str!("fixtures/df-avail-two.txt");
    const AVAIL_LOCALISED: &str = include_str!("fixtures/df-avail-localised.txt");
    const HEADER_ONLY: &str = include_str!("fixtures/df-avail-header-only.txt");

    #[test]
    fn one_right_aligned_value_is_read() {
        assert_eq!(parse_avail(AVAIL), Ok(vec![716_493_705_216]));
    }

    #[test]
    fn two_values_are_read_in_operand_order_whatever_their_padding() {
        assert_eq!(
            parse_avail(AVAIL_TWO),
            Ok(vec![716_493_705_216, 524_288_000])
        );
    }

    #[test]
    fn the_header_is_skipped_by_position_not_by_its_text() {
        assert_eq!(parse_avail(AVAIL_LOCALISED), parse_avail(AVAIL));
        assert_eq!(
            parse_avail("whatever\n42\n"),
            Ok(vec![42]),
            "any first line is the header"
        );
    }

    #[test]
    fn a_header_with_no_value_gives_an_empty_list() {
        assert_eq!(parse_avail(HEADER_ONLY), Ok(vec![]));
        assert_eq!(parse_avail("\n  Avail  \n\n \t\n"), Ok(vec![]));
    }

    #[test]
    fn blank_output_is_empty() {
        for case in ["", "\n", "  \n\t\n"] {
            assert_eq!(parse_avail(case), Err(DfError::Empty), "{case:?}");
        }
    }

    #[test]
    fn a_value_that_is_not_a_whole_number_of_bytes_is_unrecognised() {
        let cases = [
            ("Avail\n12G\n", "12G"),
            ("Avail\n  -\n", "-"),
            ("Avail\n42\n-1\n", "-1"),
            ("Avail\n1.5\n", "1.5"),
            (
                "Avail\n99999999999999999999999\n",
                "99999999999999999999999",
            ),
            ("Avail\n42 7\n", "42 7"),
        ];
        for (case, line) in cases {
            assert_eq!(
                parse_avail(case),
                Err(DfError::Unrecognised(line.to_string())),
                "{case:?}"
            );
        }
    }

    #[test]
    fn errors_say_what_df_printed() {
        assert_eq!(DfError::Empty.to_string(), "df printed nothing");
        assert_eq!(
            DfError::Unrecognised("12G".to_string()).to_string(),
            "df printed an unrecognised value: 12G"
        );
    }
}
