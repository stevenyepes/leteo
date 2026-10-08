//! The parser for a `.sdkmanrc` file, as SDKMAN! writes and reads it.

use super::is_valid_token;
use crate::domain::{canonical_tool, Pin};

/// The pins in the text of a `.sdkmanrc` file, in the order the file writes
/// them.
///
/// Each line, ended by `\n` or `\r\n`, loses everything from its first `#`
/// on, so whole-line and trailing comments go alike. Then it is trimmed of
/// ASCII whitespace, and a line with nothing left is skipped. Every other
/// line is `candidate=version`, split at its first `=`: the left side,
/// trimmed of ASCII whitespace, is the candidate, which is the tool by its
/// [`canonical_tool`] name, and the right side, trimmed alike, is its
/// version:
///
/// - a valid candidate with a valid version gives a [`Pin::Version`], kept
///   as written;
/// - a line with no `=`, or an empty or invalid candidate, or one whose
///   canonical name is invalid, gives a [`Pin::Unknown`] for any tool;
/// - a valid candidate with an empty or invalid version gives a
///   [`Pin::Unknown`] for the candidate.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD, so a version holding a space is invalid. Every
/// line is read, whatever came before it.
pub fn parse(text: &str) -> Vec<Pin> {
    let mut pins = Vec::new();
    for line in text.lines() {
        let code = line.split_once('#').map_or(line, |(code, _)| code);
        let code = code.trim_ascii();
        if code.is_empty() {
            continue;
        }
        let Some((candidate, version)) = code.split_once('=') else {
            pins.push(Pin::Unknown { tool: None });
            continue;
        };
        let tool = canonical_tool(candidate.trim_ascii());
        if !is_valid_token(&tool) {
            pins.push(Pin::Unknown { tool: None });
            continue;
        }
        let version = version.trim_ascii();
        pins.push(if is_valid_token(version) {
            Pin::Version {
                tool,
                version: version.to_owned(),
            }
        } else {
            Pin::Unknown { tool: Some(tool) }
        });
    }
    pins
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &str = include_str!("../fixtures/pins/sdkmanrc-multi.txt");

    fn version(tool: &str, version: &str) -> Pin {
        Pin::Version {
            tool: tool.to_owned(),
            version: version.to_owned(),
        }
    }

    fn unknown(tool: Option<&str>) -> Pin {
        Pin::Unknown {
            tool: tool.map(str::to_owned),
        }
    }

    #[test]
    fn parse_reads_the_multi_candidate_fixture() {
        assert_eq!(
            parse(MULTI),
            [
                version("java", "21.0.2-tem"),
                version("maven", "3.9.6"),
                unknown(Some("gradle")),
            ]
        );
    }

    #[test]
    fn parse_reads_every_supported_form() {
        let cases = [
            // One candidate, with or without its line ending.
            ("java=21.0.2-tem", vec![version("java", "21.0.2-tem")]),
            ("java=21.0.2-tem\n", vec![version("java", "21.0.2-tem")]),
            // Several candidates, kept in order.
            (
                "java=21.0.2-tem\nmaven=3.9.6\ngradle=8.6\n",
                vec![
                    version("java", "21.0.2-tem"),
                    version("maven", "3.9.6"),
                    version("gradle", "8.6"),
                ],
            ),
            // Both sides are trimmed of ASCII whitespace.
            ("  java = 21.0.2-tem  ", vec![version("java", "21.0.2-tem")]),
            ("\tjava\t=\t21\x0c", vec![version("java", "21")]),
            // The line splits at its first `=` only.
            ("java=21=tem", vec![version("java", "21=tem")]),
            // Versions as written: never normalised.
            ("java=21", vec![version("java", "21")]),
            (
                "java=21.0.2.r21-grl",
                vec![version("java", "21.0.2.r21-grl")],
            ),
            ("kotlin=2.0.0-RC1", vec![version("kotlin", "2.0.0-RC1")]),
            // Candidate names go through canonicalisation like any tool.
            ("core:java=21", vec![version("java", "21")]),
            ("Java=21", vec![version("Java", "21")]),
            // Comments, whole-line and trailing, and blank lines.
            (
                "# pinned for CI\n\njava=21 # LTS\n   \n\t# indented\nmaven=3.9.6#no space\n",
                vec![version("java", "21"), version("maven", "3.9.6")],
            ),
            ("java=21 # =17", vec![version("java", "21")]),
            // CRLF line endings.
            (
                "# sdks\r\njava=21.0.2-tem # LTS\r\n\r\nmaven=3.9.6\r\n",
                vec![version("java", "21.0.2-tem"), version("maven", "3.9.6")],
            ),
            // Non-ASCII text is fine when it is not whitespace or unsafe.
            ("java=21-é", vec![version("java", "21-é")]),
        ];
        for (case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }

    #[test]
    fn parse_gives_nothing_for_a_file_with_no_pins() {
        for case in [
            "",
            "\n",
            "\r\n",
            "  \n\t\n",
            "# only a comment\n",
            "#java=21\r\n # maven=3.9.6",
        ] {
            assert_eq!(parse(case), [], "{case:?}");
        }
    }

    #[test]
    fn parse_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            // No `=`: no candidate can be told.
            ("java", vec![unknown(None)]),
            ("java 21", vec![unknown(None)]),
            ("java # =21", vec![unknown(None)]),
            ("java\r\n", vec![unknown(None)]),
            // An empty candidate.
            ("=21", vec![unknown(None)]),
            ("  = 21", vec![unknown(None)]),
            ("=", vec![unknown(None)]),
            // A candidate canonicalised to nothing.
            ("core:=21", vec![unknown(None)]),
            // An invalid candidate: U+FFFD, bidi, other unsafe or whitespace
            // characters.
            ("ja\u{FFFD}va=21", vec![unknown(None)]),
            ("\u{202E}java=21", vec![unknown(None)]),
            ("java\u{2066}=21", vec![unknown(None)]),
            ("\u{FEFF}java=21", vec![unknown(None)]),
            ("ja va=21", vec![unknown(None)]),
            ("java\u{a0}=21", vec![unknown(None)]),
            // An empty version.
            ("java=", vec![unknown(Some("java"))]),
            ("java =   ", vec![unknown(Some("java"))]),
            ("java= # 21", vec![unknown(Some("java"))]),
            ("java=\r\n", vec![unknown(Some("java"))]),
            // An invalid version: U+FFFD, bidi, other unsafe or whitespace
            // characters.
            ("java=21\u{FFFD}", vec![unknown(Some("java"))]),
            ("java=2\u{202E}1", vec![unknown(Some("java"))]),
            ("java=21\u{2066}", vec![unknown(Some("java"))]),
            ("java=\u{200B}21", vec![unknown(Some("java"))]),
            ("java=21\u{1b}[31m", vec![unknown(Some("java"))]),
            ("java=21 17", vec![unknown(Some("java"))]),
            ("java=21\u{a0}", vec![unknown(Some("java"))]),
            ("java=21\u{0b}", vec![unknown(Some("java"))]),
            ("nodejs=\u{FFFD}", vec![unknown(Some("node"))]),
            // An unknown does not stop the lines after it.
            (
                "\u{FFFD}=1\njava\nmaven=\ngradle=8.6\n",
                vec![
                    unknown(None),
                    unknown(None),
                    unknown(Some("maven")),
                    version("gradle", "8.6"),
                ],
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }
}
