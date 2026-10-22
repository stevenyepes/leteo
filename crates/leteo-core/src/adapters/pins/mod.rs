//! The parsers for toolchain pin files: the files in a project that say
//! which version of a tool it uses. Each parser turns a file's text into the
//! [`Pin`]s it holds, for the pin index (D15).
//!
//! Every parser is total: it never panics and never returns an error. It
//! never guesses either, so whatever it cannot read becomes a
//! [`Pin::Unknown`] for the tool when it can tell which, otherwise for any
//! tool. Tool names go through
//! [`canonical_tool`](crate::domain::canonical_tool), and versions are kept
//! as written.
//!
//! A valid token, for a tool or a version, is non-empty and holds no
//! whitespace, no unsafe display character and no U+FFFD (the mark of a
//! byte that was not UTF-8).
//!
//! The grammar of each format:
//!
//! - [`tool_versions`]: `.tool-versions` (asdf, and mise). One tool per
//!   line, followed by its versions; `#` comments, whole-line or trailing,
//!   and blank lines are skipped.
//! - [`mise_toml`]: `mise.toml` and `.mise.toml` (mise). A subset of TOML:
//!   under a `[tools]` header, each bare or quoted key is a tool, and its
//!   value a string or an array of strings, on one line or several, each
//!   one of its versions. Any other `[x]` or `[[x]]` header ends the table,
//!   and every other table is skipped. `#` comments, whole-line or
//!   trailing, and blank lines are skipped.
//! - [`nvmrc`]: `.nvmrc` (nvm, and fnm). Always `node`; the one word left
//!   once `#` comments, whole-line or trailing, and blank lines are skipped
//!   is its version.
//! - [`python_version`]: `.python-version` (pyenv). Always `python`; every
//!   word left once `#` comments, whole-line or trailing, and blank lines
//!   are skipped is one of its versions, so it may have several. This is
//!   more generous than pyenv, which takes only the first word of each line
//!   and skips only lines that start with `#`: `3.12.1 3.11.7` on one line
//!   indexes both, though pyenv uses only `3.12.1`. Over-reporting keeps a
//!   toolchain pinned, and never makes it look deletable.
//! - [`rust_toolchain`]: `rust-toolchain.toml` and the plain
//!   `rust-toolchain` (rustup). Always `rust`. The TOML form is a subset of
//!   TOML: the string `channel` of the `toolchain` table, under a
//!   `[toolchain]` header or at the top level, is its version, and every
//!   other key and table is skipped. The plain form is read as the TOML
//!   form when it starts with `[`; otherwise its one non-blank line is the
//!   version, with no comment syntax.
//! - [`sdkmanrc`]: `.sdkmanrc` (SDKMAN!). One `candidate=version` per line,
//!   split at the first `=` and each side trimmed; the candidate is the
//!   tool. `#` comments, whole-line or trailing, and blank lines are
//!   skipped.
//!
//! [`pins_of`] reads a directory's [`PIN_FILES`] from its
//! [`DirEvidence`], and never the disk. It strips one leading byte order
//! mark (U+FEFF) from a file's contents before its parser reads them, so a
//! file saved by a Windows editor reads like any other. A pin file it
//! cannot read whole gives an unknown rather than a guess, and rather than
//! nothing: a symlink or other non-regular entry, which a Scan never
//! follows; a regular file the walker could not read; and contents of
//! [`MAX_READ_BYTES`] or more, counting any byte order mark, which may have
//! been cut short.
//!
//! [`indexes_pins_at`] says whether a directory's pins are indexed at all:
//! not inside third-party code or a toolchain install tree (D123). The
//! toolchain detectors now claim each installed version directory (D230), and
//! a claimed directory's pins are never offered, so the install roots mostly
//! repeat that rule; they still cover what no detector claims.

pub mod mise_toml;
pub mod nvmrc;
pub mod python_version;
pub mod rust_toolchain;
pub mod sdkmanrc;
pub mod tool_versions;

use std::path::Path;

use crate::domain::{is_unsafe_display_char, DirEvidence, Entry, EntryKind, Pin, MAX_READ_BYTES};

/// The names of the pin files: every file the pin index reads, in the
/// order [`pins_of`] reads them. Taken from the formats `pins_of` parses,
/// where each name is written once.
pub const PIN_FILES: &[&str] = &format_names();

/// The name of each of the [`FORMATS`], in their order, computed at compile
/// time.
const fn format_names() -> [&'static str; FORMATS.len()] {
    let mut names = [""; FORMATS.len()];
    let mut i = 0;
    while i < FORMATS.len() {
        names[i] = FORMATS[i].name;
        i += 1;
    }
    names
}

/// The path components below which no pin file is indexed: trees of
/// third-party code, which a walk descends into but which are not the
/// user's projects (D123).
pub const THIRD_PARTY_DIRS: &[&str] = &["node_modules", "site-packages", "dist-packages", ".git"];

/// The toolchain install roots, relative to the home directory, at or below
/// which no pin file is indexed: what a version manager installed, not a
/// project of the user's (D123).
///
/// The toolchain detectors claim the version directories below most of these
/// (D230), so their pins are not offered anyway. The roots still drop the pins
/// of what is not claimed: the roots themselves and the directories between a
/// root and its versions, trees no pattern matches, such as
/// `.nvm/versions/io.js` or `go/pkg/mod`, and a disabled detector's tree.
pub const INSTALL_ROOTS: &[&str] = &[
    ".local/share/mise/installs",
    ".asdf/installs",
    ".nvm/versions",
    ".pyenv/versions",
    ".sdkman/candidates",
    "go/pkg/mod",
];

/// Whether the pins of the directory at `path` are indexed, with `home` as
/// the home directory (D123).
///
/// They are not when any component of `path` is one of the
/// [`THIRD_PARTY_DIRS`], or when `path` is at or below one of the
/// [`INSTALL_ROOTS`] under `home`. Both match whole components only, so
/// `.nvm/versions-old` is indexed. Only the pins are dropped: the walk still
/// descends into these trees and measures them.
pub fn indexes_pins_at(path: &Path, home: &Path) -> bool {
    let third_party = path
        .iter()
        .any(|name| THIRD_PARTY_DIRS.iter().any(|dir| name == *dir));
    let installed = INSTALL_ROOTS
        .iter()
        .any(|root| path.starts_with(home.join(root)));
    !third_party && !installed
}

/// One pin file format: its file name, its parser, and the tool an
/// unreadable file of it is for (`None`: any tool).
struct Format {
    name: &'static str,
    parse: fn(&str) -> Vec<Pin>,
    tool: Option<&'static str>,
}

/// Every pin file format, in [`PIN_FILES`] order: the one place their
/// names are written.
const FORMATS: [Format; 8] = [
    Format {
        name: ".tool-versions",
        parse: tool_versions::parse,
        tool: None,
    },
    Format {
        name: "mise.toml",
        parse: mise_toml::parse,
        tool: None,
    },
    Format {
        name: ".mise.toml",
        parse: mise_toml::parse,
        tool: None,
    },
    Format {
        name: ".nvmrc",
        parse: nvmrc::parse,
        tool: Some("node"),
    },
    Format {
        name: ".python-version",
        parse: python_version::parse,
        tool: Some("python"),
    },
    Format {
        name: "rust-toolchain.toml",
        parse: rust_toolchain::parse_toml,
        tool: Some("rust"),
    },
    Format {
        name: "rust-toolchain",
        parse: rust_toolchain::parse_plain,
        tool: Some("rust"),
    },
    Format {
        name: ".sdkmanrc",
        parse: sdkmanrc::parse,
        tool: None,
    },
];

/// The pins a directory holds: those of each of its [`PIN_FILES`], in
/// [`PIN_FILES`] order, each file's in the order its parser gives them.
/// The directory's entries are walked once.
///
/// For each name, the directory's entry by that name decides:
///
/// - a regular file whose contents are shorter than [`MAX_READ_BYTES`]
///   gives what its format's parser reads from them, once one leading
///   U+FEFF (a byte order mark) is stripped; the bound counts the mark;
/// - a regular file with no contents (the walker could not read it), or
///   with [`MAX_READ_BYTES`] or more bytes of contents (they may have been
///   cut short), gives one [`Pin::Unknown`];
/// - a symlink, or anything else that is not a regular file or a
///   directory, gives one [`Pin::Unknown`], and is never followed;
/// - a directory, or no entry, gives nothing.
///
/// The unknown is for the format's tool when it pins a single one
/// (`.nvmrc`: `node`, `.python-version`: `python`, `rust-toolchain` and
/// `rust-toolchain.toml`: `rust`), and for any tool otherwise
/// (`.tool-versions`, `mise.toml`, `.mise.toml` and `.sdkmanrc`).
pub fn pins_of(dir: &DirEvidence) -> Vec<Pin> {
    let mut found: [Option<&Entry>; FORMATS.len()] = [None; FORMATS.len()];
    for entry in &dir.entries {
        if let Some(i) = FORMATS.iter().position(|f| f.name == entry.name) {
            found[i].get_or_insert(entry);
        }
    }
    let mut pins = Vec::new();
    for (format, entry) in FORMATS.iter().zip(found) {
        let Some(entry) = entry else {
            continue;
        };
        let unknown = || Pin::Unknown {
            tool: format.tool.map(str::to_owned),
        };
        match entry.kind {
            EntryKind::Dir => {}
            EntryKind::File => match dir.content(format.name) {
                Some(text) if text.len() < MAX_READ_BYTES => {
                    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
                    pins.extend((format.parse)(text));
                }
                _ => pins.push(unknown()),
            },
            EntryKind::Symlink | EntryKind::Other => pins.push(unknown()),
        }
    }
    pins
}

/// Whether `token` is a valid tool or version token: non-empty, with no
/// whitespace, no unsafe display character and no U+FFFD.
pub(crate) fn is_valid_token(token: &str) -> bool {
    !token.is_empty()
        && !token.chars().any(|c| {
            c.is_whitespace() || is_unsafe_display_char(c) || c == char::REPLACEMENT_CHARACTER
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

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

    /// A directory with these entries, and these files' contents.
    fn dir(entries: &[(&str, EntryKind)], contents: &[(&str, &str)]) -> DirEvidence {
        DirEvidence {
            entries: entries
                .iter()
                .map(|(name, kind)| Entry {
                    name: (*name).to_owned(),
                    kind: *kind,
                })
                .collect(),
            contents: contents
                .iter()
                .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            ..DirEvidence::default()
        }
    }

    const HOME: &str = "/home/ana";

    fn indexed(path: &str) -> bool {
        indexes_pins_at(Path::new(path), Path::new(HOME))
    }

    #[test]
    fn pins_are_not_indexed_below_a_third_party_dir() {
        for name in THIRD_PARTY_DIRS {
            for path in [
                format!("{HOME}/proj/{name}"),
                format!("{HOME}/proj/{name}/dep"),
                format!("{HOME}/proj/{name}/dep/sub/deeper"),
                format!("/opt/app/{name}/x"),
            ] {
                assert!(!indexed(&path), "{path}");
            }
        }
    }

    #[test]
    fn pins_are_not_indexed_at_or_below_an_install_root() {
        for root in INSTALL_ROOTS {
            for path in [format!("{HOME}/{root}"), format!("{HOME}/{root}/node/v18")] {
                assert!(!indexed(&path), "{path}");
            }
        }
    }

    #[test]
    fn pins_are_indexed_at_a_near_miss_of_a_rule() {
        for path in [
            // Shares a prefix with a root or a name, not a whole component.
            "/home/ana/.nvm/versions-old",
            "/home/ana/.nvm/versions-old/node/v18",
            "/home/ana/go/pkg/modules",
            "/home/ana/proj/node_modules_backup",
            "/home/ana/proj/my.git",
            // The roots above an install root.
            "/home/ana/.nvm",
            "/home/ana/go/pkg",
            // An install root outside home.
            "/home/bob/.nvm/versions/node/v18",
            "/srv/.asdf/installs/nodejs/18.19.0",
        ] {
            assert!(indexed(path), "{path}");
        }
    }

    #[test]
    fn pins_are_indexed_in_an_ordinary_project() {
        for path in ["/home/ana", "/home/ana/proj", "/home/ana/src/app/web", "/"] {
            assert!(indexed(path), "{path}");
        }
    }

    #[test]
    fn pins_rules_need_a_home_to_match_an_install_root() {
        let path = Path::new("/home/ana/.nvm/versions/node/v18");
        assert!(indexes_pins_at(path, Path::new("")));
        assert!(!indexes_pins_at(
            Path::new("/home/ana/proj/node_modules/dep"),
            Path::new("")
        ));
    }

    #[test]
    fn pin_files_holds_exactly_the_eight_names() {
        assert_eq!(
            PIN_FILES,
            [
                ".tool-versions",
                "mise.toml",
                ".mise.toml",
                ".nvmrc",
                ".python-version",
                "rust-toolchain.toml",
                "rust-toolchain",
                ".sdkmanrc",
            ]
        );
        let names: Vec<_> = FORMATS.iter().map(|f| f.name).collect();
        assert_eq!(names, PIN_FILES);
    }

    #[test]
    fn several_pin_files_give_the_union_of_their_pins() {
        let ev = dir(
            &[
                (".nvmrc", EntryKind::File),
                (".tool-versions", EntryKind::File),
                ("rust-toolchain", EntryKind::File),
                ("mise.toml", EntryKind::File),
                ("Cargo.toml", EntryKind::File),
            ],
            &[
                (".nvmrc", "20.11.0\n"),
                (".tool-versions", "python 3.12.1\nnodejs 18.19.0\n"),
                ("rust-toolchain", "1.82.0\n"),
                ("mise.toml", "[tools]\ngo = \"1.22\"\n"),
                ("Cargo.toml", "[package]\n"),
            ],
        );
        assert_eq!(
            pins_of(&ev),
            [
                version("python", "3.12.1"),
                version("node", "18.19.0"),
                version("go", "1.22"),
                version("node", "20.11.0"),
                version("rust", "1.82.0"),
            ]
        );
    }

    #[test]
    fn each_name_reads_through_its_own_parser() {
        let cases = [
            (".tool-versions", "node 20\n", version("node", "20")),
            (
                "mise.toml",
                "[tools]\nnode = \"20\"\n",
                version("node", "20"),
            ),
            (
                ".mise.toml",
                "[tools]\nnode = \"20\"\n",
                version("node", "20"),
            ),
            (".nvmrc", "20\n", version("node", "20")),
            (".python-version", "3.12\n", version("python", "3.12")),
            (
                "rust-toolchain.toml",
                "[toolchain]\nchannel = \"stable\"\n",
                version("rust", "stable"),
            ),
            ("rust-toolchain", "stable\n", version("rust", "stable")),
            (
                ".sdkmanrc",
                "java=21.0.2-tem\n",
                version("java", "21.0.2-tem"),
            ),
        ];
        for (name, text, want) in cases {
            let ev = dir(&[(name, EntryKind::File)], &[(name, text)]);
            assert_eq!(pins_of(&ev), [want], "{name}");
        }
    }

    #[test]
    fn pins_of_reads_each_format_once_in_pin_files_order() {
        let texts = [
            (".tool-versions", "go 1.22\n"),
            ("mise.toml", "[tools]\nzig = \"0.13\"\n"),
            (".mise.toml", "[tools]\nbun = \"1.1\"\n"),
            (".nvmrc", "20\n"),
            (".python-version", "3.12\n"),
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.82\"\n"),
            ("rust-toolchain", "stable\n"),
            (".sdkmanrc", "java=21\n"),
        ];
        let entries: Vec<_> = texts
            .iter()
            .rev()
            .map(|(name, _)| (*name, EntryKind::File))
            .collect();
        let ev = dir(&entries, &texts);
        assert_eq!(
            pins_of(&ev),
            [
                version("go", "1.22"),
                version("zig", "0.13"),
                version("bun", "1.1"),
                version("node", "20"),
                version("python", "3.12"),
                version("rust", "1.82"),
                version("rust", "stable"),
                version("java", "21"),
            ]
        );
    }

    #[test]
    fn pins_of_strips_a_leading_bom_before_parsing() {
        let cases = [
            (
                ".tool-versions",
                "\u{FEFF}nodejs 20.11.0\npython 3.12.1",
                vec![version("node", "20.11.0"), version("python", "3.12.1")],
            ),
            (
                "mise.toml",
                "\u{FEFF}[tools]\nnode = \"20\"",
                vec![version("node", "20")],
            ),
            (".nvmrc", "\u{FEFF}20\n", vec![version("node", "20")]),
            // Only a leading BOM: one in the middle is still read as is.
            (
                ".tool-versions",
                "nodejs 20\n\u{FEFF}python 3.12.1\n",
                vec![version("node", "20"), unknown(None)],
            ),
            (".nvmrc", "20\u{FEFF}\n", vec![unknown(Some("node"))]),
            // And only one of them.
            (
                ".nvmrc",
                "\u{FEFF}\u{FEFF}20\n",
                vec![unknown(Some("node"))],
            ),
        ];
        for (name, text, want) in cases {
            let ev = dir(&[(name, EntryKind::File)], &[(name, text)]);
            assert_eq!(pins_of(&ev), want, "{name} {text:?}");
        }
    }

    #[test]
    fn the_read_bound_counts_a_leading_bom() {
        // Under the bound once stripped, but not as read: maybe cut short.
        let text = format!("\u{FEFF}20{}", " ".repeat(MAX_READ_BYTES - 5));
        assert_eq!(text.len(), MAX_READ_BYTES);
        let ev = dir(&[(".nvmrc", EntryKind::File)], &[(".nvmrc", &text)]);
        assert_eq!(pins_of(&ev), [unknown(Some("node"))]);
    }

    #[test]
    fn an_unreadable_pin_file_gives_an_unknown_never_a_version_or_nothing() {
        let full = "1".repeat(MAX_READ_BYTES);
        let cases = [
            // A symlink, never followed, even when contents were recorded.
            (".nvmrc", EntryKind::Symlink, None),
            (".nvmrc", EntryKind::Symlink, Some("20\n")),
            (".tool-versions", EntryKind::Symlink, None),
            (".tool-versions", EntryKind::Symlink, Some("node 20\n")),
            // Anything else that is not a regular file.
            (".nvmrc", EntryKind::Other, None),
            (".tool-versions", EntryKind::Other, None),
            // A regular file the walker could not read.
            (".nvmrc", EntryKind::File, None),
            (".tool-versions", EntryKind::File, None),
            // Contents of the read bound, which may have been cut short.
            (".nvmrc", EntryKind::File, Some(full.as_str())),
            (".tool-versions", EntryKind::File, Some(full.as_str())),
        ];
        for (name, kind, text) in cases {
            let contents: Vec<_> = text.map(|t| (name, t)).into_iter().collect();
            let want = if name == ".nvmrc" {
                unknown(Some("node"))
            } else {
                unknown(None)
            };
            let ev = dir(&[(name, kind)], &contents);
            assert_eq!(
                pins_of(&ev),
                [want],
                "{name} {kind:?} {:?}",
                text.map(str::len)
            );
        }
    }

    #[test]
    fn an_unknown_is_for_the_tool_of_a_single_tool_format_only() {
        let cases = [
            (".tool-versions", None),
            ("mise.toml", None),
            (".mise.toml", None),
            (".nvmrc", Some("node")),
            (".python-version", Some("python")),
            ("rust-toolchain.toml", Some("rust")),
            ("rust-toolchain", Some("rust")),
            (".sdkmanrc", None),
        ];
        for (name, tool) in cases {
            let ev = dir(&[(name, EntryKind::Symlink)], &[]);
            assert_eq!(pins_of(&ev), [unknown(tool)], "{name}");
        }
    }

    #[test]
    fn contents_one_byte_under_the_bound_are_parsed() {
        let text = format!("20{}", " ".repeat(MAX_READ_BYTES - 3));
        assert_eq!(text.len(), MAX_READ_BYTES - 1);
        let ev = dir(&[(".nvmrc", EntryKind::File)], &[(".nvmrc", &text)]);
        assert_eq!(pins_of(&ev), [version("node", "20")]);
    }

    #[test]
    fn a_directory_or_no_entry_gives_nothing() {
        let ev = dir(
            &[
                (".nvmrc", EntryKind::Dir),
                (".tool-versions", EntryKind::Dir),
            ],
            &[],
        );
        assert_eq!(pins_of(&ev), []);
        // Contents with no entry are not a pin file either.
        assert_eq!(pins_of(&dir(&[], &[(".nvmrc", "20\n")])), []);
        assert_eq!(pins_of(&DirEvidence::default()), []);
    }
}
