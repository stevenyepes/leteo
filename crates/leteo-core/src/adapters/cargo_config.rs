//! The parser for a cargo config file (the legacy `~/.cargo/config` when it
//! exists, else `~/.cargo/config.toml`, as cargo reads them): the
//! `build.target-dir` the user set as cargo's shared target dir.
//!
//! It reads a subset of TOML, by hand, because `leteo-core` depends on
//! `serde` only. Text this subset does not read gives `None`, never a guess.

use std::path::{Path, PathBuf};

/// `build.target-dir` from the text of a cargo config file, resolved against
/// `home` (the directory holding `.cargo`). `None` when absent, empty, or
/// written in TOML this subset does not read.
///
/// The key is read under a `[build]` header (spaces inside the brackets
/// allowed), or at the top level, before any header, as the dotted
/// `build.target-dir` or the inline table `build = { target-dir = … }`. The
/// key may be bare or quoted. Any other `[table]` or `[[array]]` header ends
/// the `build` table, so `[build.foo]`, `[profile.build]` or
/// `[target.<triple>]` never give it. `#` comments, blank lines, whitespace
/// around `=`, and arrays spanning several lines are skipped.
///
/// The value is a basic string `"…"`, with the escapes `\"`, `\\`, `\n`,
/// `\t` and `\uXXXX`, or a literal string `'…'`. A multi-line string, an
/// unterminated string, any other escape, a non-string or empty value, or
/// the key set twice gives `None`.
///
/// An absolute value is returned as is; a relative one is joined to `home`.
/// `~` is not expanded, because cargo does not expand it either.
pub fn target_dir(config: &str, home: &Path) -> Option<PathBuf> {
    // The current table's key path; `None` inside an `[[array]]` table.
    let mut table: Option<Vec<String>> = Some(Vec::new());
    // How many `[` or `{` of a value are still open from earlier lines.
    let mut depth = 0;
    let mut found: Option<String> = None;
    for raw in config.lines() {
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
            let (_, rest) = key(rest)?;
            if rest != "]]" {
                return None;
            }
            table = None;
        } else if let Some(rest) = line.strip_prefix('[') {
            let (parts, rest) = key(rest)?;
            if rest != "]" {
                return None;
            }
            table = Some(parts);
        } else {
            let (parts, rest) = key(line)?;
            let value = rest.strip_prefix('=')?.trim_start();
            let path = table
                .as_ref()
                .map(|t| [t.as_slice(), parts.as_slice()].concat());
            let value = match path.as_deref() {
                Some([build, dir]) if build == "build" && dir == "target-dir" => {
                    let (value, rest) = string(value)?;
                    if !rest.trim().is_empty() {
                        return None;
                    }
                    Some(value)
                }
                Some([build]) if build == "build" && value.starts_with('{') => {
                    inline_target_dir(&value[1..])?
                }
                _ => None,
            };
            if let Some(value) = value {
                if found.is_some() || value.is_empty() {
                    return None;
                }
                found = Some(value);
            }
            depth = checked_depth(delta)?;
        }
    }
    let value = found?;
    let path = Path::new(&value);
    Some(if path.is_absolute() {
        path.to_path_buf()
    } else {
        home.join(path)
    })
}

/// The line without its `#` comment, and how many `[` or `{` it leaves
/// open (negative when it closes more than it opens). Brackets and `#`
/// inside strings are not counted. `None` for a string left unterminated or
/// opened with `"""` or `'''`.
fn code_of(line: &str) -> Option<(&str, i32)> {
    let bytes = line.as_bytes();
    let mut delta = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'#' => return Some((&line[..i], delta)),
            b'[' | b'{' => delta += 1,
            b']' | b'}' => delta -= 1,
            quote @ (b'"' | b'\'') => {
                if bytes[i..].starts_with(&[quote; 3]) {
                    return None;
                }
                i += 1;
                loop {
                    match bytes.get(i) {
                        None => return None,
                        Some(b'\\') if quote == b'"' => i += 1,
                        Some(&b) if b == quote => break,
                        Some(_) => {}
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    Some((line, delta))
}

/// `depth` when it is not negative: a line that closes a bracket it never
/// opened is not TOML.
fn checked_depth(depth: i32) -> Option<i32> {
    (depth >= 0).then_some(depth)
}

/// A key at the start of `s`, as its dotted parts (bare or quoted), and the
/// text after it with leading whitespace trimmed.
fn key(s: &str) -> Option<(Vec<String>, &str)> {
    let mut parts = Vec::new();
    let mut s = s.trim_start();
    loop {
        if s.starts_with(['"', '\'']) {
            let (part, rest) = string(s)?;
            parts.push(part);
            s = rest;
        } else {
            let end = s
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(s.len());
            if end == 0 {
                return None;
            }
            parts.push(s[..end].to_string());
            s = &s[end..];
        }
        s = s.trim_start();
        match s.strip_prefix('.') {
            Some(rest) => s = rest.trim_start(),
            None => return Some((parts, s)),
        }
    }
}

/// A single-line basic or literal string at the start of `s`, unescaped, and
/// the text after its closing quote. `None` for any other value, a
/// multi-line or unterminated string, or an escape this subset does not read.
fn string(s: &str) -> Option<(String, &str)> {
    if s.starts_with("\"\"\"") || s.starts_with("'''") {
        return None;
    }
    if let Some(rest) = s.strip_prefix('\'') {
        let end = rest.find('\'')?;
        return Some((rest[..end].to_string(), &rest[end + 1..]));
    }
    let rest = s.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = rest.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((value, &rest[i + 1..])),
            '\\' => {
                let escaped = match chars.next()?.1 {
                    '"' => '"',
                    '\\' => '\\',
                    'n' => '\n',
                    't' => '\t',
                    'u' => {
                        let hex: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                        if hex.len() != 4 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return None;
                        }
                        char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                    }
                    _ => return None,
                };
                value.push(escaped);
            }
            c => value.push(c),
        }
    }
    None
}

/// `target-dir` from the body of an inline table, after its `{`: `Some(None)`
/// when the table does not set it, and `None` when the body is not read.
fn inline_target_dir(mut s: &str) -> Option<Option<String>> {
    let mut found = None;
    s = s.trim_start();
    if let Some(rest) = s.strip_prefix('}') {
        return rest.trim().is_empty().then_some(None);
    }
    loop {
        let (parts, rest) = key(s)?;
        let value = rest.strip_prefix('=')?.trim_start();
        let rest = if parts == ["target-dir"] {
            let (value, rest) = string(value)?;
            if found.is_some() {
                return None;
            }
            found = Some(value);
            rest
        } else {
            skip_value(value)?
        };
        s = rest.trim_start();
        if let Some(rest) = s.strip_prefix(',') {
            s = rest;
        } else {
            let rest = s.strip_prefix('}')?;
            return rest.trim().is_empty().then_some(found);
        }
    }
}

/// The text after the value at the start of `s`: up to the first `,` or `}`
/// that is not inside a string, an array or a nested inline table.
fn skip_value(s: &str) -> Option<&str> {
    let mut depth = 0;
    let mut rest = s;
    loop {
        let c = rest.chars().next()?;
        match c {
            '"' | '\'' => {
                rest = string(rest)?.1;
                continue;
            }
            '[' | '{' => depth += 1,
            ']' | '}' if depth > 0 => depth -= 1,
            ',' | '}' if depth == 0 => return Some(rest),
            _ => {}
        }
        rest = &rest[c.len_utf8()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/ana";

    fn read(config: &str) -> Option<PathBuf> {
        target_dir(config, Path::new(HOME))
    }

    #[test]
    fn target_dir_reads_every_supported_form() {
        let cases = [
            // AC2.
            (
                "[build]\ntarget-dir = \"/home/ana/shared/target\"\n",
                "/home/ana/shared/target",
            ),
            ("[build]\ntarget-dir = '/srv/t'\n", "/srv/t"),
            ("[ build ]\ntarget-dir = \"/srv/t\"", "/srv/t"),
            ("[build]\n\"target-dir\" = \"/srv/t\"", "/srv/t"),
            ("[build]\n'target-dir' = \"/srv/t\"", "/srv/t"),
            ("[build]\ntarget-dir=\"/srv/t\"", "/srv/t"),
            ("[build]\n  target-dir   =   \"/srv/t\"  \n", "/srv/t"),
            ("\t[build]\t\n\ttarget-dir\t=\t\"/srv/t\"\t", "/srv/t"),
            ("[build]\r\ntarget-dir = \"/srv/t\"\r\n", "/srv/t"),
            ("build.target-dir = \"/srv/t\"", "/srv/t"),
            ("build . target-dir = \"/srv/t\"", "/srv/t"),
            ("build.\"target-dir\" = '/srv/t'", "/srv/t"),
            ("build = { target-dir = \"/srv/t\" }", "/srv/t"),
            ("build={target-dir='/srv/t'}", "/srv/t"),
            (
                "build = { jobs = 4, target-dir = \"/srv/t\", rustflags = [\"-C\", \"x,}\"] }",
                "/srv/t",
            ),
            ("build = { \"target-dir\" = \"/srv/t\" }", "/srv/t"),
            // Escapes.
            ("[build]\ntarget-dir = \"/srv/a\\\"b\"", "/srv/a\"b"),
            ("[build]\ntarget-dir = \"/srv/a\\\\b\"", "/srv/a\\b"),
            ("[build]\ntarget-dir = \"/srv/a\\nb\"", "/srv/a\nb"),
            ("[build]\ntarget-dir = \"/srv/a\\tb\"", "/srv/a\tb"),
            ("[build]\ntarget-dir = \"/srv/\\u00e9t\\u00E9\"", "/srv/été"),
            // A literal string keeps its backslashes.
            ("[build]\ntarget-dir = '/srv/a\\nb'", "/srv/a\\nb"),
            // `#` inside a string is not a comment.
            ("[build]\ntarget-dir = \"/srv/#t\" # shared", "/srv/#t"),
            // Comments and blank lines.
            (
                "# cargo config\n\n[build] # the build table\n# jobs = 4\n\ntarget-dir = \"/srv/t\" # shared\n",
                "/srv/t",
            ),
            // Other keys and tables around it.
            (
                "[net]\nretry = 3\n\n[build]\njobs = 4\ntarget-dir = \"/srv/t\"\nincremental = true\n\n[profile.dev]\nopt-level = 1\n",
                "/srv/t",
            ),
            (
                "[target.x86_64-unknown-linux-gnu]\nlinker = \"clang\"\n[build]\ntarget-dir = \"/srv/t\"",
                "/srv/t",
            ),
            (
                "build.target-dir = \"/srv/t\"\n[target.x86_64-unknown-linux-gnu]\nlinker = \"clang\"",
                "/srv/t",
            ),
            // An array across lines whose text looks like the key.
            (
                "[build]\nrustflags = [\n  \"-C\",\n  \"target-dir = '/srv/wrong'\",\n  [1, 2],\n]\ntarget-dir = \"/srv/t\"",
                "/srv/t",
            ),
            (
                "[build]\ntarget-dir = \"/srv/t\"\n[[bin]]\ntarget-dir = \"/srv/other\"",
                "/srv/t",
            ),
            // A `[build]` table after an `[[array]]` one is read again.
            (
                "[[bin]]\nname = \"x\"\n[build]\ntarget-dir = \"/srv/t\"",
                "/srv/t",
            ),
        ];
        for (case, expected) in cases {
            assert_eq!(read(case), Some(PathBuf::from(expected)), "{case:?}");
        }
    }

    #[test]
    fn target_dir_is_none_for_text_this_subset_does_not_read() {
        let cases = [
            // Absent.
            "",
            "\n\n",
            "[net]\nretry = 3\n",
            "[build]\njobs = 4\n",
            // Multi-line strings.
            "[build]\ntarget-dir = \"\"\"/srv/t\"\"\"",
            "[build]\ntarget-dir = '''/srv/t'''",
            "[build]\ntarget-dir = \"\"\"\n/srv/t\"\"\"",
            "[build]\nrustflags = \"\"\"\n-C\n\"\"\"\ntarget-dir = \"/srv/t\"",
            // Unterminated strings.
            "[build]\ntarget-dir = \"/srv/t",
            "[build]\ntarget-dir = '/srv/t",
            "[build]\ntarget-dir = \"/srv/t\\\"",
            "[build]\ntarget-dir = \"/srv/t\\",
            // Unknown or short escapes.
            "[build]\ntarget-dir = \"/srv/\\q\"",
            "[build]\ntarget-dir = \"/srv/\\b\"",
            "[build]\ntarget-dir = \"/srv/\\U0001F600\"",
            "[build]\ntarget-dir = \"/srv/\\u00\"",
            "[build]\ntarget-dir = \"/srv/\\u00zz\"",
            "[build]\ntarget-dir = \"/srv/\\ud800\"",
            // Duplicates.
            "[build]\ntarget-dir = \"/srv/a\"\ntarget-dir = \"/srv/b\"",
            "[build]\ntarget-dir = \"/srv/a\"\n\"target-dir\" = \"/srv/a\"",
            "build.target-dir = \"/srv/a\"\n[build]\ntarget-dir = \"/srv/b\"",
            "build = { target-dir = \"/srv/a\" }\n[build]\ntarget-dir = \"/srv/b\"",
            "build = { target-dir = \"/srv/a\", target-dir = \"/srv/b\" }",
            // Empty values.
            "[build]\ntarget-dir = \"\"",
            "[build]\ntarget-dir = ''",
            "[build]\ntarget-dir =",
            "[build]\ntarget-dir = # nothing",
            "build = { target-dir = \"\" }",
            // Non-string values.
            "[build]\ntarget-dir = 5",
            "[build]\ntarget-dir = true",
            "[build]\ntarget-dir = /srv/t",
            "[build]\ntarget-dir = [\"/srv/t\"]",
            "[build]\ntarget-dir = { path = \"/srv/t\" }",
            "build = { target-dir = 5 }",
            "build.target-dir = 5",
            // Text after the value.
            "[build]\ntarget-dir = \"/srv/t\" \"/srv/u\"",
            "[build]\ntarget-dir = \"/srv/t\" x",
            // Under any other table.
            "[target.x86_64-unknown-linux-gnu]\ntarget-dir = \"/srv/t\"",
            "[profile.build]\ntarget-dir = \"/srv/t\"",
            "[build.foo]\ntarget-dir = \"/srv/t\"",
            "[build]\n[net]\ntarget-dir = \"/srv/t\"",
            "[build]\n[[bin]]\ntarget-dir = \"/srv/t\"",
            "[[build]]\ntarget-dir = \"/srv/t\"",
            "[net]\nbuild.target-dir = \"/srv/t\"",
            "[build]\nbuild.target-dir = \"/srv/t\"",
            "target-dir = \"/srv/t\"",
            "[net]\nbuild = { target-dir = \"/srv/t\" }",
            // Inside a value that spans lines.
            "[build]\nrustflags = [\n  \"x\",\ntarget-dir = \"/srv/t\"\n]",
            // Commented out.
            "[build]\n# target-dir = \"/srv/t\"",
            "#[build]\n#target-dir = \"/srv/t\"",
            "# build.target-dir = \"/srv/t\"",
            // Not TOML.
            "[build\ntarget-dir = \"/srv/t\"",
            "[build] x\ntarget-dir = \"/srv/t\"",
            "[[bin]\ntarget-dir = \"/srv/t\"",
            "[build]\njunk\ntarget-dir = \"/srv/t\"",
            "[build]\n]\ntarget-dir = \"/srv/t\"",
            "build = { target-dir = \"/srv/t\"",
            "build = { target-dir = \"/srv/t\" } x",
        ];
        for case in cases {
            assert_eq!(read(case), None, "{case:?}");
        }
    }

    #[test]
    fn target_dir_resolves_a_relative_value_against_home() {
        let cases = [
            (
                "[build]\ntarget-dir = \"shared/target\"",
                "/home/ana/shared/target",
            ),
            ("build.target-dir = 'target'", "/home/ana/target"),
            ("build = { target-dir = \"../t\" }", "/home/ana/../t"),
            (
                "[build]\ntarget-dir = \".cache/cargo-target\"",
                "/home/ana/.cache/cargo-target",
            ),
            // An absolute value ignores home.
            ("[build]\ntarget-dir = \"/srv/t\"", "/srv/t"),
        ];
        for (case, expected) in cases {
            assert_eq!(read(case), Some(PathBuf::from(expected)), "{case:?}");
        }
    }

    #[test]
    fn target_dir_does_not_expand_a_tilde() {
        let cases = [
            ("[build]\ntarget-dir = \"~/x\"", "/home/ana/~/x"),
            ("[build]\ntarget-dir = '~'", "/home/ana/~"),
            ("[build]\ntarget-dir = \"~ana/x\"", "/home/ana/~ana/x"),
        ];
        for (case, expected) in cases {
            assert_eq!(read(case), Some(PathBuf::from(expected)), "{case:?}");
        }
    }
}
