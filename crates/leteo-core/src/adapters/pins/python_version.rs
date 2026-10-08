//! The parser for a `.python-version` file, as pyenv writes it, read more
//! generously than pyenv reads it.

use super::is_valid_token;
use crate::domain::Pin;

/// The tool every `.python-version` pins.
const TOOL: &str = "python";

/// The pins in the text of a `.python-version` file, which are always for
/// `python`, in the order the file writes them.
///
/// Each line, ended by `\n` or `\r\n`, loses everything from its first `#`
/// on, so whole-line and trailing comments go alike. Then it is split on
/// ASCII whitespace, and the words of every line are taken together, since
/// pyenv allows several versions, one per line.
///
/// pyenv itself takes only the first word of each line, and skips only
/// lines that start with `#`, so this reads more than pyenv does:
/// `3.12.1 3.11.7` on one line gives both versions, though pyenv uses only
/// `3.12.1`. That is on purpose: over-reporting keeps a toolchain pinned,
/// and never makes it look deletable.
///
/// Each word decides:
///
/// - each word that is a valid token gives a [`Pin::Version`] for `python`,
///   kept as written: `3.12.1`, `system` and `pypy3.10-7.3.15` alike;
/// - each word that is an invalid token gives a [`Pin::Unknown`] for
///   `python`;
/// - no word at all gives one [`Pin::Unknown`] for `python`.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD. The result always holds at least one pin.
pub fn parse(text: &str) -> Vec<Pin> {
    let pins: Vec<Pin> = text
        .lines()
        .flat_map(|line| {
            let code = line.split_once('#').map_or(line, |(code, _)| code);
            code.split_ascii_whitespace()
        })
        .map(|word| {
            if is_valid_token(word) {
                Pin::Version {
                    tool: TOOL.to_owned(),
                    version: word.to_owned(),
                }
            } else {
                Pin::Unknown {
                    tool: Some(TOOL.to_owned()),
                }
            }
        })
        .collect();
    if pins.is_empty() {
        vec![Pin::Unknown {
            tool: Some(TOOL.to_owned()),
        }]
    } else {
        pins
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &str = include_str!("../fixtures/pins/python-version-multi.txt");

    fn version(version: &str) -> Pin {
        Pin::Version {
            tool: "python".to_owned(),
            version: version.to_owned(),
        }
    }

    fn unknown() -> Pin {
        Pin::Unknown {
            tool: Some("python".to_owned()),
        }
    }

    #[test]
    fn parse_reads_the_multi_version_fixture() {
        assert_eq!(parse(MULTI), [version("3.12.1"), version("3.11.7")]);
    }

    #[test]
    fn parse_reads_every_supported_form() {
        let cases = [
            // One version, with or without its line ending.
            ("3.12.1", vec![version("3.12.1")]),
            ("3.12.1\n", vec![version("3.12.1")]),
            // Versions as written: never normalised.
            ("3.12", vec![version("3.12")]),
            ("system", vec![version("system")]),
            ("pypy3.10-7.3.15", vec![version("pypy3.10-7.3.15")]),
            ("miniconda3-latest", vec![version("miniconda3-latest")]),
            ("3.13t", vec![version("3.13t")]),
            // Several versions, on one line or across lines, kept in order.
            (
                "3.12.1 3.11.7 system",
                vec![version("3.12.1"), version("3.11.7"), version("system")],
            ),
            (
                "3.12.1\n3.11.7\npypy3.10-7.3.15\n",
                vec![
                    version("3.12.1"),
                    version("3.11.7"),
                    version("pypy3.10-7.3.15"),
                ],
            ),
            // Comments, whole-line and trailing, and blank lines.
            (
                "# pinned for CI\n\n3.12 # app\n   \n\t# indented\n3.11#no space\n",
                vec![version("3.12"), version("3.11")],
            ),
            ("3.12 # 3.11", vec![version("3.12")]),
            // Any ASCII whitespace separates words.
            (
                "  3.12\t3.11  \x0c\n",
                vec![version("3.12"), version("3.11")],
            ),
            // CRLF line endings.
            (
                "# pythons\r\n3.12.1 # app\r\n\r\n3.11.7\r\n",
                vec![version("3.12.1"), version("3.11.7")],
            ),
            // Non-ASCII text is fine when it is not whitespace or unsafe.
            ("3.12-é", vec![version("3.12-é")]),
        ];
        for (case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }

    #[test]
    fn parse_gives_an_unknown_for_a_file_with_no_version() {
        for case in [
            "",
            "\n",
            "\r\n",
            "  \n\t\n",
            "# only a comment\n",
            "#3.12\r\n # 3.11",
        ] {
            assert_eq!(parse(case), [unknown()], "{case:?}");
        }
    }

    #[test]
    fn parse_gives_an_unknown_for_each_invalid_token() {
        let cases = [
            // U+FFFD, bidi, other unsafe or whitespace characters.
            ("3.12\u{FFFD}", vec![unknown()]),
            ("\u{FFFD}", vec![unknown()]),
            ("3.1\u{202E}2", vec![unknown()]),
            ("3.12\u{2066}", vec![unknown()]),
            ("\u{200B}3.12", vec![unknown()]),
            ("\u{FEFF}3.12", vec![unknown()]),
            ("3.12\u{1b}[31m", vec![unknown()]),
            ("3.12\u{a0}3.11", vec![unknown()]),
            ("3.12\u{0b}", vec![unknown()]),
            // An invalid token among valid ones: each word on its own.
            (
                "3.12 3.1\u{FFFD} 3.11",
                vec![version("3.12"), unknown(), version("3.11")],
            ),
            (
                "\u{FFFD}\r\n3.12\r\n\u{202E}\r\n",
                vec![unknown(), version("3.12"), unknown()],
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }
}
