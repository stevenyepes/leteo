//! The parser for `snapper --csvout --config <c> list --columns
//! number,date,description,cleanup,type,pre-number`: the snapshots of one
//! snapper config.
//!
//! The output is RFC 4180 CSV with a header row naming the columns. A field
//! is quoted when it holds a comma, a quote or a newline, and a quote inside
//! it is doubled. Descriptions are free text, so all three happen. Columns are
//! found by their header name, never by position, so a snapper that orders
//! them differently reads the same. Unknown extra columns are ignored.
//!
//! Snapshot 0 is snapper's name for the live filesystem (`current`). It is
//! returned like any other row and told apart by [`SnapperRow::is_current`].
//!
//! [`config_subvolume`] reads the other input: the `SUBVOLUME` a config file
//! in `/etc/snapper/configs` names, the mount point it snapshots.

use std::fmt;

/// Why the output of `snapper list` could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapperCsvError {
    /// The output has no record, not even the header.
    Empty,
    /// The header lacks a column the parser needs; holds its name.
    MissingColumn(&'static str),
    /// A quoted field whose closing `"` never comes.
    UnterminatedQuote,
    /// A field or record not in the expected shape; holds that text.
    Unrecognised(String),
}

impl fmt::Display for SnapperCsvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "snapper printed nothing"),
            Self::MissingColumn(name) => write!(f, "snapper printed no {name} column"),
            Self::UnterminatedQuote => write!(f, "snapper printed an unterminated quote"),
            Self::Unrecognised(text) => write!(f, "snapper printed an unrecognised value: {text}"),
        }
    }
}

impl std::error::Error for SnapperCsvError {}

/// One snapshot as `snapper list` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapperRow {
    /// The snapper number; 0 is the live filesystem.
    pub number: u32,
    /// The creation date as snapper wrote it; empty for snapshot 0.
    pub date: String,
    /// The free-text description, exactly as written.
    pub description: String,
    /// The cleanup algorithm (`number`, `timeline`, …); empty for none.
    pub cleanup: String,
    /// The snapshot type: `single`, `pre` or `post`.
    pub kind: String,
    /// The number of the `pre` snapshot a `post` snapshot pairs with.
    pub pre_number: Option<u32>,
}

impl SnapperRow {
    /// Whether this row is snapshot 0, the live filesystem.
    pub fn is_current(&self) -> bool {
        self.number == 0
    }
}

const NUMBER: &str = "number";
const DATE: &str = "date";
const DESCRIPTION: &str = "description";
const CLEANUP: &str = "cleanup";
const TYPE: &str = "type";
const PRE_NUMBER: &str = "pre-number";

/// Parses the whole output of `snapper --csvout list --columns …` into its
/// rows, in output order.
///
/// The first record is the header; the columns `number`, `date`,
/// `description`, `cleanup`, `type` and `pre-number` are found in it by name.
/// A header with no record after it gives an empty list. Output with no
/// record is [`SnapperCsvError::Empty`]; a header lacking a column is
/// [`SnapperCsvError::MissingColumn`]. A record whose field count differs
/// from the header's, or a number that is not plain decimal digits fitting a
/// `u32`, is [`SnapperCsvError::Unrecognised`]. An empty `pre-number` is
/// `None`.
pub fn parse_snapper_csv(text: &str) -> Result<Vec<SnapperRow>, SnapperCsvError> {
    let mut records = records(text)?.into_iter();
    let header = records.next().ok_or(SnapperCsvError::Empty)?;
    let column = |name: &'static str| {
        header
            .iter()
            .position(|field| field == name)
            .ok_or(SnapperCsvError::MissingColumn(name))
    };
    let number = column(NUMBER)?;
    let date = column(DATE)?;
    let description = column(DESCRIPTION)?;
    let cleanup = column(CLEANUP)?;
    let kind = column(TYPE)?;
    let pre_number = column(PRE_NUMBER)?;
    records
        .map(|mut record| {
            if record.len() != header.len() {
                return Err(SnapperCsvError::Unrecognised(record.join(",")));
            }
            let pre_number = match record[pre_number].as_str() {
                "" => None,
                value => Some(decimal(value)?),
            };
            Ok(SnapperRow {
                number: decimal(&record[number])?,
                date: std::mem::take(&mut record[date]),
                description: std::mem::take(&mut record[description]),
                cleanup: std::mem::take(&mut record[cleanup]),
                kind: std::mem::take(&mut record[kind]),
                pre_number,
            })
        })
        .collect()
}

/// `value` as a `u32` when it is only ASCII digits; `+1`, `-1`, ` 1` and the
/// like are refused, where `str::parse` would take a leading `+`.
fn decimal(value: &str) -> Result<u32, SnapperCsvError> {
    let unrecognised = || SnapperCsvError::Unrecognised(value.to_string());
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(unrecognised());
    }
    value.parse().map_err(|_| unrecognised())
}

/// The `SUBVOLUME="<path>"` value of a snapper config file's `text`: the
/// path of the subvolume, as mounted, that the config snapshots.
///
/// The line must be exactly `SUBVOLUME="<path>"`, optionally followed by
/// spaces or tabs, and appear once. The path must be absolute, with no
/// `.` or `..` component, no quote, backslash or `$`, and no control
/// character. Anything else is `None`: a missing line, a repeated one, a
/// value that is unquoted or not one plain path. A comment or another key
/// is skipped.
pub fn config_subvolume(text: &str) -> Option<String> {
    let mut values = text
        .lines()
        .filter_map(|line| line.strip_prefix(SUBVOLUME_KEY));
    let line = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let (path, rest) = line.strip_prefix('"')?.split_once('"')?;
    let plain = path.starts_with('/')
        && !path.contains(['\\', '$'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "." | ".."));
    (plain && rest.trim_end_matches([' ', '\t']).is_empty()).then(|| path.to_string())
}

/// The key, with its `=`, of the line [`config_subvolume`] reads.
const SUBVOLUME_KEY: &str = "SUBVOLUME=";

/// Splits RFC 4180 text into records of fields, unquoting each field.
///
/// Records end at `\n` or `\r\n` outside quotes; inside quotes both are kept
/// as written. A blank line is skipped, and a final line ending does not start
/// a record. A `"` inside an unquoted field, or anything but a comma or a line
/// ending after a closing `"`, is [`SnapperCsvError::Unrecognised`].
fn records(text: &str) -> Result<Vec<Vec<String>>, SnapperCsvError> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    // Whether the current field was quoted, so its closing quote has passed.
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    loop {
        let end_of_record = match chars.next() {
            None => {
                if quoted || !field.is_empty() || !record.is_empty() {
                    record.push(field);
                    records.push(record);
                }
                return Ok(records);
            }
            Some('"') if !quoted && field.is_empty() => {
                loop {
                    match chars.next() {
                        None => return Err(SnapperCsvError::UnterminatedQuote),
                        Some('"') if chars.peek() == Some(&'"') => {
                            chars.next();
                            field.push('"');
                        }
                        Some('"') => break,
                        Some(c) => field.push(c),
                    }
                }
                quoted = true;
                false
            }
            Some(',') => {
                record.push(std::mem::take(&mut field));
                quoted = false;
                false
            }
            Some('\n') => true,
            Some('\r') if chars.peek() == Some(&'\n') => {
                chars.next();
                true
            }
            Some(c) if quoted || c == '"' => {
                field.push(c);
                return Err(SnapperCsvError::Unrecognised(field));
            }
            Some(c) => {
                field.push(c);
                false
            }
        };
        if end_of_record {
            if quoted || !field.is_empty() || !record.is_empty() {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            quoted = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SNAPPER_LIST_COLUMNS;

    const ROOT: &str = include_str!("fixtures/snapper-csv-root.txt");
    const HOME: &str = include_str!("fixtures/snapper-csv-home.txt");
    const REORDERED: &str = include_str!("fixtures/snapper-csv-reordered.txt");

    const HEADER: &str = "number,date,description,cleanup,type,pre-number\n";

    fn row(
        number: u32,
        date: &str,
        description: &str,
        cleanup: &str,
        kind: &str,
        pre_number: Option<u32>,
    ) -> SnapperRow {
        SnapperRow {
            number,
            date: date.to_string(),
            description: description.to_string(),
            cleanup: cleanup.to_string(),
            kind: kind.to_string(),
            pre_number,
        }
    }

    fn root_rows() -> Vec<SnapperRow> {
        vec![
            row(0, "", "current", "", "single", None),
            row(
                1,
                "2026-10-01 09:12:44",
                "first root filesystem",
                "",
                "single",
                None,
            ),
            row(
                2,
                "2026-10-14 18:03:10",
                "pacman -Syu",
                "number",
                "pre",
                None,
            ),
            row(
                3,
                "2026-10-14 18:05:52",
                "pacman -Syu",
                "number",
                "post",
                Some(2),
            ),
            row(
                4,
                "2026-10-20 07:00:01",
                "timeline",
                "timeline",
                "single",
                None,
            ),
            row(
                5,
                "2026-10-22 21:40:17",
                "before \"big\" cleanup, kernel 6.17\nkeep until the new kernel boots",
                "",
                "single",
                None,
            ),
        ]
    }

    #[test]
    fn the_root_config_is_read_exactly() {
        assert_eq!(parse_snapper_csv(ROOT), Ok(root_rows()));
    }

    #[test]
    fn the_home_config_is_read_exactly() {
        assert_eq!(
            parse_snapper_csv(HOME),
            Ok(vec![
                row(0, "", "current", "", "single", None),
                row(
                    1,
                    "2026-10-21 10:00:00",
                    "timeline",
                    "timeline",
                    "single",
                    None
                ),
                row(
                    2,
                    "2026-10-22 10:00:00",
                    "timeline",
                    "timeline",
                    "single",
                    None
                ),
                row(
                    3,
                    "2026-10-22 16:30:05",
                    "before moving photos",
                    "",
                    "single",
                    None
                ),
            ])
        );
    }

    #[test]
    fn snapshot_zero_is_returned_and_current() {
        for text in [ROOT, HOME] {
            let rows = parse_snapper_csv(text).unwrap();
            let current: Vec<_> = rows.iter().filter(|row| row.is_current()).collect();
            assert_eq!(current.len(), 1);
            assert_eq!(current[0].number, 0);
            assert_eq!(current[0].description, "current");
        }
        assert!(!row(1, "", "", "", "single", None).is_current());
    }

    #[test]
    fn reordered_columns_parse_the_same() {
        assert_eq!(parse_snapper_csv(REORDERED), Ok(root_rows()));
    }

    #[test]
    fn unknown_columns_are_ignored() {
        let text = "user,number,date,description,cleanup,type,pre-number\n\
                    root,7,2026-10-01 09:12:44,x,,single,\n";
        assert_eq!(
            parse_snapper_csv(text),
            Ok(vec![row(7, "2026-10-01 09:12:44", "x", "", "single", None)])
        );
    }

    #[test]
    fn the_columns_read_are_the_columns_asked_for() {
        assert_eq!(
            SNAPPER_LIST_COLUMNS.split(',').collect::<Vec<_>>(),
            [NUMBER, DATE, DESCRIPTION, CLEANUP, TYPE, PRE_NUMBER]
        );
    }

    #[test]
    fn empty_output_is_empty() {
        for case in ["", "\n", "\r\n\n"] {
            assert_eq!(
                parse_snapper_csv(case),
                Err(SnapperCsvError::Empty),
                "{case:?}"
            );
        }
    }

    #[test]
    fn a_header_with_no_record_gives_no_rows() {
        assert_eq!(parse_snapper_csv(HEADER), Ok(vec![]));
        assert_eq!(parse_snapper_csv(HEADER.trim_end()), Ok(vec![]));
    }

    #[test]
    fn crlf_line_endings_parse() {
        assert_eq!(
            parse_snapper_csv(&HOME.replace('\n', "\r\n")),
            parse_snapper_csv(HOME)
        );
        let text = "number,date,description,cleanup,type,pre-number\r\n\
                    3,d,\"a\r\nb\",,post,2\r\n";
        assert_eq!(
            parse_snapper_csv(text),
            Ok(vec![row(3, "d", "a\r\nb", "", "post", Some(2))])
        );
    }

    #[test]
    fn a_quoted_field_keeps_its_comma_quote_and_newline() {
        let text = format!("{HEADER}1,,\"a, \"\"b\"\"\nc\",,single,\n");
        assert_eq!(
            parse_snapper_csv(&text),
            Ok(vec![row(1, "", "a, \"b\"\nc", "", "single", None)])
        );
        let text = format!("{HEADER}\"1\",\"\",\"\",\"\",\"single\",\"\"\n");
        assert_eq!(
            parse_snapper_csv(&text),
            Ok(vec![row(1, "", "", "", "single", None)]),
            "quoted empty fields are empty"
        );
    }

    #[test]
    fn an_unterminated_quote_is_an_error() {
        for case in [
            format!("{HEADER}1,,\"never closed,,single,\n"),
            format!("{HEADER}1,,\"ends in a doubled quote\"\""),
            "\"number,date".to_string(),
        ] {
            assert_eq!(
                parse_snapper_csv(&case),
                Err(SnapperCsvError::UnterminatedQuote),
                "{case:?}"
            );
        }
    }

    #[test]
    fn a_missing_column_is_an_error() {
        for name in [NUMBER, DATE, DESCRIPTION, CLEANUP, TYPE, PRE_NUMBER] {
            let header: Vec<_> = SNAPPER_LIST_COLUMNS
                .split(',')
                .filter(|column| *column != name)
                .collect();
            let text = format!("{}\n", header.join(","));
            assert_eq!(
                parse_snapper_csv(&text),
                Err(SnapperCsvError::MissingColumn(name)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_number_that_is_not_plain_decimal_is_an_error() {
        let cases = [
            ("+1,,,,single,", "+1"),
            ("-1,,,,single,", "-1"),
            (" 1,,,,single,", " 1"),
            ("1.5,,,,single,", "1.5"),
            (",,,,single,", ""),
            ("4294967296,,,,single,", "4294967296"),
            ("3,,,,post,+2", "+2"),
            ("3,,,,post,-2", "-2"),
            ("3,,,,post,x", "x"),
        ];
        for (record, value) in cases {
            assert_eq!(
                parse_snapper_csv(&format!("{HEADER}{record}\n")),
                Err(SnapperCsvError::Unrecognised(value.to_string())),
                "{record:?}"
            );
        }
    }

    #[test]
    fn a_misshapen_record_is_an_error() {
        let cases = [
            ("1,,,,single", "1,,,,single"),
            ("1,,,,single,,", "1,,,,single,,"),
            ("1,,a\"b,,single,", "a\""),
            ("1,,\"a\"b,,single,", "ab"),
        ];
        for (record, text) in cases {
            assert_eq!(
                parse_snapper_csv(&format!("{HEADER}{record}\n")),
                Err(SnapperCsvError::Unrecognised(text.to_string())),
                "{record:?}"
            );
        }
    }

    #[test]
    fn errors_say_what_snapper_printed() {
        assert_eq!(
            SnapperCsvError::Empty.to_string(),
            "snapper printed nothing"
        );
        assert_eq!(
            SnapperCsvError::MissingColumn("pre-number").to_string(),
            "snapper printed no pre-number column"
        );
        assert_eq!(
            SnapperCsvError::UnterminatedQuote.to_string(),
            "snapper printed an unterminated quote"
        );
        assert_eq!(
            SnapperCsvError::Unrecognised("+1".to_string()).to_string(),
            "snapper printed an unrecognised value: +1"
        );
    }

    #[test]
    fn reads_the_subvolume_a_config_snapshots() {
        let config = "# subvolume to snapshot\nSUBVOLUME=\"/home\"\n\
                      FSTYPE=\"btrfs\"\nALLOW_USERS=\"\"\n";
        assert_eq!(config_subvolume(config), Some("/home".to_string()));
        assert_eq!(
            config_subvolume("SUBVOLUME=\"/\"\t \n"),
            Some("/".to_string())
        );
    }

    #[test]
    fn a_missing_repeated_or_malformed_subvolume_is_none() {
        let cases = [
            "",
            "FSTYPE=\"btrfs\"\n",
            "# SUBVOLUME=\"/\"\n",
            " SUBVOLUME=\"/\"\n",
            "SUBVOLUMES=\"/\"\n",
            "SUBVOLUME=\"/\"\nSUBVOLUME=\"/home\"\n",
            "SUBVOLUME=/\n",
            "SUBVOLUME=\"/\n",
            "SUBVOLUME=\"\"\n",
            "SUBVOLUME=\"home\"\n",
            "SUBVOLUME=\"/home/../etc\"\n",
            "SUBVOLUME=\"/./home\"\n",
            "SUBVOLUME=\"/ho\\\"me\"\n",
            "SUBVOLUME=\"/$HOME\"\n",
            "SUBVOLUME=\"/home\" # the homes\n",
            "SUBVOLUME=\"/home\"x\n",
            "SUBVOLUME=\"/ho\u{1b}me\"\n",
        ];
        for text in cases {
            assert_eq!(config_subvolume(text), None, "{text:?}");
        }
    }
}
