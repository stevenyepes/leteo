//! The parser for a `mise.toml` or `.mise.toml` file.

use std::collections::BTreeSet;

use super::is_valid_token;
use crate::adapters::toml_subset::{
    checked_depth, code_of, key, step_over_value, string, string_array,
};
use crate::domain::{canonical_tool, Pin};

/// The table mise reads its pins from.
const TABLE: &str = "tools";

/// The prefixes of a version that names a source or a rule, not a version.
const NOT_A_VERSION: [&str; 4] = ["ref:", "path:", "prefix:", "sub-"];

/// The table a line is in.
#[derive(Clone, Copy, PartialEq)]
enum Table {
    /// Before the first header.
    Top,
    /// `[tools]`.
    Tools,
    /// Any other table.
    Other,
}

/// The pins in the text of a `mise.toml` or `.mise.toml` file, in the order
/// the file writes them.
///
/// It reads a subset of TOML, by hand, because `leteo-core` depends on
/// `serde` only. Pins are read only under a `[tools]` header (spaces inside
/// the brackets allowed); any other `[x]` or `[[x]]` header ends the table.
/// `#` comments, whole-line or trailing, blank lines, whitespace around `=`
/// and `\r\n` line endings are skipped. Inside `[tools]`, each key is a
/// tool, bare or quoted (`"npm:prettier"`), by its [`canonical_tool`] name
/// (`"core:node"` is `node`):
///
/// - a basic string `"…"`, with the escapes `\"`, `\\`, `\n`, `\t` and
///   `\uXXXX`, or a literal string `'…'`, gives one [`Pin::Version`], kept
///   as written;
/// - an array of such strings, on one line or several, with `#` comments
///   between its elements and a trailing comma allowed, gives a
///   [`Pin::Version`] for each;
/// - a version that is an invalid token, or starts with `ref:`, `path:`,
///   `prefix:` or `sub-…:` (a source or a rule, not a version), gives a
///   [`Pin::Unknown`] for the tool instead;
/// - any other value (an inline table, a number, a boolean, a date, an
///   empty array, an array holding anything but strings), a dotted key
///   (`node.version`), a key set before in `[tools]`, text after the value,
///   or a line with no `=` gives one [`Pin::Unknown`] for the tool, and the
///   versions read for the key before are kept;
/// - an invalid tool token, or a line with no key, gives one
///   [`Pin::Unknown`] for any tool.
///
/// Every other table is skipped, its values stepped over even when they
/// hold a `"""…"""` or `'''…'''` multi-line string, so no line inside one
/// is read as TOML. Outside `[tools]`, these still name tools:
///
/// - a `[tools.<k>]`, `[tools."<k>"]` or `[[tools.<k>]]` header gives a
///   [`Pin::Unknown`] for `k`, and its table is skipped;
/// - before the first header, a dotted `tools.<k> = …` key gives a
///   [`Pin::Unknown`] for `k`;
/// - a `[[tools]]` header, or a `tools = …` key before the first header,
///   gives a [`Pin::Unknown`] for any tool, and its value is skipped.
///
/// Parsing goes on with the next line after each of these. When it cannot
/// tell where a line or value ends (an unterminated string, unbalanced
/// brackets, or, inside `[tools]`, a multi-line string), or reads a line
/// outside `[tools]` that is neither a header nor `key = value`, it gives a
/// [`Pin::Unknown`] for the tool when it knows the key, then one for any
/// tool, and stops, keeping the pins it read before.
///
/// A valid token is non-empty and holds no whitespace, no unsafe display
/// character and no U+FFFD.
pub fn parse(text: &str) -> Vec<Pin> {
    let mut pins = Vec::new();
    if read(text, &mut pins).is_none() {
        pins.push(Pin::Unknown { tool: None });
    }
    pins
}

/// Reads the pins in `text` into `pins`. `None` when it had to stop.
fn read(text: &str, pins: &mut Vec<Pin>) -> Option<()> {
    let mut table = Table::Top;
    let mut keys = BTreeSet::new();
    let mut lines = text.lines();
    while let Some(raw) = lines.next() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let (code, _) = code_of(line)?;
            table = header(code.trim(), pins)?;
        } else if table == Table::Tools {
            let tool = tool_of(line);
            let entry =
                code_of(line).and_then(|(code, delta)| whole_entry(code, delta, &mut lines));
            let Some(entry) = entry else {
                pins.extend(tool.map(unknown));
                return None;
            };
            let Some(tool) = tool else {
                pins.push(Pin::Unknown { tool: None });
                continue;
            };
            match versions(&entry, &mut keys) {
                Some(versions) => pins.extend(versions.into_iter().map(|version| {
                    if is_version(&version) {
                        Pin::Version {
                            tool: tool.clone(),
                            version,
                        }
                    } else {
                        unknown(tool.clone())
                    }
                })),
                None => pins.push(unknown(tool)),
            }
        } else {
            let (parts, rest) = key(line)?;
            let value = rest.strip_prefix('=')?;
            if table == Table::Top && is_under_tools(&parts) {
                pins.push(unknown_in_tools(&parts));
            }
            step_over_value(value, &mut lines)?;
        }
    }
    Some(())
}

/// The table the header `line` starts, pushing to `pins` the unknown pin a
/// header under `tools` other than `[tools]` itself gives. `None` for a
/// header the subset does not read.
fn header(line: &str, pins: &mut Vec<Pin>) -> Option<Table> {
    let (parts, array) = match line.strip_prefix("[[") {
        Some(rest) => {
            let (parts, rest) = key(rest)?;
            (rest == "]]").then_some((parts, true))?
        }
        None => {
            let (parts, rest) = key(line.strip_prefix('[')?)?;
            (rest == "]").then_some((parts, false))?
        }
    };
    if !is_under_tools(&parts) {
        return Some(Table::Other);
    }
    if parts.len() == 1 && !array {
        return Some(Table::Tools);
    }
    pins.push(unknown_in_tools(&parts));
    Some(Table::Other)
}

/// Whether a key or header, as its dotted `parts`, starts with `tools`.
fn is_under_tools(parts: &[String]) -> bool {
    parts.first().is_some_and(|first| first == TABLE)
}

/// The unknown pin for a key or header whose `parts` start with `tools`:
/// for the tool its second part names, or for any tool when it names none.
fn unknown_in_tools(parts: &[String]) -> Pin {
    Pin::Unknown {
        tool: parts.get(1).and_then(|name| tool_named(name)),
    }
}

/// The tool a `[tools]` entry is for: the first part of its key, by its
/// [`canonical_tool`] name. `None` when there is no key or the name is not
/// a valid token.
fn tool_of(line: &str) -> Option<String> {
    let (parts, _) = key(line)?;
    tool_named(parts.first()?)
}

/// The tool `name` names, by its [`canonical_tool`] name. `None` when that
/// is not a valid token.
fn tool_named(name: &str) -> Option<String> {
    let tool = canonical_tool(name);
    is_valid_token(&tool).then_some(tool)
}

/// `line`, which leaves `delta` brackets open, joined to the lines after it
/// up to the one that closes them, each without its comment. `None` when
/// they never close or close more than they open, or when a line holds a
/// string the subset does not read.
fn whole_entry<'a>(
    line: &str,
    delta: i32,
    lines: &mut impl Iterator<Item = &'a str>,
) -> Option<String> {
    let mut depth = checked_depth(delta)?;
    let mut entry = line.to_owned();
    while depth > 0 {
        let (code, delta) = code_of(lines.next()?)?;
        depth = checked_depth(depth + delta)?;
        entry.push('\n');
        entry.push_str(code);
    }
    Some(entry)
}

/// The versions a `[tools]` entry gives its tool: one for a string, one per
/// element for a non-empty array of strings. Adds the first part of its key
/// to `keys`. `None` for a key already in `keys`, a dotted key, a line with
/// no `=`, any other value, or text after the value.
fn versions(entry: &str, keys: &mut BTreeSet<String>) -> Option<Vec<String>> {
    let (parts, rest) = key(entry)?;
    let (first, dotted) = parts.split_first()?;
    if !keys.insert(first.clone()) || !dotted.is_empty() {
        return None;
    }
    let value = rest.strip_prefix('=')?.trim_start();
    let (versions, rest) = if value.starts_with('[') {
        string_array(value)?
    } else {
        let (version, rest) = string(value)?;
        (vec![version], rest)
    };
    (rest.trim().is_empty() && !versions.is_empty()).then_some(versions)
}

/// Whether `version`, as written in `[tools]`, names a version: a valid
/// token that is not a source or a rule (`ref:`, `path:`, `prefix:`,
/// `sub-…:`).
fn is_version(version: &str) -> bool {
    is_valid_token(version)
        // `sub-` names a rule only with a `:` after it, as in `sub-1:latest`.
        && !NOT_A_VERSION
            .iter()
            .any(|prefix| version.starts_with(prefix) && version.contains(':'))
}

/// An unknown pin for `tool`.
fn unknown(tool: String) -> Pin {
    Pin::Unknown { tool: Some(tool) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOLS: &str = include_str!("../fixtures/pins/mise-tools.toml.txt");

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
    fn parse_reads_the_commented_tools_fixture() {
        assert_eq!(
            parse(TOOLS),
            [
                version("node", "20.11.0"),
                version("node", "18.19.1"),
                version("python", "3.12.1"),
                version("npm:prettier", "3.2.5"),
                version("go", "1.22.0"),
                version("go", "1.21.6"),
            ]
        );
    }

    #[test]
    fn parse_reads_every_supported_form() {
        let cases: &[(&str, &[Pin])] = &[
            // No tools table, or an empty one.
            ("", &[]),
            ("# only a comment\n\n", &[]),
            ("[tools]\n", &[]),
            ("[env]\nnode = \"20\"", &[]),
            ("node = \"20\"", &[]),
            // A basic or literal string.
            ("[tools]\nnode = \"20.11.0\"", &[version("node", "20.11.0")]),
            ("[tools]\nnode='lts'", &[version("node", "lts")]),
            ("[tools]\nnode = \"2\\u0030\"", &[version("node", "20")]),
            ("[tools]\nnode = \"a#b\" # c", &[version("node", "a#b")]),
            // Quoted keys, and the canonical tool name.
            (
                "[tools]\n\"npm:prettier\" = \"3\"\n'cargo:ripgrep' = \"14\"",
                &[version("npm:prettier", "3"), version("cargo:ripgrep", "14")],
            ),
            (
                "[tools]\n\"core:node\" = \"20\"\nnodejs = \"18\"\ngolang = \"1.22\"",
                &[version("node", "20"), version("node", "18"), version("go", "1.22")],
            ),
            // An array on one line, with or without a trailing comma.
            (
                "[tools]\nnode = [\"20\", '18']",
                &[version("node", "20"), version("node", "18")],
            ),
            ("[tools]\nnode = [ \"20\" , ]", &[version("node", "20")]),
            // An array over several lines, with comments and a trailing comma.
            (
                "[tools]\nnode = [ # both\n  \"20\", # current\n\n  \"18\",\n]\npython = \"3.12\"",
                &[version("node", "20"), version("node", "18"), version("python", "3.12")],
            ),
            // Spaces inside the header brackets, and a quoted header.
            ("[ tools ] # pins\nnode = \"20\"", &[version("node", "20")]),
            ("[\"tools\"]\nnode = \"20\"", &[version("node", "20")]),
            // CRLF line endings.
            (
                "# mise\r\n[tools]\r\nnode = [\r\n  \"20\",\r\n]\r\ngo = '1.22' # pinned\r\n",
                &[version("node", "20"), version("go", "1.22")],
            ),
            // Other tables, before and after, and their multi-line values.
            (
                "[env]\nnode = \"0\"\nX = [\n  \"[tools]\",\n]\n[tools]\nnode = \"20\"\n[settings]\nnode = \"0\"",
                &[version("node", "20")],
            ),
            ("[tools]\nnode = \"20\"\n[[tasks]]\nnode = \"0\"", &[version("node", "20")]),
            // Multi-line strings in other tables, before the first header too.
            (
                "description = '''\n[tools]\n'''\n[tools]\nnode = \"20\"\n[env]\nX = \"\"\"\nnode = \"1\"\n\"\"\"",
                &[version("node", "20")],
            ),
            // `tools` keys in another table are not mise's.
            (
                "[env]\ntools = { node = \"1\" }\ntools.go = \"1\"\n[tools]\nnode = \"20\"",
                &[version("node", "20")],
            ),
            // The same tool under two different keys, or in two tables.
            (
                "[tools]\nnode = \"20\"\n\"core:node\" = \"18\"\n[env]\nnode = \"0\"",
                &[version("node", "20"), version("node", "18")],
            ),
            // A version that only looks like a rule.
            ("[tools]\nnode = \"sub-1\"", &[version("node", "sub-1")]),
        ];
        for &(case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }

    #[test]
    fn parse_gives_a_tool_unknown_for_an_inline_table() {
        assert_eq!(
            parse(
                "[tools]\ngo = \"1.22\"\nnode = { version = \"20\", postinstall = \"x\" }\npython = [\"3.12\", \"3.11\"]"
            ),
            [
                version("go", "1.22"),
                unknown(Some("node")),
                version("python", "3.12"),
                version("python", "3.11"),
            ]
        );
    }

    #[test]
    fn parse_gives_a_tool_unknown_for_a_tools_sub_table() {
        assert_eq!(
            parse(
                "[tools]\ngo = \"1.22\"\n\n[tools.node]\nversion = \"20\"\npython = \"0\"\n\n[tools]\npython = \"3.12\""
            ),
            [
                version("go", "1.22"),
                unknown(Some("node")),
                version("python", "3.12"),
            ]
        );
    }

    #[test]
    fn parse_gives_a_tool_unknown_for_a_number_or_a_boolean() {
        assert_eq!(
            parse("[tools]\ngo = \"1.22\"\nnode = 20\nruby = true\npython = \"3.12\""),
            [
                version("go", "1.22"),
                unknown(Some("node")),
                unknown(Some("ruby")),
                version("python", "3.12"),
            ]
        );
    }

    #[test]
    fn parse_gives_a_tool_unknown_for_an_array_with_a_non_string_element() {
        assert_eq!(
            parse("[tools]\ngo = \"1.22\"\nnode = [\"20\", 18]\npython = [\"3.12\"]"),
            [
                version("go", "1.22"),
                unknown(Some("node")),
                version("python", "3.12"),
            ]
        );
    }

    #[test]
    fn parse_steps_over_a_multi_line_run_in_tasks() {
        let tasks = "[tasks.build]\nrun = \"\"\"\n[tools]\nnode = \"1\"\n\"\"\"\n";
        let tools = "[tools]\nnode = \"20\"\ngo = [\"1.22\"]\n";
        for text in [format!("{tasks}{tools}"), format!("{tools}{tasks}")] {
            assert_eq!(
                parse(&text),
                [version("node", "20"), version("go", "1.22")],
                "{text:?}"
            );
        }
        // A literal one, on one line, with a trailing comment.
        assert_eq!(
            parse("[tasks]\nlint = { run = '''\n[tools]''' } # x\n[tools]\nnode = \"20\""),
            [version("node", "20")]
        );
    }

    #[test]
    fn parse_stops_at_a_multi_line_string_in_tools() {
        assert_eq!(
            parse("[tools]\ngo = \"1.22\"\nnode = \"\"\"\n20\n\"\"\"\npython = \"3.12\""),
            [version("go", "1.22"), unknown(Some("node")), unknown(None)]
        );
    }

    #[test]
    fn parse_gives_a_tool_unknown_for_a_tools_key_outside_tools() {
        let cases: &[(&str, &[Pin])] = &[
            // A sub-table under `tools`, bare or quoted, or an array of them.
            (
                "[tools]\npython = \"3.12\"\n[tools.node]\nversion = \"20\"\ngo = \"1\"",
                &[version("python", "3.12"), unknown(Some("node"))],
            ),
            (
                "[ tools . \"core:node\" ] # node\nversion = \"20\"\n[tools]\npython = \"3.12\"",
                &[unknown(Some("node")), version("python", "3.12")],
            ),
            (
                "[tools.\"npm:prettier\".x]\n[tools]\npython = \"3.12\"",
                &[unknown(Some("npm:prettier")), version("python", "3.12")],
            ),
            (
                "[[tools.node]]\nversion = \"20\"\n[tools]\npython = \"3.12\"",
                &[unknown(Some("node")), version("python", "3.12")],
            ),
            // A dotted `tools` key before the first header.
            (
                "tools.node = \"20\"\n[tools]\npython = \"3.12\"",
                &[unknown(Some("node")), version("python", "3.12")],
            ),
            (
                "tools.\"core:node\".version = [\n  \"20\",\n]\n[tools]\npython = \"3.12\"",
                &[unknown(Some("node")), version("python", "3.12")],
            ),
            // Under `tools`, a name that is not a valid tool token.
            (
                "[tools.\"no de\"]\n[tools]\npython = \"3.12\"",
                &[unknown(None), version("python", "3.12")],
            ),
            // All of `tools`, as one value or an array of tables.
            (
                "tools = { node = \"20\" }\n[tools]\npython = \"3.12\"",
                &[unknown(None), version("python", "3.12")],
            ),
            (
                "\"tools\" = { node = \"\"\"\n20\"\"\" }\n[tools]\npython = \"3.12\"",
                &[unknown(None), version("python", "3.12")],
            ),
            (
                "[tools]\npython = \"3.12\"\n[[tools]]\nnode = \"20\"",
                &[version("python", "3.12"), unknown(None)],
            ),
        ];
        for &(case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }

    #[test]
    fn parse_gives_a_tool_unknown_for_a_key_set_twice() {
        let cases = [
            "[tools]\nnode = \"20\"\nnode = \"18\"\npython = \"3.12\"",
            "[tools]\nnode = \"20\"\n\"node\" = [\"18\"]\npython = \"3.12\"",
            "[tools]\nnode = \"20\"\n[env]\n[tools]\nnode = \"18\"\npython = \"3.12\"",
            "[tools]\nnode = \"20\"\nnode.version = \"18\"\npython = \"3.12\"",
        ];
        for case in cases {
            assert_eq!(
                parse(case),
                [
                    version("node", "20"),
                    unknown(Some("node")),
                    version("python", "3.12")
                ],
                "{case:?}"
            );
        }
    }

    #[test]
    fn parse_gives_a_tool_unknown_and_goes_on_for_any_other_value() {
        let cases = [
            // Not a string or an array of strings.
            "[tools]\nnode = 20\npython = \"3.12\"",
            "[tools]\nnode = 20.11\npython = \"3.12\"",
            "[tools]\nnode = true\npython = \"3.12\"",
            "[tools]\nnode = 2024-01-01\npython = \"3.12\"",
            "[tools]\nnode = { version = \"20\" }\npython = \"3.12\"",
            "[tools]\nnode = [\"20\", 18]\npython = \"3.12\"",
            "[tools]\nnode = [\"20\", false]\npython = \"3.12\"",
            "[tools]\nnode = [\n  { version = \"20\" },\n]\npython = \"3.12\"",
            "[tools]\nnode = []\npython = \"3.12\"",
            "[tools]\nnode = [\n  # none yet\n]\npython = \"3.12\"",
            // A dotted key.
            "[tools]\nnode.version = \"20\"\npython = \"3.12\"",
            // A source or a rule, not a version.
            "[tools]\nnode = \"ref:main\"\npython = \"3.12\"",
            "[tools]\nnode = \"path:~/src/node\"\npython = \"3.12\"",
            "[tools]\nnode = [\"prefix:20\"]\npython = \"3.12\"",
            "[tools]\nnode = 'sub-1:latest'\npython = \"3.12\"",
            // Text after the value, or no value.
            "[tools]\nnode = \"20\" \"18\"\npython = \"3.12\"",
            "[tools]\nnode = [\"20\"] x\npython = \"3.12\"",
            "[tools]\nnode\npython = \"3.12\"",
            "[tools]\nnode = \npython = \"3.12\"",
            // An invalid version token.
            "[tools]\nnode = \"\"\npython = \"3.12\"",
            "[tools]\nnode = \"20 11\"\npython = \"3.12\"",
            "[tools]\nnode = \"20\\u202e\"\npython = \"3.12\"",
            "[tools]\nnode = \"20\u{FFFD}\"\npython = \"3.12\"",
        ];
        for case in cases {
            assert_eq!(
                parse(case),
                [unknown(Some("node")), version("python", "3.12")],
                "{case:?}"
            );
        }
        // Each invalid element of an array is one unknown.
        assert_eq!(
            parse("[tools]\nnode = [\"20\", \"\", \"18\"]"),
            [
                version("node", "20"),
                unknown(Some("node")),
                version("node", "18")
            ]
        );
    }

    #[test]
    fn parse_gives_an_any_tool_unknown_and_goes_on_for_an_unknown_tool() {
        let cases = [
            "[tools]\n\"\" = \"1\"\npython = \"3.12\"",
            "[tools]\n\"no de\" = \"1\"\npython = \"3.12\"",
            "[tools]\n\"node\\u202e\" = \"1\"\npython = \"3.12\"",
            "[tools]\n= \"1\"\npython = \"3.12\"",
        ];
        for case in cases {
            assert_eq!(
                parse(case),
                [unknown(None), version("python", "3.12")],
                "{case:?}"
            );
        }
    }

    #[test]
    fn parse_stops_where_it_cannot_tell_the_line_end() {
        let cases: &[(&str, &[Pin])] = &[
            // Inside `[tools]`, with the key known: the pins before are kept.
            (
                "[tools]\ngo = \"1.22\"\nnode = \"20\npython = \"3.12\"",
                &[version("go", "1.22"), unknown(Some("node")), unknown(None)],
            ),
            (
                "[tools]\ngo = \"1.22\"\nnode = \"\"\"\n20\n\"\"\"\npython = \"3.12\"",
                &[version("go", "1.22"), unknown(Some("node")), unknown(None)],
            ),
            (
                "[tools]\nnode = '''20'''\npython = \"3.12\"",
                &[unknown(Some("node")), unknown(None)],
            ),
            (
                "[tools]\nnode = [\n  \"20\",\n  '''18''',\n]\npython = \"3.12\"",
                &[unknown(Some("node")), unknown(None)],
            ),
            (
                "[tools]\nnode = [\"20\"\npython = \"3.12\"",
                &[unknown(Some("node")), unknown(None)],
            ),
            (
                "[tools]\nnode = \"20\"]\npython = \"3.12\"",
                &[unknown(Some("node")), unknown(None)],
            ),
            // Inside `[tools]`, with no key.
            ("[tools]\n\"node = 20\npython = \"3.12\"", &[unknown(None)]),
            // A header the subset does not read.
            ("[tools\nnode = \"20\"", &[unknown(None)]),
            ("[tools] x\nnode = \"20\"", &[unknown(None)]),
            ("\u{FEFF}[tools]\nnode = \"20\"", &[unknown(None)]),
            // Outside `[tools]`.
            ("[env]\nX = [\n[tools]\nnode = \"20\"", &[unknown(None)]),
            (
                "[tools]\ngo = \"1.22\"\n[tasks]\nrun = \"\"\"\n[tools]\nnode = \"20\"",
                &[version("go", "1.22"), unknown(None)],
            ),
            ("[env]\nX = \"20\nY = \"1\"", &[unknown(None)]),
            (
                "[env]\nX = \"20\" ]\n[tools]\nnode = \"20\"",
                &[unknown(None)],
            ),
            ("[env]\nX\n[tools]\nnode = \"20\"", &[unknown(None)]),
            // Outside `[tools]`, with a tool known from a `tools` key.
            (
                "tools.node = { version = \"20\"\n[tools]\npython = \"3.12\"",
                &[unknown(Some("node")), unknown(None)],
            ),
        ];
        for &(case, expected) in cases {
            assert_eq!(parse(case), expected, "{case:?}");
        }
    }
}
