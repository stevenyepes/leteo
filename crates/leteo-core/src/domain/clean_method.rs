use std::path::PathBuf;

use super::PrivilegedOp;

/// How an Item is removed, rendered as the exact argv the Step shows.
///
/// Nothing here runs anything: [`CleanMethod::commands`] and
/// [`CleanMethod::display`] only build strings.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum CleanMethod {
    /// The tool's own clean command: the first choice.
    ///
    /// A tool that resolves its own path must have that path pinned in
    /// `argv`, so what is shown is what is deleted. For example:
    ///
    /// ```text
    /// cargo clean --manifest-path <p>/Cargo.toml --target-dir <p>/target \
    ///     --config 'build.build-dir="<p>/target"'
    /// ```
    ToolCommand {
        /// The full argv, program first.
        argv: Vec<String>,
    },
    /// A tool's clean command that takes no path argument, such as `go clean
    /// -modcache`: the tool removes the tree it resolves itself.
    ///
    /// Used only when a probe of the tool reported `path`, or, for a
    /// toolchain manager's uninstall, when the version it names can only be
    /// `path`. So the Step shows the tree the tool will remove next to the
    /// command, and the Plan checks that tree as it checks a removed one.
    ToolCommandAt {
        /// The full argv, program first.
        argv: Vec<String>,
        /// The tree the tool cleans.
        path: PathBuf,
    },
    /// Remove the directory tree, without crossing filesystems: the fallback
    /// when no tool command fits.
    RemoveTree {
        /// The tree to remove.
        path: PathBuf,
    },
    /// Make a read-only tree writable by its owner, then remove it without
    /// crossing filesystems: the fallback for a tree a tool writes
    /// read-only, such as Go's module cache, where a plain `rm -rf` fails
    /// partway.
    RemoveReadOnlyTree {
        /// The tree to remove.
        path: PathBuf,
    },
    /// A privileged op, run as root through polkit.
    Privileged {
        /// The op to run.
        op: PrivilegedOp,
    },
    /// Nothing Leteo runs: the user acts in Steam, which owns the game and
    /// its library (D17, D272). It has no command, so its Item is
    /// unavailable and a Plan never holds it.
    InSteam {
        /// The links that open Steam where the user acts, in the order shown.
        actions: Vec<SteamAction>,
    },
}

/// One link that hands the user to Steam, shown as a button.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamAction {
    /// The button's text.
    pub label: &'static str,
    /// The `steam://` URL it opens.
    pub url: String,
}

/// The URL behind "Move in Steam": Steam's storage manager, where a game is
/// moved to another library. Unverified against a real Steam client (D272).
pub const STEAM_MOVE_URL: &str = "steam://open/storage";

impl CleanMethod {
    /// Every argv this method runs, in order. The single source both
    /// [`CleanMethod::display`] and the Run use.
    pub fn commands(&self) -> Vec<Vec<String>> {
        match self {
            Self::ToolCommand { argv } | Self::ToolCommandAt { argv, .. } => vec![argv.clone()],
            Self::RemoveTree { path } => vec![remove_argv(path)],
            Self::RemoveReadOnlyTree { path } => vec![
                vec![
                    "chmod".to_string(),
                    "-R".to_string(),
                    "u+w".to_string(),
                    "--".to_string(),
                    path.to_string_lossy().into_owned(),
                ],
                remove_argv(path),
            ],
            Self::Privileged { op } => op.commands(),
            Self::InSteam { .. } => Vec::new(),
        }
    }

    /// [`CleanMethod::commands`] as one shell-quoted line: arguments joined by
    /// a space, argvs by ` && `. Built from nothing else, so what is shown is
    /// what is deleted.
    ///
    /// The line never holds a raw control or bidi formatting character
    /// (`is_unsafe_display_char`): an argument with one is written in bash
    /// ANSI-C quoting, so a crafted name cannot make the shown path render
    /// differently from the real one.
    ///
    /// A [`CleanMethod::ToolCommandAt`] line ends in `  # <path>`, a shell
    /// comment, so the line runs the same in a shell and still shows the
    /// tree the tool removes.
    pub fn display(&self) -> String {
        let line = self
            .commands()
            .iter()
            .map(|argv| display_argv(argv))
            .collect::<Vec<_>>()
            .join(" && ");
        match self {
            Self::ToolCommandAt { path, .. } => {
                format!("{line}  # {}", quote(&path.to_string_lossy()))
            }
            _ => line,
        }
    }

    /// Whether this method runs as root. This is what makes the Step a Gate.
    pub fn needs_root(&self) -> bool {
        matches!(self, Self::Privileged { .. })
    }

    /// The Steam actions for the game `appid`: "Uninstall in Steam", which
    /// opens `steam://uninstall/<appid>`, then "Move in Steam", which opens
    /// [`STEAM_MOVE_URL`].
    pub fn in_steam(appid: u32) -> Self {
        Self::InSteam {
            actions: vec![
                SteamAction {
                    label: "Uninstall in Steam",
                    url: format!("steam://uninstall/{appid}"),
                },
                SteamAction {
                    label: "Move in Steam",
                    url: STEAM_MOVE_URL.to_owned(),
                },
            ],
        }
    }
}

/// `rm -rf --one-file-system -- <path>`.
fn remove_argv(path: &std::path::Path) -> Vec<String> {
    vec![
        "rm".to_string(),
        "-rf".to_string(),
        "--one-file-system".to_string(),
        "--".to_string(),
        path.to_string_lossy().into_owned(),
    ]
}

/// One argv as a shell-quoted line, its arguments joined by a space: the
/// quoting [`CleanMethod::display`] uses, shared so a Move Step's lines are
/// written the same way.
pub(crate) fn display_argv(argv: &[String]) -> String {
    argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

/// The `--config` value that pins cargo's `build.build-dir` to `target_dir`:
/// `build.build-dir="<target_dir>"`, a TOML basic string with `\` and `"`
/// escaped. A claimed path holds no control characters: `classify_with`
/// rejects them.
///
/// `cargo clean` removes the build dir as well as the target dir, and
/// `--target-dir` does not override it (D93). The single writer both the
/// `cargo-target` detector and the Plan's allowlist use, so the two cannot
/// drift.
pub(crate) fn cargo_build_dir_config(target_dir: &str) -> String {
    format!(
        "build.build-dir=\"{}\"",
        target_dir.replace('\\', "\\\\").replace('"', "\\\"")
    )
}

/// Whether `c` must never reach the UI raw: a control character, or an
/// invisible or bidi formatting character that can reorder or hide text
/// (U+061C, U+200B–U+200F, U+202A–U+202E, U+2066–U+2069, U+FEFF).
///
/// The single list both [`CleanMethod::display`] escapes and
/// `detectors::classify_with` refuses, so the two cannot drift.
pub(crate) fn is_unsafe_display_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

/// `arg` bare when made only of `[A-Za-z0-9@%_+=:,./-]`; in ANSI-C quoting
/// (`$'…'`) when it holds any [`is_unsafe_display_char`]; otherwise
/// single-quoted with each `'` written as `'\''`.
///
/// Inside `$'…'`, `\` is written `\\` and `'` is written `\'`; `\n`, `\r`
/// and `\t` by name; other C0 controls and DEL as `\xHH`; every other unsafe
/// char as `\uHHHH`, lower-case hex.
fn quote(arg: &str) -> String {
    if arg.chars().any(is_unsafe_display_char) {
        return ansi_c_quote(arg);
    }
    let bare = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@%_+=:,./-".contains(c));
    if bare {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// `arg` as bash `$'…'`, escaped as [`quote`] describes.
fn ansi_c_quote(arg: &str) -> String {
    let mut out = String::from("$'");
    for c in arg.chars() {
        match c {
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\'"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            '\0'..='\u{1F}' | '\u{7F}' => out.push_str(&format!(r"\x{:02x}", u32::from(c))),
            c if is_unsafe_display_char(c) => out.push_str(&format!(r"\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(argv: &[&str]) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: argv.iter().map(|a| a.to_string()).collect(),
        }
    }

    #[test]
    fn remove_tree_renders_rm_with_one_file_system_and_double_dash() {
        let method = CleanMethod::RemoveTree {
            path: PathBuf::from("/home/u/proj/target"),
        };
        assert_eq!(
            method.commands(),
            vec![vec![
                "rm".to_string(),
                "-rf".to_string(),
                "--one-file-system".to_string(),
                "--".to_string(),
                "/home/u/proj/target".to_string(),
            ]]
        );
        assert_eq!(
            method.display(),
            "rm -rf --one-file-system -- /home/u/proj/target"
        );
    }

    #[test]
    fn remove_read_only_tree_makes_it_writable_then_removes_it() {
        let method = CleanMethod::RemoveReadOnlyTree {
            path: PathBuf::from("/home/u/go/pkg/mod"),
        };
        assert_eq!(
            method.commands(),
            vec![
                ["chmod", "-R", "u+w", "--", "/home/u/go/pkg/mod"]
                    .map(String::from)
                    .to_vec(),
                ["rm", "-rf", "--one-file-system", "--", "/home/u/go/pkg/mod"]
                    .map(String::from)
                    .to_vec(),
            ]
        );
        assert_eq!(
            method.display(),
            "chmod -R u+w -- /home/u/go/pkg/mod && rm -rf --one-file-system -- /home/u/go/pkg/mod"
        );
    }

    #[test]
    fn tool_command_at_runs_its_argv_and_shows_its_path_as_a_comment() {
        let method = CleanMethod::ToolCommandAt {
            argv: ["go", "clean", "-modcache"].map(String::from).to_vec(),
            path: PathBuf::from("/home/u/go/pkg/mod"),
        };
        assert_eq!(
            method.commands(),
            vec![["go", "clean", "-modcache"].map(String::from).to_vec()]
        );
        assert_eq!(method.display(), "go clean -modcache  # /home/u/go/pkg/mod");
        let at = |path: &str| CleanMethod::ToolCommandAt {
            argv: ["go", "clean", "-cache"].map(String::from).to_vec(),
            path: PathBuf::from(path),
        };
        assert_eq!(
            at("/data/go build").display(),
            "go clean -cache  # '/data/go build'"
        );
        let shown = at("/data/a\nb").display();
        assert_eq!(shown, r"go clean -cache  # $'/data/a\nb'");
        assert_no_unsafe_char(&shown);
    }

    #[test]
    fn display_quotes_an_argument_with_a_space() {
        let method = CleanMethod::RemoveTree {
            path: PathBuf::from("/home/u/My Project/target"),
        };
        assert_eq!(
            method.display(),
            "rm -rf --one-file-system -- '/home/u/My Project/target'"
        );
        assert_eq!(
            tool(&["echo", "it's", "a=b,c:d@e%f+g", ""]).display(),
            r"echo 'it'\''s' a=b,c:d@e%f+g ''"
        );
    }

    #[test]
    fn display_joins_the_paccache_passes_with_and() {
        let method = CleanMethod::Privileged {
            op: PrivilegedOp::PaccacheTrim {
                keep: 2,
                keep_uninstalled: 0,
            },
        };
        assert_eq!(
            method.display(),
            "/usr/bin/paccache -r -k 2 && /usr/bin/paccache -r -u -k 0"
        );
    }

    fn tree(path: &str) -> CleanMethod {
        CleanMethod::RemoveTree {
            path: PathBuf::from(path),
        }
    }

    fn assert_no_unsafe_char(shown: &str) {
        assert!(
            !shown.chars().any(is_unsafe_display_char),
            "raw unsafe char in {shown:?}"
        );
    }

    #[test]
    fn display_escapes_a_newline_with_ansi_c_quoting() {
        let shown = tree("/tmp/a\nb").display();
        assert_eq!(shown, r"rm -rf --one-file-system -- $'/tmp/a\nb'");
        assert_no_unsafe_char(&shown);
    }

    #[test]
    fn display_escapes_a_carriage_return() {
        let shown = tree("/tmp/a\rb").display();
        assert_eq!(shown, r"rm -rf --one-file-system -- $'/tmp/a\rb'");
        assert_no_unsafe_char(&shown);
    }

    #[test]
    fn display_escapes_a_bidi_override_as_its_codepoint() {
        let shown = tree("/tmp/\u{202E}gpj.exe").display();
        assert_eq!(shown, r"rm -rf --one-file-system -- $'/tmp/\u202egpj.exe'");
        assert_no_unsafe_char(&shown);
    }

    #[test]
    fn display_escapes_quotes_and_backslashes_beside_a_control_char() {
        let shown = tool(&["echo", "it's\t\\x\u{1}\u{7F}\u{85}\u{FEFF}"]).display();
        assert_eq!(shown, r"echo $'it\'s\t\\x\x01\x7f\u0085\ufeff'");
        assert_no_unsafe_char(&shown);
    }

    #[test]
    fn the_unsafe_predicate_covers_exactly_the_listed_formatting_chars() {
        for c in [
            '\u{061C}', '\u{200B}', '\u{200F}', '\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}',
            '\u{FEFF}', '\n', '\u{7F}', '\u{9F}',
        ] {
            assert!(is_unsafe_display_char(c), "{c:?}");
        }
        for c in [
            'a', ' ', '\'', '\\', 'é', '\u{2010}', '\u{2029}', '\u{206A}',
        ] {
            assert!(!is_unsafe_display_char(c), "{c:?}");
        }
    }

    #[test]
    fn serialises_with_kebab_case_kind_tags() {
        let cases = [
            (
                tool(&["cargo", "clean"]),
                r#"{"kind":"tool-command","argv":["cargo","clean"]}"#,
            ),
            (tree("/x"), r#"{"kind":"remove-tree","path":"/x"}"#),
            (
                CleanMethod::ToolCommandAt {
                    argv: vec!["go".to_string()],
                    path: PathBuf::from("/x"),
                },
                r#"{"kind":"tool-command-at","argv":["go"],"path":"/x"}"#,
            ),
            (
                CleanMethod::RemoveReadOnlyTree {
                    path: PathBuf::from("/x"),
                },
                r#"{"kind":"remove-read-only-tree","path":"/x"}"#,
            ),
            (
                CleanMethod::Privileged {
                    op: PrivilegedOp::CoredumpClean,
                },
                r#"{"kind":"privileged","op":{"op":"coredump-clean"}}"#,
            ),
        ];
        for (method, json) in cases {
            assert_eq!(serde_json::to_string(&method).unwrap(), json);
        }
    }

    #[test]
    fn only_privileged_needs_root() {
        assert!(!tool(&["cargo", "clean"]).needs_root());
        assert!(!CleanMethod::RemoveTree {
            path: PathBuf::from("/tmp/x"),
        }
        .needs_root());
        assert!(!CleanMethod::RemoveReadOnlyTree {
            path: PathBuf::from("/tmp/x"),
        }
        .needs_root());
        assert!(!CleanMethod::ToolCommandAt {
            argv: vec!["go".to_string()],
            path: PathBuf::from("/tmp/x"),
        }
        .needs_root());
        assert!(CleanMethod::Privileged {
            op: PrivilegedOp::CoredumpClean,
        }
        .needs_root());
    }

    #[test]
    fn in_steam_runs_nothing_and_links_to_uninstall_and_move() {
        let method = CleanMethod::in_steam(570);
        let CleanMethod::InSteam { actions } = &method else {
            panic!("not in-steam: {method:?}");
        };
        let shown: Vec<_> = actions.iter().map(|a| (a.label, a.url.as_str())).collect();
        assert_eq!(
            shown,
            [
                ("Uninstall in Steam", "steam://uninstall/570"),
                ("Move in Steam", STEAM_MOVE_URL),
            ]
        );
        assert!(method.commands().is_empty());
        assert_eq!(method.display(), "");
        assert!(!method.needs_root());
        assert_eq!(
            serde_json::to_string(&method).unwrap(),
            r#"{"kind":"in-steam","actions":[{"label":"Uninstall in Steam","url":"steam://uninstall/570"},{"label":"Move in Steam","url":"steam://open/storage"}]}"#
        );
    }

    #[test]
    fn cargo_build_dir_config_quotes_and_escapes_backslashes_and_quotes() {
        assert_eq!(
            cargo_build_dir_config("/home/ana/proj/target"),
            "build.build-dir=\"/home/ana/proj/target\""
        );
        assert_eq!(
            cargo_build_dir_config(r#"/home/ana/a"b\c/target"#),
            r#"build.build-dir="/home/ana/a\"b\\c/target""#
        );
    }
}
