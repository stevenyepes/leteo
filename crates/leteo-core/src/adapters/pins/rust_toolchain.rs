//! The parsers for a rustup toolchain file: `rust-toolchain.toml`, and the
//! plain `rust-toolchain`, which holds either the legacy one-line channel or
//! the same TOML.

use super::is_valid_token;
use crate::adapters::toml_subset::{checked_depth, code_of, key, skip_value, string};
use crate::domain::Pin;

/// The tool every toolchain file pins.
const TOOL: &str = "rust";

/// The table rustup reads its toolchain from.
const TABLE: &str = "toolchain";

/// The pin in the text of a `rust-toolchain.toml` file, which is always for
/// `rust`.
///
/// It reads a subset of TOML, by hand, because `leteo-core` depends on
/// `serde` only. The `channel` key is read under a `[toolchain]` header
/// (spaces inside the brackets allowed), or at the top level, before any
/// header, as the dotted `toolchain.channel` or the inline table
/// `toolchain = { channel = … }`. The key may be bare or quoted. Every other
/// key of `toolchain` (`components`, `targets`, `profile`, …), every other
/// table and every `[[array]]` table is skipped. `#` comments, whole-line or
/// trailing, blank lines, whitespace around `=`, `\r\n` line endings and
/// arrays spanning several lines are skipped too.
///
/// - a `channel` that is a basic string `"…"`, with the escapes `\"`, `\\`,
///   `\n`, `\t` and `\uXXXX`, or a literal string `'…'`, and a valid token,
///   gives one [`Pin::Version`] for `rust`, kept as written: `1.82.0`,
///   `stable` and `nightly-2024-11-28` alike;
/// - a `path` key, no `channel`, a `channel` set twice, a non-string,
///   empty or invalid `channel`, a `toolchain` that is not a table, or text
///   the subset does not read (a multi-line or unterminated string, any
///   other escape, unbalanced brackets, a line that is neither a header nor
///   `key = value`) gives one [`Pin::Unknown`] for `rust`.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD. The result always holds exactly one pin.
pub fn parse_toml(text: &str) -> Vec<Pin> {
    vec![pin(channel_of(text))]
}

/// The pin in the text of a plain `rust-toolchain` file, which is always
/// for `rust`.
///
/// When the first character that is not whitespace is `[`, the text is
/// read as [`parse_toml`] reads it, as rustup does. Otherwise it is the
/// legacy form, which has no comment syntax: each line, ended by `\n` or
/// `\r\n`, is trimmed, and blank lines are dropped.
///
/// - exactly one line left, when it is a valid token, gives one
///   [`Pin::Version`] for `rust`, kept as written;
/// - no line, more than one, or an invalid token (one holding inner
///   whitespace among them) gives one [`Pin::Unknown`] for `rust`.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD. The result always holds exactly one pin.
pub fn parse_plain(text: &str) -> Vec<Pin> {
    if text.trim_start().starts_with('[') {
        return parse_toml(text);
    }
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let channel = match (lines.next(), lines.next()) {
        (Some(channel), None) => Some(channel.to_owned()),
        _ => None,
    };
    vec![pin(channel)]
}

/// The pin for `channel`: a [`Pin::Version`] when it is a valid token, else
/// a [`Pin::Unknown`] for `rust`.
fn pin(channel: Option<String>) -> Pin {
    match channel {
        Some(version) if is_valid_token(&version) => Pin::Version {
            tool: TOOL.to_owned(),
            version,
        },
        _ => Pin::Unknown {
            tool: Some(TOOL.to_owned()),
        },
    }
}

/// `toolchain.channel` from the text of a `rust-toolchain.toml` file. `None`
/// when absent, set twice, not a string, beside a `path`, or written in TOML
/// this subset does not read.
fn channel_of(text: &str) -> Option<String> {
    // The current table's key path; `None` inside an `[[array]]` table.
    let mut table: Option<Vec<String>> = Some(Vec::new());
    // How many `[` or `{` of a value are still open from earlier lines.
    let mut depth = 0;
    let mut found: Option<String> = None;
    for raw in text.lines() {
        let (code, delta) = code_of(raw)?;
        let line = code.trim();
        if depth > 0 {
            depth = checked_depth(depth + delta)?;
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("[[") {
            let (parts, rest) = key(rest)?;
            if rest != "]]" || parts.first().is_some_and(|part| part == TABLE) {
                return None;
            }
            table = None;
        } else if let Some(rest) = line.strip_prefix('[') {
            let (parts, rest) = key(rest)?;
            if rest != "]" || is_reserved(&parts) {
                return None;
            }
            table = Some(parts);
        } else {
            let (parts, rest) = key(line)?;
            let value = rest.strip_prefix('=')?.trim_start();
            let path = table
                .as_ref()
                .map(|t| [t.as_slice(), parts.as_slice()].concat());
            let channel = match path.as_deref() {
                Some([toolchain, channel]) if toolchain == TABLE && channel == "channel" => {
                    let (value, rest) = string(value)?;
                    if !rest.trim().is_empty() {
                        return None;
                    }
                    Some(value)
                }
                Some([toolchain]) if toolchain == TABLE => {
                    inline_channel(value.strip_prefix('{')?)?
                }
                Some(path) if is_reserved(path) => return None,
                _ => None,
            };
            if let Some(channel) = channel {
                if found.is_some() {
                    return None;
                }
                found = Some(channel);
            }
            depth = checked_depth(delta)?;
        }
    }
    // A value still open at the end is not TOML.
    if depth > 0 {
        return None;
    }
    found
}

/// Whether `path` sets the toolchain's `path`, or makes its `path` or
/// `channel` something other than a string (`toolchain.channel.x`).
fn is_reserved(path: &[String]) -> bool {
    matches!(path, [toolchain, key, ..] if toolchain == TABLE && (key == "channel" || key == "path"))
}

/// `channel` from the body of an inline `toolchain` table, after its `{`:
/// `Some(None)` when the table does not set it, and `None` when it sets
/// `path`, sets `channel` twice or to a non-string, or the body is not read.
fn inline_channel(mut s: &str) -> Option<Option<String>> {
    let mut found = None;
    s = s.trim_start();
    if let Some(rest) = s.strip_prefix('}') {
        return rest.trim().is_empty().then_some(None);
    }
    loop {
        let (parts, rest) = key(s)?;
        let value = rest.strip_prefix('=')?.trim_start();
        let rest = match parts.as_slice() {
            [channel] if channel == "channel" => {
                let (value, rest) = string(value)?;
                if found.is_some() {
                    return None;
                }
                found = Some(value);
                rest
            }
            [key, ..] if key == "channel" || key == "path" => return None,
            _ => skip_value(value)?,
        };
        s = rest.trim_start();
        if let Some(rest) = s.strip_prefix(',') {
            s = rest.trim_start();
        } else {
            let rest = s.strip_prefix('}')?;
            return rest.trim().is_empty().then_some(found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNEL_TOML: &str = include_str!("../fixtures/pins/rust-toolchain-channel.toml.txt");
    const PLAIN: &str = include_str!("../fixtures/pins/rust-toolchain-plain.txt");

    fn version(version: &str) -> Pin {
        Pin::Version {
            tool: "rust".to_owned(),
            version: version.to_owned(),
        }
    }

    fn unknown() -> Pin {
        Pin::Unknown {
            tool: Some("rust".to_owned()),
        }
    }

    #[test]
    fn parse_toml_reads_the_commented_channel_fixture() {
        assert_eq!(parse_toml(CHANNEL_TOML), [version("1.82.0")]);
    }

    #[test]
    fn parse_plain_reads_the_plain_fixture() {
        assert_eq!(parse_plain(PLAIN), [version("nightly-2024-11-28")]);
    }

    #[test]
    fn parse_plain_reads_the_toml_fixture_without_its_comment_as_toml() {
        // Its first non-blank character is `#`, not `[`, so the whole text is
        // the legacy form, and several lines of it.
        assert_eq!(parse_plain(CHANNEL_TOML), [unknown()]);
        let toml = CHANNEL_TOML.trim_start_matches(|c| c != '[');
        assert_eq!(parse_plain(toml), [version("1.82.0")]);
    }

    #[test]
    fn parse_toml_reads_every_supported_form() {
        let cases = [
            ("[toolchain]\nchannel = \"stable\"\n", version("stable")),
            ("[toolchain]\nchannel = 'stable'", version("stable")),
            ("[ toolchain ]\nchannel=\"beta\"", version("beta")),
            ("[toolchain]\n\"channel\" = \"1.75.0\"", version("1.75.0")),
            (
                "[toolchain]\nchannel = \"stable-x86_64-unknown-linux-gnu\"",
                version("stable-x86_64-unknown-linux-gnu"),
            ),
            // Escapes in a basic string.
            ("[toolchain]\nchannel = \"1.\\u0037\\u0035\"", version("1.75")),
            // CRLF line endings.
            (
                "# rustup\r\n[toolchain]\r\nchannel = \"nightly\" # pinned\r\n",
                version("nightly"),
            ),
            // The other keys, before or after the channel, and arrays over
            // several lines that look like keys.
            (
                "[toolchain]\nprofile = \"minimal\"\ncomponents = [\n  \"path = 'x'\",\n  \"rustfmt\",\n]\nchannel = \"1.80.0\"\ntargets = []",
                version("1.80.0"),
            ),
            // Other tables, before and after, never give the channel.
            (
                "[other]\nchannel = \"wrong\"\npath = \"/x\"\n[toolchain]\nchannel = \"stable\"\n[[more]]\nchannel = \"wrong\"",
                version("stable"),
            ),
            ("[toolchain.extra]\nchannel = \"x\"\n[toolchain]\nchannel = \"stable\"", version("stable")),
            // The top-level dotted key and the inline table.
            ("toolchain.channel = \"stable\"", version("stable")),
            (
                "toolchain = { components = [\"rustfmt\", \"clippy\"], channel = \"1.82.0\", profile = \"minimal\" }",
                version("1.82.0"),
            ),
            // A `#` inside a string is not a comment.
            ("[toolchain]\nchannel = \"a#b\" # c", version("a#b")),
        ];
        for (case, expected) in cases {
            assert_eq!(parse_toml(case), [expected], "{case:?}");
        }
    }

    #[test]
    fn parse_toml_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            // No channel.
            "",
            "# only a comment\n",
            "[toolchain]\n",
            "[toolchain]\ncomponents = [\"rustfmt\"]\nprofile = \"minimal\"",
            "channel = \"stable\"",
            "[other]\nchannel = \"stable\"",
            "toolchain = {}",
            "toolchain = { profile = \"minimal\" }",
            // A path, with or without a channel.
            "[toolchain]\npath = \"/opt/rust\"",
            "[toolchain]\nchannel = \"stable\"\npath = \"/opt/rust\"",
            "[toolchain]\npath = \"/opt/rust\"\nchannel = \"stable\"",
            "toolchain.path = \"/opt/rust\"",
            "toolchain = { channel = \"stable\", path = \"/opt/rust\" }",
            "[toolchain.path]\nx = 1",
            // A non-string channel.
            "[toolchain]\nchannel = 1.75",
            "[toolchain]\nchannel = true",
            "[toolchain]\nchannel = [\"stable\"]",
            "[toolchain]\nchannel = { name = \"stable\" }",
            "[toolchain]\nchannel.name = \"stable\"",
            "[toolchain.channel]\nname = \"stable\"",
            "toolchain = { channel = 1 }",
            // A toolchain that is not a table.
            "toolchain = \"stable\"",
            "[[toolchain]]\nchannel = \"stable\"",
            // An empty or invalid channel.
            "[toolchain]\nchannel = \"\"",
            "[toolchain]\nchannel = \"1.75 0\"",
            "[toolchain]\nchannel = \"stable\\u202e\"",
            "[toolchain]\nchannel = \"stable\u{FFFD}\"",
            // The channel set twice.
            "[toolchain]\nchannel = \"stable\"\nchannel = \"beta\"",
            "toolchain.channel = \"stable\"\n[toolchain]\nchannel = \"beta\"",
            // Text after the value.
            "[toolchain]\nchannel = \"stable\" \"beta\"",
            // Text the subset does not read.
            "[toolchain]\nchannel = \"\"\"stable\"\"\"",
            "[toolchain]\nchannel = '''stable'''",
            "[toolchain]\nchannel = \"stable",
            "[toolchain]\nchannel = \"st\\qable\"",
            "[toolchain]\nchannel",
            "[toolchain\nchannel = \"stable\"",
            "[toolchain]\ncomponents = [\"rustfmt\"]]\nchannel = \"stable\"",
            "[toolchain]\ncomponents = [\n\"rustfmt\",\n",
            "[toolchain]\nchannel = \"stable\"\ncomponents = [\n\"rustfmt\",\n",
            "stable\n[toolchain]",
        ];
        for case in cases {
            assert_eq!(parse_toml(case), [unknown()], "{case:?}");
        }
    }

    #[test]
    fn parse_plain_reads_every_supported_form() {
        let cases = [
            ("stable", version("stable")),
            ("1.82.0\n", version("1.82.0")),
            ("nightly-2024-11-28", version("nightly-2024-11-28")),
            // Lines are trimmed and blank ones dropped.
            ("\n  \t1.75.0  \n\n", version("1.75.0")),
            // CRLF line endings.
            ("\r\nbeta\r\n\r\n", version("beta")),
            // A first non-blank `[` reads the text as TOML.
            ("[toolchain]\nchannel = \"stable\"\n", version("stable")),
            (
                "\n  [toolchain] # rustup\r\nchannel = \"1.82.0\"\r\n",
                version("1.82.0"),
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(parse_plain(case), [expected], "{case:?}");
        }
    }

    #[test]
    fn parse_plain_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            // No token.
            "",
            "\n",
            "\r\n",
            "  \n\t\n",
            // Two tokens, on one line or across lines.
            "stable beta",
            "stable\nbeta\n",
            "stable\r\n\r\nbeta\r\n",
            // The legacy form has no comments.
            "# pinned\nstable",
            "stable # pinned",
            // TOML that does not start with `[` is not read as TOML.
            "channel = \"stable\"",
            "# rustup\n[toolchain]\nchannel = \"stable\"",
            // TOML starting with `[` that holds no channel, or a path.
            "[toolchain]\npath = \"/opt/rust\"",
            "[toolchain]\nprofile = \"minimal\"",
            // An invalid token.
            "stable\u{FFFD}",
            "sta\u{202E}ble",
            "\u{FEFF}stable",
            "stable\u{1b}[31m",
        ];
        for case in cases {
            assert_eq!(parse_plain(case), [unknown()], "{case:?}");
        }
    }
}
