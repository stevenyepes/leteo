//! The parser for Valve's KeyValues text, the format of Steam's
//! `libraryfolders.vdf` and of each library's `appmanifest_<appid>.acf`.
//!
//! The text is a list of entries, each a key followed by either a string or a
//! `{ … }` block of entries. A token is quoted, with `\"`, `\\`, `\n` and `\t`
//! escapes, or bare up to whitespace, a quote or a brace. `//` starts a
//! comment to the end of the line, and a `[$…]` conditional after a token is
//! skipped. Keys are compared ignoring ASCII case, as Steam does: one release
//! writes `LibraryFolders`, a later one `libraryfolders`.
//!
//! Every function here is total: malformed text — an unclosed quote,
//! conditional or brace, a stray `}`, a key with no value — gives `None` or
//! nothing, never a panic. It reads text handed to it, never the disk.

use std::path::PathBuf;

/// The deepest nesting [`parse`] reads; deeper text is malformed. Steam's own
/// files nest four levels at most.
const MAX_DEPTH: usize = 32;

/// One value in the text: a string, or a block of entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// A quoted or bare string, unescaped.
    Str(String),
    /// A `{ … }` block, its entries in the order written.
    Block(Vec<(String, Value)>),
}

impl Value {
    /// The string, if this is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            Self::Block(_) => None,
        }
    }

    /// The block's entries, if this is a block.
    pub fn as_block(&self) -> Option<&[(String, Value)]> {
        match self {
            Self::Block(entries) => Some(entries),
            Self::Str(_) => None,
        }
    }
}

/// The first entry in `entries` whose key is `key`, ignoring ASCII case.
pub fn find<'a>(entries: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

/// The top-level entries of `text`, or `None` when it is malformed. A leading
/// byte order mark is skipped.
pub fn parse(text: &str) -> Option<Vec<(String, Value)>> {
    let tokens = tokenize(text.strip_prefix('\u{FEFF}').unwrap_or(text))?;
    let mut tokens = tokens.into_iter();
    let entries = entries(&mut tokens, 0)?;
    Some(entries)
}

/// The library folders listed in the text of `libraryfolders.vdf`, in the
/// order written.
///
/// Each numbered entry of the root `libraryfolders` block is a library: a
/// block holding its `path` in the current format, or the path itself in the
/// legacy one. Every other entry (`TimeNextStatsReport`, `ContentStatsID`, …)
/// and an empty path are skipped. Malformed text lists none.
pub fn library_paths(vdf: &str) -> Vec<PathBuf> {
    let Some(root) = parse(vdf) else {
        return Vec::new();
    };
    let Some(folders) = find(&root, "libraryfolders").and_then(Value::as_block) else {
        return Vec::new();
    };
    folders
        .iter()
        .filter(|(key, _)| !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|(_, value)| match value {
            Value::Str(path) => Some(path.as_str()),
            Value::Block(entries) => find(entries, "path").and_then(Value::as_str),
        })
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// What one `appmanifest_<appid>.acf` says about an installed game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    /// The Steam app id.
    pub appid: u32,
    /// The game's name as the store gives it; its `installdir` when the
    /// manifest has none.
    pub name: String,
    /// The directory under `steamapps/common/` the game is installed in, as
    /// written; not checked here.
    pub installdir: String,
    /// The bytes Steam counts the install at.
    pub size_on_disk: u64,
    /// When it was last played, in Unix seconds; `0` for never, or when the
    /// manifest does not say.
    pub last_played: i64,
}

impl AppManifest {
    /// The manifest in the text of an `appmanifest_<appid>.acf`, read from its
    /// root `AppState` block.
    ///
    /// `None` when the text is malformed, or `appid`, `installdir` or
    /// `SizeOnDisk` is missing, `appid` is not a `u32` or `SizeOnDisk` not a
    /// `u64`. A missing, negative or non-numeric `LastPlayed` reads as `0`.
    pub fn parse(acf: &str) -> Option<Self> {
        let root = parse(acf)?;
        let state = find(&root, "AppState")?.as_block()?;
        let field = |key| find(state, key).and_then(Value::as_str);
        let appid = field("appid")?.parse().ok()?;
        let installdir = field("installdir")?.to_owned();
        let size_on_disk = field("SizeOnDisk")?.parse().ok()?;
        let last_played = field("LastPlayed")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|&at| at > 0)
            .unwrap_or(0);
        let name = field("name")
            .filter(|n| !n.is_empty())
            .map_or_else(|| installdir.clone(), str::to_owned);
        Some(Self {
            appid,
            name,
            installdir,
            size_on_disk,
            last_played,
        })
    }
}

/// One token of the text.
#[derive(Debug, PartialEq, Eq)]
enum Token {
    Str(String),
    Open,
    Close,
}

/// The tokens of `text`, or `None` when a quote or conditional is left open.
fn tokenize(text: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '{' => {
                chars.next();
                tokens.push(Token::Open);
            }
            '}' => {
                chars.next();
                tokens.push(Token::Close);
            }
            '[' => {
                // A conditional such as `[$WIN32]`: skipped.
                chars.find(|&c| c == ']')?;
            }
            '/' if chars.clone().nth(1) == Some('/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                chars.next();
                let mut s = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            '\\' => s.push('\\'),
                            '"' => s.push('"'),
                            other => {
                                s.push('\\');
                                s.push(other);
                            }
                        },
                        c => s.push(c),
                    }
                }
                tokens.push(Token::Str(s));
            }
            _ => {
                let mut s = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || matches!(c, '"' | '{' | '}') {
                        break;
                    }
                    s.push(c);
                    chars.next();
                }
                tokens.push(Token::Str(s));
            }
        }
    }
    Some(tokens)
}

/// The entries up to the `}` that closes a block at `depth`, or up to the end
/// at depth 0. `None` for a stray `}`, an unclosed block, a key with no value,
/// a block where a key belongs, or nesting deeper than [`MAX_DEPTH`].
fn entries(tokens: &mut impl Iterator<Item = Token>, depth: usize) -> Option<Vec<(String, Value)>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = Vec::new();
    loop {
        let key = match tokens.next() {
            Some(Token::Str(key)) => key,
            Some(Token::Close) if depth > 0 => return Some(out),
            None if depth == 0 => return Some(out),
            _ => return None,
        };
        let value = match tokens.next()? {
            Token::Str(s) => Value::Str(s),
            Token::Open => Value::Block(entries(tokens, depth + 1)?),
            Token::Close => return None,
        };
        out.push((key, value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shape Steam writes them; not captured from a real
    // Steam client.
    const LIBRARIES: &str = include_str!("fixtures/steam/libraryfolders.vdf.txt");
    const LEGACY: &str = include_str!("fixtures/steam/libraryfolders-legacy.vdf.txt");
    const DOTA: &str = include_str!("fixtures/steam/appmanifest_570.acf.txt");
    const PORTAL: &str = include_str!("fixtures/steam/appmanifest_620.acf.txt");
    const CYBERPUNK: &str = include_str!("fixtures/steam/appmanifest_1091500.acf.txt");

    fn s(v: &str) -> Value {
        Value::Str(v.to_owned())
    }

    #[test]
    fn parses_nested_blocks_quoted_and_bare_tokens() {
        let parsed = parse("root { \"a key\" \"x\" bare y \"b\" { \"c\" { d e } } }").unwrap();
        assert_eq!(
            parsed,
            [(
                "root".to_owned(),
                Value::Block(vec![
                    ("a key".to_owned(), s("x")),
                    ("bare".to_owned(), s("y")),
                    (
                        "b".to_owned(),
                        Value::Block(vec![(
                            "c".to_owned(),
                            Value::Block(vec![("d".to_owned(), s("e"))])
                        )])
                    ),
                ])
            )]
        );
    }

    #[test]
    fn unescapes_quotes_backslashes_newlines_and_tabs() {
        let parsed = parse(r#""k" "a\"b\\c\nd\te\q""#).unwrap();
        assert_eq!(parsed, [("k".to_owned(), s("a\"b\\c\nd\te\\q"))]);
    }

    #[test]
    fn skips_comments_conditionals_and_a_byte_order_mark() {
        let text = "\u{FEFF}// header\n\"k\" \"v\" [$WIN32] // trailing\n\"k2\" \"v/2\"\n";
        assert_eq!(
            parse(text).unwrap(),
            [("k".to_owned(), s("v")), ("k2".to_owned(), s("v/2"))]
        );
    }

    #[test]
    fn find_ignores_ascii_case_and_takes_the_first() {
        let parsed = parse("\"Path\" \"/a\" \"path\" \"/b\"").unwrap();
        assert_eq!(find(&parsed, "PATH"), Some(&s("/a")));
        assert_eq!(find(&parsed, "label"), None);
    }

    #[test]
    fn malformed_text_is_none_not_a_panic() {
        for text in [
            "\"k\" \"unclosed",
            "\"k\" { \"a\" \"b\"",
            "\"k\" \"v\" }",
            "}",
            "\"k\"",
            "\"k\" }",
            "{ \"a\" \"b\" }",
            "\"k\" \"v\" [$WIN32",
            "\"k\" \"v\\",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        let deep = format!(
            "{}{}",
            "k {".repeat(MAX_DEPTH + 2),
            "}".repeat(MAX_DEPTH + 2)
        );
        assert_eq!(parse(&deep), None);
        assert_eq!(parse(""), Some(vec![]));
    }

    #[test]
    fn the_fixture_lists_both_libraries_and_the_escaped_label() {
        assert_eq!(
            library_paths(LIBRARIES),
            [
                PathBuf::from("/home/ana/.local/share/Steam"),
                PathBuf::from("/mnt/games/SteamLibrary"),
            ]
        );
        let root = parse(LIBRARIES).unwrap();
        let folders = find(&root, "LibraryFolders").unwrap().as_block().unwrap();
        let second = find(folders, "1").unwrap().as_block().unwrap();
        assert_eq!(find(second, "label"), Some(&s("Ana's \"fast\" SSD")));
        let apps = find(second, "apps").unwrap().as_block().unwrap();
        assert_eq!(find(apps, "1091500"), Some(&s("70867181568")));
    }

    #[test]
    fn the_legacy_format_lists_numbered_paths_only() {
        assert_eq!(
            library_paths(LEGACY),
            [
                PathBuf::from("/mnt/old"),
                PathBuf::from("/mnt/other\\library")
            ]
        );
    }

    #[test]
    fn library_paths_of_malformed_or_foreign_text_is_empty() {
        assert!(library_paths("\"libraryfolders\" {").is_empty());
        assert!(library_paths("\"AppState\" { \"0\" \"/x\" }").is_empty());
        assert!(library_paths("\"libraryfolders\" { \"0\" { \"path\" \"\" } }").is_empty());
    }

    #[test]
    fn the_fixture_manifests_parse_past_nested_depots() {
        assert_eq!(
            AppManifest::parse(DOTA),
            Some(AppManifest {
                appid: 570,
                name: "Dota 2".into(),
                installdir: "dota 2 beta".into(),
                size_on_disk: 39_512_345_678,
                last_played: 1_730_000_000,
            })
        );
        let portal = AppManifest::parse(PORTAL).unwrap();
        assert_eq!((portal.appid, portal.last_played), (620, 0));
        let cyberpunk = AppManifest::parse(CYBERPUNK).unwrap();
        assert_eq!(cyberpunk.name, "Cyberpunk 2077 \"Ultimate\"");
        assert_eq!(cyberpunk.installdir, "Cyberpunk 2077");
        assert_eq!(cyberpunk.size_on_disk, 70_867_181_568);
    }

    #[test]
    fn manifest_keys_match_ignoring_case() {
        let acf = "\"appstate\" { \"APPID\" \"7\" \"InstallDir\" \"g\" \"sizeondisk\" \"9\" }";
        let m = AppManifest::parse(acf).unwrap();
        assert_eq!((m.appid, m.size_on_disk, m.last_played), (7, 9, 0));
        assert_eq!(m.name, "g");
    }

    #[test]
    fn a_manifest_missing_a_required_field_is_none() {
        for acf in [
            "\"AppState\" { \"installdir\" \"g\" \"SizeOnDisk\" \"9\" }",
            "\"AppState\" { \"appid\" \"7\" \"SizeOnDisk\" \"9\" }",
            "\"AppState\" { \"appid\" \"7\" \"installdir\" \"g\" }",
            "\"AppState\" { \"appid\" \"x\" \"installdir\" \"g\" \"SizeOnDisk\" \"9\" }",
            "\"AppState\" { \"appid\" \"7\" \"installdir\" \"g\" \"SizeOnDisk\" \"-1\" }",
            "\"AppState\" { \"appid\" { } \"installdir\" \"g\" \"SizeOnDisk\" \"9\" }",
            "\"Other\" { \"appid\" \"7\" \"installdir\" \"g\" \"SizeOnDisk\" \"9\" }",
            "\"AppState\" { \"appid\" \"7\"",
        ] {
            assert_eq!(AppManifest::parse(acf), None, "{acf}");
        }
    }

    #[test]
    fn a_negative_or_unreadable_last_played_reads_as_never() {
        for last in ["-5", "soon", "0"] {
            let acf = format!(
                "\"AppState\" {{ \"appid\" \"7\" \"installdir\" \"g\" \"SizeOnDisk\" \"9\" \"LastPlayed\" \"{last}\" }}"
            );
            assert_eq!(AppManifest::parse(&acf).unwrap().last_played, 0, "{last}");
        }
    }
}
