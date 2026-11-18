//! The tokenizer for util-linux `-P` output, shared by findmnt and lsblk so
//! the quoting and escaping rules live in one place.
//!
//! A line is `KEY="value"` pairs separated by single spaces. `KEY` is
//! `[A-Z0-9:_%-]+`. Inside the quotes the only escape is `\xHH`, two hex
//! digits in either case, decoded to one byte; util-linux writes every
//! space, backslash, quote and unsafe byte that way.

use std::fmt;

/// The util-linux tool whose output failed to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `findmnt`.
    Findmnt,
    /// `lsblk`.
    Lsblk,
}

/// Why a line failed to parse, without saying where.
///
/// [`parse_pairs`] sees one line and returns this; the caller that knows the
/// tool and line number turns it into a [`ParseError`] with
/// [`ParseReason::at`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseReason {
    /// A key that is empty or has a character outside `[A-Z0-9:_%-]`.
    InvalidKey,
    /// A key not followed by `=`.
    MissingEquals,
    /// A `=` not followed by `"`.
    MissingQuote,
    /// A value whose closing `"` never comes.
    UnterminatedQuote,
    /// A `\` that does not start `\x` and two hex digits.
    InvalidEscape,
    /// A closing `"` followed by something other than a single space and
    /// the next key.
    MissingSpace,
    /// A value whose decoded bytes are not UTF-8. Kept apart from the other
    /// reasons so a caller can skip such a row rather than fail: Leteo shows
    /// exact paths, never lossy ones.
    NotUtf8 {
        /// The key whose value is not UTF-8.
        key: String,
    },
    /// A key the tool was asked for that the line lacks.
    MissingKey {
        /// The key that is missing.
        key: String,
    },
    /// A size that is neither empty nor a decimal count of bytes.
    InvalidNumber {
        /// The key whose value is not a number.
        key: String,
        /// The value as the tool wrote it, decoded.
        value: String,
    },
}

impl ParseReason {
    /// Places this reason at 1-based `line` of `tool`'s output.
    pub fn at(self, tool: Tool, line: usize) -> ParseError {
        ParseError {
            tool,
            line,
            reason: self,
        }
    }
}

/// A line of util-linux output that could not be parsed, e.g.
/// `findmnt line 3: unterminated quote`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The tool that wrote the line.
    pub tool: Tool,
    /// The 1-based line number in that tool's output.
    pub line: usize,
    /// What was wrong with the line.
    pub reason: ParseReason,
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Findmnt => "findmnt",
            Self::Lsblk => "lsblk",
        })
    }
}

impl fmt::Display for ParseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey => f.write_str("invalid key"),
            Self::MissingEquals => f.write_str("missing `=` after key"),
            Self::MissingQuote => f.write_str("missing `\"` after `=`"),
            Self::UnterminatedQuote => f.write_str("unterminated quote"),
            Self::InvalidEscape => f.write_str("invalid escape"),
            Self::MissingSpace => f.write_str("missing space after value"),
            Self::NotUtf8 { key } => write!(f, "value of {key} is not UTF-8"),
            Self::MissingKey { key } => write!(f, "missing key {key}"),
            Self::InvalidNumber { key, value } => {
                write!(f, "value of {key} is not a number: {value:?}")
            }
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} line {}: {}", self.tool, self.line, self.reason)
    }
}

impl std::error::Error for ParseError {}

/// Splits one line of util-linux `-P` output into its `(key, value)` pairs,
/// in order, with every `\xHH` escape in a value decoded.
///
/// An empty line gives no pairs.
pub fn parse_pairs(line: &str) -> Result<Vec<(String, String)>, ParseReason> {
    let bytes = line.as_bytes();
    let mut pairs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !pairs.is_empty() {
            if bytes.get(i) != Some(&b' ') {
                return Err(ParseReason::MissingSpace);
            }
            i += 1;
        }

        let key_start = i;
        while bytes.get(i).is_some_and(|&b| is_key_byte(b)) {
            i += 1;
        }
        if i == key_start {
            return Err(ParseReason::InvalidKey);
        }
        // Key bytes are ASCII, so both ends are char boundaries.
        let key = line[key_start..i].to_string();

        if bytes.get(i) != Some(&b'=') {
            return Err(ParseReason::MissingEquals);
        }
        i += 1;
        if bytes.get(i) != Some(&b'"') {
            return Err(ParseReason::MissingQuote);
        }
        i += 1;

        let mut value = Vec::new();
        loop {
            match bytes.get(i) {
                None => return Err(ParseReason::UnterminatedQuote),
                Some(b'"') => break,
                Some(b'\\') => {
                    let escaped = match (bytes.get(i + 1), bytes.get(i + 2), bytes.get(i + 3)) {
                        (Some(b'x'), Some(&hi), Some(&lo)) => hex_digit(hi)
                            .zip(hex_digit(lo))
                            .map(|(hi, lo)| hi << 4 | lo),
                        _ => None,
                    };
                    value.push(escaped.ok_or(ParseReason::InvalidEscape)?);
                    i += 4;
                }
                Some(&b) => {
                    value.push(b);
                    i += 1;
                }
            }
        }
        i += 1;

        match String::from_utf8(value) {
            Ok(value) => pairs.push((key, value)),
            Err(_) => return Err(ParseReason::NotUtf8 { key }),
        }
    }
    Ok(pairs)
}

/// Whether `b` may appear in a key: `[A-Z0-9:_%-]`.
fn is_key_byte(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b':' | b'_' | b'%' | b'-')
}

/// The value of one hex digit, in either case.
fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn plain_pairs_come_out_in_order() {
        let line = r#"TARGET="/" SOURCE="/dev/sda1" FSTYPE="ext4""#;
        assert_eq!(
            parse_pairs(line),
            Ok(pairs(&[
                ("TARGET", "/"),
                ("SOURCE", "/dev/sda1"),
                ("FSTYPE", "ext4")
            ]))
        );
    }

    #[test]
    fn keys_may_hold_digits_colons_underscores_percents_and_dashes() {
        let line = r#"USE%="12%" MAJ:MIN="8:0" LOG_SEC="512" PART-UUID="x""#;
        assert_eq!(
            parse_pairs(line),
            Ok(pairs(&[
                ("USE%", "12%"),
                ("MAJ:MIN", "8:0"),
                ("LOG_SEC", "512"),
                ("PART-UUID", "x")
            ]))
        );
    }

    #[test]
    fn an_empty_value_is_an_empty_string() {
        assert_eq!(
            parse_pairs(r#"SIZE="" UUID="abc""#),
            Ok(pairs(&[("SIZE", ""), ("UUID", "abc")]))
        );
    }

    #[test]
    fn an_empty_line_has_no_pairs() {
        assert_eq!(parse_pairs(""), Ok(Vec::new()));
    }

    #[test]
    fn hex_escapes_decode_to_space_backslash_and_quote() {
        assert_eq!(
            parse_pairs(r#"TARGET="/a\x20b\x5cc\x22d""#),
            Ok(pairs(&[("TARGET", "/a b\\c\"d")]))
        );
    }

    #[test]
    fn hex_digits_may_be_upper_or_lower_case() {
        assert_eq!(
            parse_pairs(r#"A="\x5C\x5c\x2A\x2a""#),
            Ok(pairs(&[("A", "\\\\**")]))
        );
    }

    #[test]
    fn escaped_bytes_of_one_character_decode_together() {
        assert_eq!(
            parse_pairs(r#"TARGET="/home/ana/caf\xc3\xa9""#),
            Ok(pairs(&[("TARGET", "/home/ana/café")]))
        );
    }

    #[test]
    fn an_unescaped_non_ascii_value_is_kept() {
        assert_eq!(
            parse_pairs(r#"TARGET="/home/ana/café""#),
            Ok(pairs(&[("TARGET", "/home/ana/café")]))
        );
    }

    #[test]
    fn an_unterminated_quote_is_an_error() {
        assert_eq!(
            parse_pairs(r#"TARGET="/ SOURCE="x"#),
            Err(ParseReason::MissingSpace)
        );
        assert_eq!(
            parse_pairs(r#"TARGET="/home"#),
            Err(ParseReason::UnterminatedQuote)
        );
    }

    #[test]
    fn a_backslash_that_is_not_a_hex_escape_is_an_error() {
        assert_eq!(
            parse_pairs(r#"TARGET="\q""#),
            Err(ParseReason::InvalidEscape)
        );
        assert_eq!(
            parse_pairs(r#"TARGET="\\""#),
            Err(ParseReason::InvalidEscape)
        );
        assert_eq!(
            parse_pairs(r#"TARGET="\xzz""#),
            Err(ParseReason::InvalidEscape)
        );
    }

    #[test]
    fn a_short_hex_escape_is_an_error() {
        assert_eq!(
            parse_pairs(r#"TARGET="\x4""#),
            Err(ParseReason::InvalidEscape)
        );
        assert_eq!(
            parse_pairs(r#"TARGET="\x"#),
            Err(ParseReason::InvalidEscape)
        );
    }

    #[test]
    fn a_trailing_backslash_is_an_error_not_a_panic() {
        assert_eq!(parse_pairs("TARGET=\"\\"), Err(ParseReason::InvalidEscape));
    }

    #[test]
    fn a_key_without_equals_is_an_error() {
        assert_eq!(parse_pairs("TARGET"), Err(ParseReason::MissingEquals));
        assert_eq!(parse_pairs(r#"TARGET"/""#), Err(ParseReason::MissingEquals));
    }

    #[test]
    fn a_value_without_quotes_is_an_error() {
        assert_eq!(parse_pairs("TARGET=/"), Err(ParseReason::MissingQuote));
        assert_eq!(parse_pairs("TARGET="), Err(ParseReason::MissingQuote));
    }

    #[test]
    fn a_key_outside_the_alphabet_is_an_error() {
        assert_eq!(parse_pairs(r#"target="/""#), Err(ParseReason::InvalidKey));
        assert_eq!(parse_pairs(r#"="/""#), Err(ParseReason::InvalidKey));
    }

    #[test]
    fn pairs_need_exactly_one_space_between_them() {
        assert_eq!(parse_pairs(r#"A="1"B="2""#), Err(ParseReason::MissingSpace));
        assert_eq!(parse_pairs(r#"A="1"  B="2""#), Err(ParseReason::InvalidKey));
        assert_eq!(parse_pairs(r#"A="1" "#), Err(ParseReason::InvalidKey));
    }

    #[test]
    fn invalid_utf8_is_a_not_utf8_error_naming_the_key() {
        assert_eq!(
            parse_pairs(r#"SOURCE="/dev/sda1" TARGET="/mnt/\xff""#),
            Err(ParseReason::NotUtf8 {
                key: "TARGET".to_string()
            })
        );
    }

    #[test]
    fn a_reason_placed_at_a_line_displays_tool_and_line() {
        let error = ParseReason::UnterminatedQuote.at(Tool::Findmnt, 3);
        assert_eq!(error.tool, Tool::Findmnt);
        assert_eq!(error.line, 3);
        assert_eq!(error.to_string(), "findmnt line 3: unterminated quote");
        let error = ParseReason::NotUtf8 {
            key: "PATH".to_string(),
        }
        .at(Tool::Lsblk, 1);
        assert_eq!(
            error.to_string(),
            "lsblk line 1: value of PATH is not UTF-8"
        );
    }
}
