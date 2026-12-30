//! The parsers for the version managers' global defaults: the version each
//! manager uses where no project pins one, which keeps that version pinned
//! (D15).
//!
//! Every parser is total: it never panics and never returns an error, and
//! whatever it cannot read becomes a [`Pin::Unknown`] for the tool rather
//! than a guess. It reads text handed to it by the caller, never the disk.
//!
//! - [`rustup_settings`]: `~/.rustup/settings.toml` (rustup), its top-level
//!   `default_toolchain`.
//! - [`rustup_overrides`]: the same file, the toolchains `rustup override set`
//!   gave a directory, which the projects there use as a pin file's.
//! - [`sdkman_current`]: the link text of `~/.sdkman/candidates/<c>/current`
//!   (SDKMAN!), read as text and never followed.
//!
//! The other managers keep their default in a pin file's format, so their
//! files reuse the pin file parsers unchanged:
//!
//! - `~/.nvm/alias/default` (nvm):
//!   [`nvmrc::parse`](crate::adapters::pins::nvmrc::parse);
//! - `~/.pyenv/version` (pyenv):
//!   [`python_version::parse`](crate::adapters::pins::python_version::parse);
//! - `~/.tool-versions` (asdf):
//!   [`tool_versions::parse`](crate::adapters::pins::tool_versions::parse);
//! - `~/.config/mise/config.toml` (mise), whose `[tools]` table has the
//!   grammar of `mise.toml`:
//!   [`mise_toml::parse`](crate::adapters::pins::mise_toml::parse).
//!
//! None of these strips a byte order mark: the caller strips one, as
//! [`pins_of`](crate::adapters::pins::pins_of) does for pin files.

use crate::adapters::pins::is_valid_token;
use crate::adapters::toml_subset::{code_of, key, step_over_value, string};
use crate::domain::{canonical_tool, Pin};

/// The tool rustup's default is for.
const RUST: &str = "rust";

/// The top-level key rustup's settings keep the default toolchain under.
const DEFAULT_TOOLCHAIN: &str = "default_toolchain";

/// The table rustup's settings keep each directory's override in.
const OVERRIDES: &str = "overrides";

/// The pin in the text of rustup's `settings.toml`, which is always for
/// `rust`.
///
/// It reads a subset of TOML, by hand, because `leteo-core` depends on
/// `serde` only. `default_toolchain` is read at the top level, before any
/// header, and may be bare or quoted. Every other key, the value of each
/// (strings and arrays over several lines among them), every `[table]` and
/// every `[[array]]` table is skipped. `#` comments, whole-line or trailing,
/// blank lines, whitespace around `=` and `\r\n` line endings are skipped
/// too.
///
/// - a `default_toolchain` that is a single-line basic or literal string
///   and a valid token gives one [`Pin::Version`] for `rust`, kept as
///   written: `stable-x86_64-unknown-linux-gnu` and `1.82.0` alike;
/// - no `default_toolchain` gives no pin;
/// - a `default_toolchain` set twice, not a string, empty or invalid, made a
///   table (`default_toolchain.x`, `[default_toolchain]`), or text the subset
///   does not read (an unterminated string, unbalanced brackets, a line that
///   is neither a header nor `key = value`) gives one [`Pin::Unknown`] for
///   `rust`.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD.
pub fn rustup_settings(text: &str) -> Vec<Pin> {
    match default_toolchain_of(text) {
        Some(None) => Vec::new(),
        Some(Some(version)) if is_valid_token(&version) => vec![Pin::Version {
            tool: RUST.to_owned(),
            version,
        }],
        _ => vec![Pin::Unknown {
            tool: Some(RUST.to_owned()),
        }],
    }
}

/// The pin in the link text of SDKMAN!'s `current` symlink for `candidate`
/// (`java`, `gradle`, …).
///
/// SDKMAN! links `current` to the version directory, by its name or by its
/// path, so the final `/`-separated component of `link_text` is the version.
///
/// - a final component that is a valid token and not `.` or `..` gives one
///   [`Pin::Version`] for the candidate's
///   [`canonical_tool`] name, kept as written;
/// - anything else, an empty link text or one ending in `/` among them,
///   gives one [`Pin::Unknown`] for `candidate`.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD. The result always holds exactly one pin.
pub fn sdkman_current(candidate: &str, link_text: &str) -> Vec<Pin> {
    let version = link_text.rsplit('/').next().unwrap_or("");
    let pin = if is_valid_token(version) && version != "." && version != ".." {
        Pin::Version {
            tool: canonical_tool(candidate),
            version: version.to_owned(),
        }
    } else {
        Pin::Unknown {
            tool: Some(candidate.to_owned()),
        }
    };
    vec![pin]
}

/// The top-level `default_toolchain` from the text of rustup's
/// `settings.toml`: `Some(None)` when it is absent, and `None` when it is
/// set twice, not a string, made a table, or the text is written in TOML
/// this subset does not read.
fn default_toolchain_of(text: &str) -> Option<Option<String>> {
    // Whether no header has been met yet.
    let mut top_level = true;
    let mut found = None;
    let mut lines = text.lines();
    while let Some(raw) = lines.next() {
        let line = raw.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let (code, _) = code_of(header)?;
            let (inner, close) = match code.strip_prefix('[') {
                Some(inner) => (inner, "]]"),
                None => (code, "]"),
            };
            let (parts, rest) = key(inner)?;
            if rest.trim_end() != close || parts.first().is_some_and(|p| p == DEFAULT_TOOLCHAIN) {
                return None;
            }
            top_level = false;
            continue;
        }
        let (parts, rest) = key(line)?;
        let value = rest.strip_prefix('=')?.trim_start();
        match parts.as_slice() {
            [part] if top_level && part == DEFAULT_TOOLCHAIN => {
                let (version, rest) = string(value)?;
                let (rest, _) = code_of(rest)?;
                if !rest.trim().is_empty() || found.is_some() {
                    return None;
                }
                found = Some(version);
            }
            [part, ..] if top_level && part == DEFAULT_TOOLCHAIN => return None,
            _ => step_over_value(value, &mut lines)?,
        }
    }
    Some(found)
}

/// The pins in the `[overrides]` table of rustup's `settings.toml`, each for
/// `rust`: `rustup override set` keeps a project's toolchain there, by the
/// project's path, and in no file of the project's own.
///
/// It reads the subset of TOML [`rustup_settings`] does. Each
/// `"<path>" = "<toolchain>"` whose value is a single-line string and a valid
/// token gives one [`Pin::Version`], kept as written, and any other value one
/// [`Pin::Unknown`]. No `[overrides]` table gives no pin. A table written
/// another way (`overrides = {…}`, `[overrides.x]`, `[[overrides]]`), or text
/// the subset does not read, gives one [`Pin::Unknown`] alone.
pub fn rustup_overrides(text: &str) -> Vec<Pin> {
    overrides_of(text).unwrap_or_else(|| {
        vec![Pin::Unknown {
            tool: Some(RUST.to_owned()),
        }]
    })
}

/// The pins of the `[overrides]` table, or `None` when it, or the text, is
/// written in TOML this subset does not read.
fn overrides_of(text: &str) -> Option<Vec<Pin>> {
    let mut top_level = true;
    let mut in_overrides = false;
    let mut pins = Vec::new();
    let mut lines = text.lines();
    while let Some(raw) = lines.next() {
        let line = raw.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let (code, _) = code_of(header)?;
            let (inner, close) = match code.strip_prefix('[') {
                Some(inner) => (inner, "]]"),
                None => (code, "]"),
            };
            let (parts, rest) = key(inner)?;
            if rest.trim_end() != close {
                return None;
            }
            in_overrides = parts.first().is_some_and(|p| p == OVERRIDES);
            if in_overrides && (parts.len() > 1 || close == "]]") {
                return None;
            }
            top_level = false;
            continue;
        }
        let (parts, rest) = key(line)?;
        let value = rest.strip_prefix('=')?.trim_start();
        if top_level && parts.first().is_some_and(|p| p == OVERRIDES) {
            return None;
        }
        if !in_overrides {
            step_over_value(value, &mut lines)?;
            continue;
        }
        let (version, rest) = string(value)?;
        let (rest, _) = code_of(rest)?;
        pins.push(if rest.trim().is_empty() && is_valid_token(&version) {
            Pin::Version {
                tool: RUST.to_owned(),
                version,
            }
        } else {
            Pin::Unknown {
                tool: Some(RUST.to_owned()),
            }
        });
    }
    Some(pins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::pins::nvmrc;

    const SETTINGS: &str = include_str!("fixtures/defaults/rustup-settings.toml.txt");
    const SETTINGS_NO_DEFAULT: &str =
        include_str!("fixtures/defaults/rustup-settings-no-default.toml.txt");
    const SETTINGS_MALFORMED: &str =
        include_str!("fixtures/defaults/rustup-settings-malformed.toml.txt");

    fn version(tool: &str, version: &str) -> Pin {
        Pin::Version {
            tool: tool.to_owned(),
            version: version.to_owned(),
        }
    }

    fn unknown(tool: &str) -> Pin {
        Pin::Unknown {
            tool: Some(tool.to_owned()),
        }
    }

    #[test]
    fn rustup_settings_reads_the_default_toolchain_fixture() {
        assert_eq!(
            rustup_settings(SETTINGS),
            [version("rust", "stable-x86_64-unknown-linux-gnu")]
        );
    }

    #[test]
    fn rustup_settings_gives_no_pin_for_the_fixture_without_a_default() {
        assert_eq!(rustup_settings(SETTINGS_NO_DEFAULT), []);
    }

    #[test]
    fn rustup_settings_gives_an_unknown_for_the_malformed_fixture() {
        assert_eq!(rustup_settings(SETTINGS_MALFORMED), [unknown("rust")]);
    }

    #[test]
    fn rustup_settings_reads_every_supported_form() {
        let cases = [
            ("default_toolchain = \"stable\"", version("rust", "stable")),
            ("default_toolchain='1.82.0'\n", version("rust", "1.82.0")),
            ("\"default_toolchain\" = \"beta\"", version("rust", "beta")),
            // Comments, CRLF line endings and other keys around it.
            (
                "# rustup\r\nversion = \"12\"\r\ndefault_toolchain = \"nightly\" # set by rustup\r\n",
                version("rust", "nightly"),
            ),
            // Values over several lines, which are not read as keys.
            (
                "x = [\n  \"default_toolchain = 'a'\",\n]\ny = \"\"\"\n[z]\n\"\"\"\ndefault_toolchain = \"stable\"",
                version("rust", "stable"),
            ),
            // The same key in a table is not the default.
            (
                "default_toolchain = \"stable\"\n[overrides]\ndefault_toolchain = \"beta\"\n[[more]]\ndefault_toolchain = \"x\"",
                version("rust", "stable"),
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(rustup_settings(case), [expected], "{case:?}");
        }
    }

    #[test]
    fn rustup_settings_gives_no_pin_when_no_top_level_default_is_set() {
        let cases = [
            "",
            "\n\n",
            "# only a comment\n",
            "version = \"12\"\nprofile = \"default\"",
            "[overrides]\ndefault_toolchain = \"stable\"",
            "[ \"x\" ]\n[[y]]\ndefault_toolchain = \"stable\"",
            "x = { default_toolchain = \"stable\" }",
        ];
        for case in cases {
            assert_eq!(rustup_settings(case), [], "{case:?}");
        }
    }

    #[test]
    fn rustup_settings_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            // Not a string, or not a valid token.
            "default_toolchain = 1",
            "default_toolchain = [\"stable\"]",
            "default_toolchain = { name = \"stable\" }",
            "default_toolchain =",
            "default_toolchain = \"\"",
            "default_toolchain = \"stable beta\"",
            "default_toolchain = \"stable\u{FFFD}\"",
            "default_toolchain = \"sta\\u202eble\"",
            "default_toolchain = \"\"\"stable\"\"\"",
            // Made a table.
            "default_toolchain.name = \"stable\"",
            "[default_toolchain]\nname = \"stable\"",
            "[[default_toolchain]]\nname = \"stable\"",
            // Set twice.
            "default_toolchain = \"stable\"\ndefault_toolchain = \"beta\"",
            // Text after the value.
            "default_toolchain = \"stable\" \"beta\"",
            // Text the subset does not read.
            "default_toolchain = \"stable",
            "default_toolchain",
            "stable",
            "[overrides\ndefault_toolchain = \"stable\"",
            "[overrides] x\ndefault_toolchain = \"stable\"",
            "x = [\n\"a\",\ndefault_toolchain = \"stable\"",
            "x = \"a\" ]\ndefault_toolchain = \"stable\"",
            "\u{FEFF}default_toolchain = \"stable\"",
        ];
        for case in cases {
            assert_eq!(rustup_settings(case), [unknown("rust")], "{case:?}");
        }
    }

    #[test]
    fn sdkman_current_reads_the_version_from_the_link_text() {
        let cases = [
            ("java", "21.0.2-tem", version("java", "21.0.2-tem")),
            (
                "java",
                "/home/ana/.sdkman/candidates/java/21.0.2-tem",
                version("java", "21.0.2-tem"),
            ),
            ("gradle", "./8.10", version("gradle", "8.10")),
        ];
        for (candidate, link_text, expected) in cases {
            assert_eq!(
                sdkman_current(candidate, link_text),
                [expected],
                "{link_text:?}"
            );
        }
    }

    #[test]
    fn sdkman_current_gives_a_canonical_tool_name() {
        assert_eq!(
            sdkman_current("golang", "1.22.0"),
            [version("go", "1.22.0")]
        );
    }

    #[test]
    fn sdkman_current_gives_an_unknown_for_what_it_cannot_read() {
        let cases = [
            "",
            "..",
            ".",
            "/home/ana/.sdkman/candidates/java/..",
            "21.0.2-tem/",
            "/",
            "21.0.2 tem",
            "21.0.2-tem\u{FFFD}",
            "21.0.2\u{202E}-tem",
        ];
        for link_text in cases {
            assert_eq!(
                sdkman_current("java", link_text),
                [unknown("java")],
                "{link_text:?}"
            );
        }
    }

    #[test]
    fn the_nvm_default_alias_reuses_the_nvmrc_parser() {
        assert_eq!(nvmrc::parse("lts/*\n"), [version("node", "lts/*")]);
    }

    #[test]
    fn each_rustup_override_is_a_rust_pin() {
        let text = "default_toolchain = \"stable\"\nversion = \"12\"\n\n[overrides]\n\
                    \"/home/ana/a b\" = \"nightly-x86_64-unknown-linux-gnu\" # set by hand\n\
                    '/home/ana/c' = '1.75.0'\n[other]\nx = \"1.2\"";
        let version = |v: &str| Pin::Version {
            tool: "rust".into(),
            version: v.into(),
        };
        assert_eq!(
            rustup_overrides(text),
            [
                version("nightly-x86_64-unknown-linux-gnu"),
                version("1.75.0")
            ]
        );
        for none in ["", "default_toolchain = \"stable\"", "[overrides]"] {
            assert_eq!(rustup_overrides(none), [], "{none}");
        }
    }

    #[test]
    fn an_unreadable_rustup_override_is_an_unknown_rust_pin() {
        let unknown = Pin::Unknown {
            tool: Some("rust".into()),
        };
        for text in [
            "[overrides]\n\"/a\" = 3",
            "[overrides]\n\"/a\" = \"\"",
            "[overrides]\n\"/a\" = \"x",
            "[overrides.x]\na = \"stable\"",
            "[[overrides]]\na = \"stable\"",
            "overrides = { a = \"stable\" }",
            "not toml",
        ] {
            assert_eq!(
                rustup_overrides(text),
                std::slice::from_ref(&unknown),
                "{text}"
            );
        }
    }
}
