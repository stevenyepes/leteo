//! The parser for a `.tool-versions` file, as asdf writes it and as mise
//! reads it too.

use super::is_valid_token;
use crate::domain::{canonical_tool, Pin};

/// The pins in the text of a `.tool-versions` file, in the order the file
/// writes them.
///
/// Each line, ended by `\n` or `\r\n`, loses everything from its first `#`
/// on, so whole-line and trailing comments go alike. Then it is split on
/// ASCII whitespace, and a line with no word left is skipped. The first word
/// is the tool, by its [`canonical_tool`] name, and each later word is one
/// of its versions, so a tool may have several:
///
/// - each version is a [`Pin::Version`], kept as written; `system` is the
///   version `system`;
/// - a tool with no version word gives one [`Pin::Unknown`] for the tool;
/// - a version starting with `ref:` or `path:` gives a [`Pin::Unknown`] for
///   the tool, because it names a source and not a version;
/// - an invalid version token gives a [`Pin::Unknown`] for the tool;
/// - an invalid tool token, or one whose canonical name is invalid, gives
///   one [`Pin::Unknown`] for any tool, and the rest of its line is not
///   read.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD. Every line is read, whatever came before it.
pub fn parse(text: &str) -> Vec<Pin> {
    let mut pins = Vec::new();
    for line in text.lines() {
        let code = line.split_once('#').map_or(line, |(code, _)| code);
        let mut words = code.split_ascii_whitespace();
        let Some(tool) = words.next() else {
            continue;
        };
        let tool = canonical_tool(tool);
        if !is_valid_token(&tool) {
            pins.push(Pin::Unknown { tool: None });
            continue;
        }
        let mut versions = words.peekable();
        if versions.peek().is_none() {
            pins.push(Pin::Unknown { tool: Some(tool) });
            continue;
        }
        for version in versions {
            let readable = is_valid_token(version)
                && !version.starts_with("ref:")
                && !version.starts_with("path:");
            pins.push(if readable {
                Pin::Version {
                    tool: tool.clone(),
                    version: version.to_owned(),
                }
            } else {
                Pin::Unknown {
                    tool: Some(tool.clone()),
                }
            });
        }
    }
    pins
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &str = include_str!("../fixtures/pins/tool-versions-multi.txt");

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
    fn parse_reads_the_multi_tool_fixture() {
        assert_eq!(
            parse(MULTI),
            [
                version("node", "20.11.0"),
                version("node", "18.19.1"),
                version("python", "3.12.1"),
                version("go", "1.22.0"),
                version("go", "system"),
                unknown(Some("ruby")),
            ]
        );
    }

    #[test]
    fn parse_reads_every_supported_form() {
        let cases = [
            // One tool, one version.
            ("node 20.11.0", vec![version("node", "20.11.0")]),
            ("node 20.11.0\n", vec![version("node", "20.11.0")]),
            // Several versions of one tool, kept in order.
            (
                "python 3.12.1 3.11.7 pypy3.10-7.3.15",
                vec![
                    version("python", "3.12.1"),
                    version("python", "3.11.7"),
                    version("python", "pypy3.10-7.3.15"),
                ],
            ),
            // Several tools.
            (
                "node 20\npython 3.12\nrust 1.79.0\n",
                vec![
                    version("node", "20"),
                    version("python", "3.12"),
                    version("rust", "1.79.0"),
                ],
            ),
            // Versions as written: never normalised.
            ("node v20.11.0", vec![version("node", "v20.11.0")]),
            ("node lts", vec![version("node", "lts")]),
            ("java temurin-21.0.2+13.0.LTS", vec![version("java", "temurin-21.0.2+13.0.LTS")]),
            ("rust nightly-2024-05-01", vec![version("rust", "nightly-2024-05-01")]),
            // `system` is a version like any other.
            ("python system", vec![version("python", "system")]),
            (
                "python 3.12.1 system",
                vec![version("python", "3.12.1"), version("python", "system")],
            ),
            // Tool names are canonicalised; other names, case included, are not.
            ("nodejs 20", vec![version("node", "20")]),
            ("golang 1.22.0", vec![version("go", "1.22.0")]),
            ("core:node 20", vec![version("node", "20")]),
            ("NodeJS 20", vec![version("NodeJS", "20")]),
            ("npm:prettier 3.2.5", vec![version("npm:prettier", "3.2.5")]),
            // Comments, whole-line and trailing, and blank lines.
            (
                "# pinned for CI\n\nnode 20 # LTS\n   \n\t# indented comment\npython 3.12#no space\n",
                vec![version("node", "20"), version("python", "3.12")],
            ),
            ("node 20 18 # 16", vec![version("node", "20"), version("node", "18")]),
            // Any ASCII whitespace separates words.
            (
                "  node\t20   18  \x0c\n",
                vec![version("node", "20"), version("node", "18")],
            ),
            // CRLF line endings.
            (
                "# pins\r\nnode 20 # LTS\r\n\r\npython 3.12 3.11\r\n",
                vec![
                    version("node", "20"),
                    version("python", "3.12"),
                    version("python", "3.11"),
                ],
            ),
            // Non-ASCII text is fine when it is not whitespace or unsafe.
            ("node 20-é", vec![version("node", "20-é")]),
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
            "#node 20\n # x",
        ] {
            assert_eq!(parse(case), [], "{case:?}");
        }
    }

    #[test]
    fn parse_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            // A tool with no version.
            ("node", vec![unknown(Some("node"))]),
            ("node   # 20", vec![unknown(Some("node"))]),
            ("nodejs\r\n", vec![unknown(Some("node"))]),
            // A `ref:` or `path:` version, which names no version.
            ("ruby ref:v3_3_0", vec![unknown(Some("ruby"))]),
            ("node path:/opt/node", vec![unknown(Some("node"))]),
            ("node path:~/src/node", vec![unknown(Some("node"))]),
            (
                "node 20 ref:main 18",
                vec![
                    version("node", "20"),
                    unknown(Some("node")),
                    version("node", "18"),
                ],
            ),
            // An invalid version: U+FFFD, bidi, other unsafe or whitespace
            // characters.
            ("node 20\u{FFFD}", vec![unknown(Some("node"))]),
            ("node 2\u{202E}0", vec![unknown(Some("node"))]),
            ("node 20\u{2066}", vec![unknown(Some("node"))]),
            ("node \u{200B}20", vec![unknown(Some("node"))]),
            ("node 20\u{1b}[31m", vec![unknown(Some("node"))]),
            ("node 20\u{a0}18", vec![unknown(Some("node"))]),
            ("node 20\u{0b}", vec![unknown(Some("node"))]),
            (
                "python 3.12 3.1\u{FFFD} 3.11",
                vec![
                    version("python", "3.12"),
                    unknown(Some("python")),
                    version("python", "3.11"),
                ],
            ),
            // An invalid tool: its versions cannot be told whose they are.
            ("no\u{FFFD}de 20", vec![unknown(None)]),
            ("\u{202E}node 20 18", vec![unknown(None)]),
            ("node\u{a0}js 20", vec![unknown(None)]),
            ("\u{FEFF}node 20", vec![unknown(None)]),
            ("\u{FFFD}", vec![unknown(None)]),
            // A tool name canonicalised to nothing.
            ("core: 20", vec![unknown(None)]),
            // An unknown does not stop the lines after it.
            (
                "\u{FFFD} 1\nnode\npython 3.12\n",
                vec![
                    unknown(None),
                    unknown(Some("node")),
                    version("python", "3.12"),
                ],
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }
}
