//! The hand-read subset of TOML the config parsers share, because
//! `leteo-core` depends on `serde` only. Each helper gives `None` for text
//! the subset does not read, never a guess.

/// The line without its `#` comment, and how many `[` or `{` it leaves
/// open (negative when it closes more than it opens). Brackets and `#`
/// inside strings are not counted. `None` for a string left unterminated or
/// opened with `"""` or `'''`.
pub(crate) fn code_of(line: &str) -> Option<(&str, i32)> {
    let mut scan = Scan::default();
    let (end, multi_line) = scan_line(line, &mut scan)?;
    (!multi_line).then_some((&line[..end], scan.depth))
}

/// Steps over the value at the start of `value`, in a table the caller
/// ignores, taking from `lines` the lines it goes on to. The value ends at
/// the first line end where no bracket and no `"""…"""` or `'''…'''`
/// multi-line string is left open, so a line inside such a string, like
/// `[tools]`, is never read as TOML. Brackets and `#` inside strings are not
/// counted, and `#` comments are skipped. `None` for a string or bracket
/// left open at the end of the text, a single-line string left
/// unterminated, or a line that closes a bracket it never opened.
pub(crate) fn step_over_value<'a>(
    value: &str,
    lines: &mut impl Iterator<Item = &'a str>,
) -> Option<()> {
    let mut scan = Scan::default();
    let mut line = value;
    loop {
        scan_line(line, &mut scan)?;
        scan.depth = checked_depth(scan.depth)?;
        if scan.depth == 0 && scan.open.is_none() {
            return Some(());
        }
        line = lines.next()?;
    }
}

/// Where a scan of TOML text stands at a line end.
#[derive(Default)]
struct Scan {
    /// How many `[` or `{` are open.
    depth: i32,
    /// The quote of the multi-line string left open, if any.
    open: Option<u8>,
}

/// Scans `line` on from `scan`, counting the brackets outside strings and
/// stepping over strings, single- and multi-line. The end of the line's
/// code (where its `#` comment starts), and whether it met a multi-line
/// string. `None` for a single-line string left unterminated.
fn scan_line(line: &str, scan: &mut Scan) -> Option<(usize, bool)> {
    let bytes = line.as_bytes();
    let mut multi_line = scan.open.is_some();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(quote) = scan.open {
            if bytes[i..].starts_with(&[quote; 3]) {
                // Up to two more quotes end the string, not open another.
                i += 3;
                for _ in 0..2 {
                    if bytes.get(i) == Some(&quote) {
                        i += 1;
                    }
                }
                scan.open = None;
                continue;
            }
            if bytes[i] == b'\\' && quote == b'"' {
                i += 1;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'#' => return Some((i, multi_line)),
            b'[' | b'{' => scan.depth += 1,
            b']' | b'}' => scan.depth -= 1,
            quote @ (b'"' | b'\'') => {
                if bytes[i..].starts_with(&[quote; 3]) {
                    scan.open = Some(quote);
                    multi_line = true;
                    i += 3;
                    continue;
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
    Some((bytes.len(), multi_line))
}

/// `depth` when it is not negative: a line that closes a bracket it never
/// opened is not TOML.
pub(crate) fn checked_depth(depth: i32) -> Option<i32> {
    (depth >= 0).then_some(depth)
}

/// A key at the start of `s`, as its dotted parts (bare or quoted), and the
/// text after it with leading whitespace trimmed.
pub(crate) fn key(s: &str) -> Option<(Vec<String>, &str)> {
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
pub(crate) fn string(s: &str) -> Option<(String, &str)> {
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

/// The text after the value at the start of `s`: up to the first `,` or `}`
/// that is not inside a string, an array or a nested inline table.
pub(crate) fn skip_value(s: &str) -> Option<&str> {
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

/// A string array at the start of `s`: its elements, unescaped, and the
/// text after its closing `]`. The array may span lines: around its
/// elements, whitespace, line ends and `#` comments are skipped, and a
/// trailing comma is allowed. `None` for any other value, an array holding
/// anything but single-line strings, or one left unclosed.
pub(crate) fn string_array(s: &str) -> Option<(Vec<String>, &str)> {
    let mut rest = s.strip_prefix('[')?;
    let mut elements = Vec::new();
    loop {
        rest = skip_blank(rest);
        if let Some(after) = rest.strip_prefix(']') {
            return Some((elements, after));
        }
        let (element, after) = string(rest)?;
        // `string` reads on past a line end, which TOML does not.
        if rest[..rest.len() - after.len()].contains('\n') {
            return None;
        }
        elements.push(element);
        rest = skip_blank(after);
        match rest.strip_prefix(',') {
            Some(after) => rest = after,
            None => return Some((elements, rest.strip_prefix(']')?)),
        }
    }
}

/// `s` without its leading whitespace, line ends and `#` comments.
fn skip_blank(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        match s.strip_prefix('#') {
            Some(comment) => s = comment.find('\n').map_or("", |end| &comment[end..]),
            None => return s,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps over the value on `text`'s first line, and gives the lines
    /// left after it, or `None`.
    fn after_value(text: &str) -> Option<Vec<&str>> {
        let mut lines = text.lines();
        step_over_value(lines.next().unwrap_or(""), &mut lines)?;
        Some(lines.collect())
    }

    #[test]
    fn step_over_value_steps_over_every_value_form() {
        let cases: &[(&str, &[&str])] = &[
            // A value on one line, with or without a comment.
            ("\"20\"\nnext", &["next"]),
            ("20 # [ { \"\"\"\nnext", &["next"]),
            ("{ a = \"]\" }\nnext", &["next"]),
            ("\"\"\"one line\"\"\"\nnext", &["next"]),
            // Brackets over several lines, with comments.
            ("[ # [\n  \"a]\",\n  { b = 1 },\n]\nnext", &["next"]),
            // A basic multi-line string, whose lines are not read as TOML.
            (
                "\"\"\"\n[tools]\nnode = \"1\"\n# not a comment\n\"\"\"\nnext",
                &["next"],
            ),
            ("\"\"\"a\n\\\"\"\" still in\nb\"\"\" # c\nnext", &["next"]),
            ("\"\"\"a\\\n  b\"\"\"\nnext", &["next"]),
            // A literal multi-line string, where `\` escapes nothing.
            ("'''\n[tools]\n\\'''\nnext", &["next"]),
            // Up to two quotes before the closing ones belong to the string.
            ("\"\"\"a\"\"\"\"\"\nnext", &["next"]),
            ("'''a''''\nnext", &["next"]),
            // Multi-line strings in an array, each holding the other kind.
            (
                "[\n  '''\n  ]\n  ''', \"\"\"x\n'''\n\"\"\",\n]\nnext",
                &["next"],
            ),
            // CRLF line endings.
            ("\"\"\"\r\n[tools]\r\n\"\"\"\r\nnext", &["next"]),
            // The last line of the text.
            ("\"\"\"\n\"\"\"", &[]),
        ];
        for &(case, rest) in cases {
            assert_eq!(after_value(case), Some(rest.to_vec()), "{case:?}");
        }
    }

    #[test]
    fn step_over_value_gives_none_where_it_cannot_tell_the_end() {
        let cases = [
            // Left open at the end of the text.
            "\"\"\"\n[tools]\nnode = \"1\"",
            "'''a''",
            "\"\"\"a\\\"\"\"",
            "[\n\"a\",",
            // A single-line string left unterminated.
            "\"20",
            "[\n\"a,\n]",
            // A bracket closed that was never opened.
            "\"20\" ]",
            "[\n]]\n",
        ];
        for case in cases {
            assert_eq!(after_value(case), None, "{case:?}");
        }
    }

    #[test]
    fn code_of_still_rejects_a_multi_line_string() {
        assert_eq!(code_of("x = \"\"\"a\"\"\""), None);
        assert_eq!(code_of("x = '''"), None);
        assert_eq!(code_of("x = \"'''\" # '''"), Some(("x = \"'''\" ", 0)));
    }

    #[test]
    fn string_array_reads_every_supported_form() {
        let cases: &[(&str, &[&str], &str)] = &[
            // One line.
            ("[]", &[], ""),
            ("[\"20\"]", &["20"], ""),
            ("[\"20\", '18']", &["20", "18"], ""),
            ("[ \"a#b\" ,\"[c]\" ] # rest", &["a#b", "[c]"], " # rest"),
            ("[\"1.\\u0037\\u0035\"]", &["1.75"], ""),
            // A trailing comma.
            ("[\"20\",]", &["20"], ""),
            ("[\"20\", \"18\" , ]", &["20", "18"], ""),
            // Several lines, with comments and blank lines.
            ("[\n  \"20\",\n  \"18\"\n]", &["20", "18"], ""),
            (
                "[ # node\n\n  \"20\", # current\n  '18', # LTS\n] , x",
                &["20", "18"],
                " , x",
            ),
            ("[\r\n  \"20\",\r\n]\r\n", &["20"], "\r\n"),
            ("[\n# only a comment\n]", &[], ""),
        ];
        for &(case, elements, rest) in cases {
            let elements = elements.iter().map(|e| e.to_string()).collect();
            assert_eq!(string_array(case), Some((elements, rest)), "{case:?}");
        }
    }

    #[test]
    fn string_array_gives_none_for_what_it_cannot_read() {
        let cases = [
            // Not an array.
            "",
            "\"20\"",
            "{ version = \"20\" }",
            // An element that is not a single-line string.
            "[20]",
            "[true]",
            "[\"20\", 18]",
            "[{ version = \"20\" }]",
            "[[\"20\"]]",
            "[\"\"\"20\"\"\"]",
            "['''20''']",
            "[\"2\n0\"]",
            "['2\n0']",
            "[\"\\q\"]",
            // Commas out of place.
            "[,]",
            "[\"20\",,]",
            "[\"20\" \"18\"]",
            // Left unclosed.
            "[",
            "[\"20\"",
            "[\"20\",\n",
            "[\"20\" # ]",
            "[\"20",
        ];
        for case in cases {
            assert_eq!(string_array(case), None, "{case:?}");
        }
    }
}
