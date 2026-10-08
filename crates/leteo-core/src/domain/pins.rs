use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::is_unsafe_display_char;

/// One thing a pin file says about a tool.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pin {
    /// The file pins `version` of `tool`, as written (canonical tool name).
    Version {
        /// The tool, by its [`canonical_tool`] name.
        tool: String,
        /// The version as the file writes it: trimmed, never normalised.
        version: String,
    },
    /// The file says something about `tool` this parser could not read.
    Unknown {
        /// The tool the unreadable pin is for. `None`: it could not even tell
        /// which tool (an any-tool unknown).
        tool: Option<String>,
    },
}

/// (tool, version) → the projects that pin it, for one Scan of one Volume.
///
/// Serialises with string keys only. JSON maps cannot have tuple keys, and
/// serde_json would fail the whole `start_scan` reply. The fields are private,
/// so every tool name in it is canonical and every set stays sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinIndex {
    /// tool → version → project paths.
    pinned: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// tool → project paths holding a pin for it that could not be read.
    unknown: BTreeMap<String, BTreeSet<String>>,
    /// Project paths holding a pin file whose tool could not be told.
    unknown_any_tool: BTreeSet<String>,
}

/// What the index says about one (tool, version).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinStatus<'a> {
    /// These projects pin it.
    Pinned(&'a BTreeSet<String>),
    /// No project is known to pin it, but some pin could not be read, so it
    /// may be pinned.
    Unknown,
    /// No project on this Volume pins it, and no pin was unreadable.
    Unpinned,
}

impl PinIndex {
    /// Records `pins` as held by the project at `project`.
    ///
    /// Tool names are stored by their [`canonical_tool`] name. A path that is
    /// not UTF-8, or that holds an unsafe display character, is stored in its
    /// lossy form with each unsafe character replaced by U+FFFD. Its pins
    /// still count, so they keep suppressing flags: the path is display-only,
    /// and nothing acts on it. Inserting no pins is a no-op.
    pub fn insert(&mut self, project: &Path, pins: impl IntoIterator<Item = Pin>) {
        let mut pins = pins.into_iter().peekable();
        if pins.peek().is_none() {
            return;
        }
        let project = display_path(project);
        for pin in pins {
            match pin {
                Pin::Version { tool, version } => {
                    self.pinned
                        .entry(canonical_tool(&tool))
                        .or_default()
                        .entry(version)
                        .or_default()
                        .insert(project.clone());
                }
                Pin::Unknown { tool: Some(tool) } => {
                    self.unknown
                        .entry(canonical_tool(&tool))
                        .or_default()
                        .insert(project.clone());
                }
                Pin::Unknown { tool: None } => {
                    self.unknown_any_tool.insert(project.clone());
                }
            }
        }
    }

    /// What the index says about `version` of `tool`, with `tool`
    /// canonicalised and `version` matched exactly as written.
    ///
    /// [`PinStatus::Pinned`] when a project pins the pair; otherwise
    /// [`PinStatus::Unknown`] when a pin for `tool`, or any any-tool pin,
    /// could not be read; otherwise [`PinStatus::Unpinned`].
    pub fn status(&self, tool: &str, version: &str) -> PinStatus<'_> {
        let tool = canonical_tool(tool);
        if let Some(projects) = self
            .pinned
            .get(&tool)
            .and_then(|versions| versions.get(version))
            .filter(|projects| !projects.is_empty())
        {
            return PinStatus::Pinned(projects);
        }
        let tool_unknown = self
            .unknown
            .get(&tool)
            .is_some_and(|projects| !projects.is_empty());
        if tool_unknown || !self.unknown_any_tool.is_empty() {
            PinStatus::Unknown
        } else {
            PinStatus::Unpinned
        }
    }

    /// tool → version → the project paths that pin it.
    pub fn pinned(&self) -> &BTreeMap<String, BTreeMap<String, BTreeSet<String>>> {
        &self.pinned
    }

    /// tool → the project paths holding a pin for it that could not be read.
    pub fn unknown(&self) -> &BTreeMap<String, BTreeSet<String>> {
        &self.unknown
    }

    /// The project paths holding a pin file whose tool could not be told.
    pub fn unknown_any_tool(&self) -> &BTreeSet<String> {
        &self.unknown_any_tool
    }
}

/// The one name a tool is indexed under, whichever alias a pin file used.
///
/// The alias table:
/// - `nodejs` → `node`;
/// - `golang` → `go`;
/// - `core:<x>` (mise's core-plugin prefix) → `canonical_tool(x)`.
///
/// Every other name is returned unchanged, with no case folding.
pub fn canonical_tool(name: &str) -> String {
    match name {
        "nodejs" => "node".to_owned(),
        "golang" => "go".to_owned(),
        _ => match name.strip_prefix("core:") {
            Some(rest) => canonical_tool(rest),
            None => name.to_owned(),
        },
    }
}

/// `path` as a display-only string: lossy when it is not UTF-8, and with each
/// [`is_unsafe_display_char`] replaced by U+FFFD.
fn display_path(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| {
            if is_unsafe_display_char(c) {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn paths(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn canonical_tool_resolves_the_alias_table_only() {
        let cases = [
            // The aliases.
            ("nodejs", "node"),
            ("golang", "go"),
            // mise's core-plugin prefix, then the alias table again.
            ("core:node", "node"),
            ("core:nodejs", "node"),
            ("core:golang", "go"),
            ("core:python", "python"),
            // Everything else unchanged, case included.
            ("node", "node"),
            ("NodeJS", "NodeJS"),
            ("npm:prettier", "npm:prettier"),
            ("java", "java"),
        ];
        for (name, want) in cases {
            assert_eq!(canonical_tool(name), want, "{name}");
        }
    }

    #[test]
    fn pinned_pair_carries_its_project_set() {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/u/a"), [version("node", "20.11.0")]);
        index.insert(Path::new("/home/u/b"), [version("node", "20.11.0")]);
        let want = paths(&["/home/u/a", "/home/u/b"]);
        assert_eq!(index.status("node", "20.11.0"), PinStatus::Pinned(&want));
    }

    #[test]
    fn pinned_wins_over_unknown() {
        let mut index = PinIndex::default();
        index.insert(
            Path::new("/home/u/a"),
            [version("node", "20"), unknown(Some("node")), unknown(None)],
        );
        let want = paths(&["/home/u/a"]);
        assert_eq!(index.status("node", "20"), PinStatus::Pinned(&want));
    }

    #[test]
    fn a_per_tool_unknown_gives_unknown_never_unpinned() {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/u/a"), [version("node", "20")]);
        index.insert(Path::new("/home/u/b"), [unknown(Some("node"))]);
        assert_eq!(index.status("node", "18"), PinStatus::Unknown);
        // Another tool's unknown does not affect `python`.
        assert_eq!(index.status("python", "3.12"), PinStatus::Unpinned);
    }

    #[test]
    fn any_any_tool_unknown_gives_unknown_for_every_tool() {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/u/a"), [version("node", "20")]);
        index.insert(Path::new("/home/u/d"), [unknown(None)]);
        assert_eq!(index.status("node", "18"), PinStatus::Unknown);
        assert_eq!(index.status("python", "3.12"), PinStatus::Unknown);
    }

    #[test]
    fn unpinned_only_when_no_unknown_exists() {
        let mut index = PinIndex::default();
        assert_eq!(index.status("node", "20"), PinStatus::Unpinned);
        index.insert(Path::new("/home/u/a"), [version("node", "20")]);
        assert_eq!(index.status("node", "18"), PinStatus::Unpinned);
        assert_eq!(index.status("rust", "stable"), PinStatus::Unpinned);
    }

    #[test]
    fn versions_match_as_written() {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/u/a"), [version("node", "v20.11.0")]);
        assert_eq!(index.status("node", "20.11.0"), PinStatus::Unpinned);
        assert!(matches!(
            index.status("node", "v20.11.0"),
            PinStatus::Pinned(_)
        ));
    }

    #[test]
    fn canonicalises_on_insert_and_on_query() {
        let mut index = PinIndex::default();
        index.insert(
            Path::new("/home/u/a"),
            [version("nodejs", "20"), unknown(Some("golang"))],
        );
        let want = paths(&["/home/u/a"]);
        assert_eq!(index.status("node", "20"), PinStatus::Pinned(&want));
        assert_eq!(index.status("core:nodejs", "20"), PinStatus::Pinned(&want));
        assert_eq!(index.status("go", "1.22"), PinStatus::Unknown);
        assert_eq!(index.status("golang", "1.22"), PinStatus::Unknown);
        assert!(index.pinned().contains_key("node"));
        assert!(!index.pinned().contains_key("nodejs"));
        assert!(index.unknown().contains_key("go"));
        assert!(!index.unknown().contains_key("golang"));
    }

    #[test]
    fn repeated_inserts_merge_and_stay_sorted() {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/u/c"), [version("node", "20")]);
        index.insert(
            Path::new("/home/u/a"),
            [version("node", "20"), version("node", "18")],
        );
        index.insert(Path::new("/home/u/b"), [version("python", "3.12")]);
        index.insert(Path::new("/home/u/a"), [version("node", "20")]);
        index.insert(Path::new("/home/u/z"), [unknown(Some("ruby"))]);
        index.insert(Path::new("/home/u/y"), [unknown(Some("ruby"))]);

        let tools: Vec<_> = index.pinned().keys().map(String::as_str).collect();
        assert_eq!(tools, ["node", "python"]);
        let node = &index.pinned()["node"];
        let versions: Vec<_> = node.keys().map(String::as_str).collect();
        assert_eq!(versions, ["18", "20"]);
        let projects: Vec<_> = node["20"].iter().map(String::as_str).collect();
        assert_eq!(projects, ["/home/u/a", "/home/u/c"]);
        let ruby: Vec<_> = index.unknown()["ruby"].iter().map(String::as_str).collect();
        assert_eq!(ruby, ["/home/u/y", "/home/u/z"]);
        assert!(index.unknown_any_tool().is_empty());
    }

    #[test]
    fn inserting_no_pins_is_a_no_op() {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/u/a"), []);
        assert_eq!(index, PinIndex::default());
    }

    #[test]
    fn an_unsafe_path_is_stored_sanitised_and_its_pins_still_count() {
        let mut index = PinIndex::default();
        index.insert(
            Path::new("/home/u/a\u{202E}b\nc"),
            [version("node", "20"), unknown(None)],
        );
        let want = paths(&["/home/u/a\u{FFFD}b\u{FFFD}c"]);
        assert_eq!(index.status("node", "20"), PinStatus::Pinned(&want));
        assert_eq!(index.unknown_any_tool(), &want);
        assert_eq!(index.status("python", "3.12"), PinStatus::Unknown);
    }

    #[test]
    fn serialises_to_the_exact_string_keyed_shape() {
        let mut index = PinIndex::default();
        index.insert(
            Path::new("/home/u/a"),
            [version("node", "20"), unknown(Some("ruby"))],
        );
        index.insert(Path::new("/home/u/b"), [version("node", "20")]);
        index.insert(Path::new("/home/u/d"), [unknown(None)]);
        assert_eq!(
            serde_json::to_value(&index).unwrap(),
            serde_json::json!({
                "pinned": { "node": { "20": ["/home/u/a", "/home/u/b"] } },
                "unknown": { "ruby": ["/home/u/a"] },
                "unknownAnyTool": ["/home/u/d"],
            })
        );
    }

    #[test]
    fn an_empty_index_serialises_to_empty_collections() {
        assert_eq!(
            serde_json::to_value(PinIndex::default()).unwrap(),
            serde_json::json!({ "pinned": {}, "unknown": {}, "unknownAnyTool": [] })
        );
    }
}
