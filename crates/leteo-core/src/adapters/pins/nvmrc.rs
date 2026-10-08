//! The parser for a `.nvmrc` file, as nvm writes it and as fnm reads it too.

use super::is_valid_token;
use crate::domain::Pin;

/// The tool every `.nvmrc` pins.
const TOOL: &str = "node";

/// The pin in the text of a `.nvmrc` file, which is always for `node`.
///
/// Each line, ended by `\n` or `\r\n`, loses everything from its first `#`
/// on, so whole-line and trailing comments go alike. Then it is split on
/// ASCII whitespace, and the words of every line are taken together:
///
/// - exactly one word, when it is a valid token holding no `=`, gives one
///   [`Pin::Version`] for `node`, kept as written: `v20.11.0`, `20`,
///   `lts/*`, `lts/iron` and `node` alike;
/// - no word, more than one, a word holding `=`, or an invalid token gives
///   one [`Pin::Unknown`] for `node`.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD. The result always holds exactly one pin.
pub fn parse(text: &str) -> Vec<Pin> {
    let mut words = text.lines().flat_map(|line| {
        let code = line.split_once('#').map_or(line, |(code, _)| code);
        code.split_ascii_whitespace()
    });
    let pin = match (words.next(), words.next()) {
        (Some(version), None) if is_valid_token(version) && !version.contains('=') => {
            Pin::Version {
                tool: TOOL.to_owned(),
                version: version.to_owned(),
            }
        }
        _ => Pin::Unknown {
            tool: Some(TOOL.to_owned()),
        },
    };
    vec![pin]
}

#[cfg(test)]
mod tests {
    use super::*;

    const LTS_COMMENTED: &str = include_str!("../fixtures/pins/nvmrc-lts-commented.txt");

    fn version(version: &str) -> Pin {
        Pin::Version {
            tool: "node".to_owned(),
            version: version.to_owned(),
        }
    }

    fn unknown() -> Pin {
        Pin::Unknown {
            tool: Some("node".to_owned()),
        }
    }

    #[test]
    fn parse_reads_the_commented_lts_fixture() {
        assert_eq!(parse(LTS_COMMENTED), [version("lts/iron")]);
    }

    #[test]
    fn parse_reads_every_supported_form() {
        let cases = [
            // A version, with or without its line ending.
            ("20.11.0", version("20.11.0")),
            ("20.11.0\n", version("20.11.0")),
            // Versions and aliases as written: never normalised.
            ("v20.11.0", version("v20.11.0")),
            ("20", version("20")),
            ("lts/*", version("lts/*")),
            ("lts/iron", version("lts/iron")),
            ("node", version("node")),
            ("stable", version("stable")),
            // Comments, whole-line and trailing, and blank lines.
            (
                "# pinned for CI\n\n20 # LTS\n   \n\t# indented\n",
                version("20"),
            ),
            ("lts/iron#no space", version("lts/iron")),
            ("20 # 18", version("20")),
            // Any ASCII whitespace around the word.
            ("  \t20\x0c  \n", version("20")),
            // CRLF line endings.
            ("# node\r\n\r\nv20.11.0 # LTS\r\n\r\n", version("v20.11.0")),
            // Non-ASCII text is fine when it is not whitespace or unsafe.
            ("20-é", version("20-é")),
        ];
        for (case, expected) in cases {
            assert_eq!(parse(case), [expected], "{case:?}");
        }
    }

    #[test]
    fn parse_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            // No word.
            "",
            "\n",
            "\r\n",
            "  \n\t\n",
            "# only a comment\n",
            "#20\n # 18",
            // More than one word, on one line or across lines.
            "20 18",
            "20\n18\n",
            "lts/iron\r\n# x\r\n20\r\n",
            // A word holding `=`, as in a key-value file.
            "node=20",
            "=20",
            "version=",
            // An invalid token: U+FFFD, bidi, other unsafe or whitespace
            // characters.
            "20\u{FFFD}",
            "\u{FFFD}",
            "2\u{202E}0",
            "20\u{2066}",
            "\u{200B}20",
            "\u{FEFF}20",
            "20\u{1b}[31m",
            "20\u{a0}18",
            "20\u{0b}",
        ];
        for case in cases {
            assert_eq!(parse(case), [unknown()], "{case:?}");
        }
    }
}
