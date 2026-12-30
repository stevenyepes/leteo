//! The `~/.cache` remainder: whatever in `~/.cache` no detector claimed.
//!
//! Not a [`Detector`](super::Detector) in the registry but a pass after the
//! walk (D38): which entries are left depends on what every other detector
//! claimed, and the small ones are grouped into one Item, which no rule over a
//! single directory can express.

use std::path::{Path, PathBuf};

use crate::domain::{is_unsafe_display_char, Category, CleanMethod, Item, Safety, Staleness};

/// The id of every Item [`remainder`] returns.
pub const ID: &str = "cache-remainder";

/// The name the remainder is listed under in a Scan's results, as a
/// detector's `label` names what it claims.
pub const LABEL: &str = "Cache remainder";

/// The rail screen every Item [`remainder`] returns is listed under.
pub const CATEGORY: Category = Category::SystemApps;

/// Leteo's own cache directory, named by its app identifier: the webview's
/// cache while Leteo runs. Never offered, so a Run never removes it from under
/// the app that is running it (D308).
pub const OWN_CACHE: &str = "com.stvcloud.leteo";

/// The size above which a remainder entry is an Item of its own: 50 MiB.
/// Exactly 50 MiB is grouped with the small entries.
pub const THRESHOLD_BYTES: u64 = 50 * 1024 * 1024;

/// One directory directly inside `~/.cache`, sized as its whole subtree, as
/// the scan engine measured it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    /// The directory's path.
    pub path: PathBuf,
    /// The size of its whole subtree, in bytes.
    pub size_bytes: u64,
}

/// The Items for the `~/.cache` entries no detector claimed.
///
/// An entry is left out when it is not directly inside `home/.cache`, when
/// it is Leteo's own [`OWN_CACHE`], when its path is not valid UTF-8 or holds a control or bidi formatting
/// character (as [`classify_with`](super::classify_with) refuses), or when it
/// overlaps a `claimed` Item: it holds one, such as `mozilla/` around a
/// claimed `cache2`, or lies inside one, as everything does when `~/.cache`
/// itself was claimed.
///
/// Each remaining entry above [`THRESHOLD_BYTES`] becomes an amber Item of
/// its own. The rest, if any, become one emerald Item at `~/.cache`, sized as
/// their sum, whose clean method lists every one of their paths, sorted.
/// Every Item has Unknown staleness, so none is pre-selected (D16).
pub fn remainder(home: &Path, entries: &[CacheEntry], claimed: &[Item]) -> Vec<Item> {
    let cache = home.join(".cache");
    let mut items = Vec::new();
    let mut small: Vec<&CacheEntry> = Vec::new();
    let left = entries.iter().filter(|e| {
        e.path.parent() == Some(cache.as_path())
            && e.path.file_name() != Some(std::ffi::OsStr::new(OWN_CACHE))
            && e.path
                .to_str()
                .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
            && !claimed
                .iter()
                .any(|item| item.path.starts_with(&e.path) || e.path.starts_with(&item.path))
    });
    for entry in left {
        if entry.size_bytes > THRESHOLD_BYTES {
            let clean = CleanMethod::RemoveTree {
                path: entry.path.clone(),
            };
            items.push(item(
                entry.path.clone(),
                entry.size_bytes,
                Safety::YourCall,
                "Cache entry",
                clean,
            ));
        } else {
            small.push(entry);
        }
    }
    if !small.is_empty() {
        small.sort_by(|a, b| a.path.cmp(&b.path));
        let size_bytes = small
            .iter()
            .fold(0u64, |sum, e| sum.saturating_add(e.size_bytes));
        let mut argv: Vec<String> = ["rm", "-rf", "--one-file-system", "--"]
            .map(String::from)
            .to_vec();
        argv.extend(small.iter().map(|e| e.path.to_string_lossy().into_owned()));
        items.push(item(
            cache,
            size_bytes,
            Safety::Regenerates,
            "Other cache entries",
            CleanMethod::ToolCommand { argv },
        ));
    }
    items
}

/// The paths `item` really occupies on disk: its own path, except for a
/// grouped Item, which holds only the paths its clean method lists after
/// `--`. Those are the "Other cache entries" Item [`remainder`] returns,
/// which sits at `~/.cache`, and a per-repository `__pycache__` aggregate
/// [`python_pycache::aggregate`](super::python_pycache::aggregate) returns,
/// which sits at the repository root.
///
/// A rescan must not treat a grouped Item as a claim on all of `~/.cache`,
/// on the whole repository, or, for a dotfiles repository, on all of
/// `$HOME`, or every other detector there would find nothing.
pub fn occupied(item: &Item) -> Vec<&Path> {
    let grouped = item.detector == ID || item.detector == super::python_pycache::DETECTOR.id;
    match &item.clean {
        CleanMethod::ToolCommand { argv } if grouped => argv
            .iter()
            .skip_while(|a| *a != "--")
            .skip(1)
            .map(Path::new)
            .collect(),
        _ => vec![item.path.as_path()],
    }
}

fn item(
    path: PathBuf,
    size_bytes: u64,
    safety: Safety,
    label: &'static str,
    clean: CleanMethod,
) -> Item {
    Item {
        path,
        category: CATEGORY,
        safety,
        clean,
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: ID,
        label,
        recurrence_tip: None,
        note: None,
        owner: None,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/ana";

    fn entry(name: &str, size_bytes: u64) -> CacheEntry {
        CacheEntry {
            path: Path::new(HOME).join(".cache").join(name),
            size_bytes,
        }
    }

    fn claimed(path: &str) -> Item {
        let path = PathBuf::from(path);
        Item {
            detector: "stub",
            ..item(
                path.clone(),
                1,
                Safety::Regenerates,
                "Stub",
                CleanMethod::RemoveTree { path },
            )
        }
    }

    fn argv(item: &Item) -> Vec<String> {
        match &item.clean {
            CleanMethod::ToolCommand { argv } => argv.clone(),
            other => panic!("not a tool command: {other:?}"),
        }
    }

    #[test]
    fn nothing_left_gives_no_items() {
        assert_eq!(remainder(Path::new(HOME), &[], &[]), []);
    }

    #[test]
    fn exactly_the_threshold_is_grouped_and_one_byte_more_stands_alone() {
        let entries = [
            entry("at", THRESHOLD_BYTES),
            entry("over", THRESHOLD_BYTES + 1),
        ];
        let items = remainder(Path::new(HOME), &entries, &[]);
        assert_eq!(items.len(), 2, "{items:?}");

        let over = &items[0];
        assert_eq!(over.path, PathBuf::from("/home/ana/.cache/over"));
        assert_eq!(over.size_bytes, THRESHOLD_BYTES + 1);
        assert_eq!(over.safety, Safety::YourCall);
        assert_eq!(over.label, "Cache entry");
        assert_eq!(
            over.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/.cache/over")
            }
        );

        let rest = &items[1];
        assert_eq!(rest.path, PathBuf::from("/home/ana/.cache"));
        assert_eq!(rest.size_bytes, THRESHOLD_BYTES);
        assert_eq!(rest.safety, Safety::Regenerates);
        assert_eq!(rest.label, "Other cache entries");
        assert_eq!(
            rest.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cache/at"
        );
        for item in &items {
            assert_eq!(item.detector, ID);
            assert_eq!(item.category, Category::SystemApps);
            assert_eq!(item.category, CATEGORY);
            assert_eq!(item.staleness, Staleness::Unknown);
            assert!(!item.orphaned);
        }
    }

    #[test]
    fn the_group_lists_its_paths_sorted_and_sums_their_sizes() {
        let entries = [
            entry("zsh", 3),
            entry("Mesa Shader", 2),
            entry("fontconfig", 1),
        ];
        let items = remainder(Path::new(HOME), &entries, &[]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].size_bytes, 6);
        assert_eq!(
            argv(&items[0])[4..],
            [
                "/home/ana/.cache/Mesa Shader",
                "/home/ana/.cache/fontconfig",
                "/home/ana/.cache/zsh",
            ]
        );
    }

    #[test]
    fn an_entry_overlapping_a_claim_is_left_out() {
        let entries = [
            entry("uv", THRESHOLD_BYTES * 4),
            entry("mozilla", 10),
            entry("uvx", 5),
        ];
        let claims = [
            claimed("/home/ana/.cache/uv"),
            claimed("/home/ana/.cache/mozilla/firefox/abc.default/cache2"),
        ];
        let items = remainder(Path::new(HOME), &entries, &claims);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(argv(&items[0])[4..], ["/home/ana/.cache/uvx"]);

        let whole = [claimed("/home/ana/.cache")];
        assert_eq!(remainder(Path::new(HOME), &entries, &whole), []);
    }

    #[test]
    fn the_group_occupies_only_the_entries_it_lists() {
        let entries = [
            entry("big", THRESHOLD_BYTES + 1),
            entry("zsh", 3),
            entry("fontconfig", 1),
        ];
        let items = remainder(Path::new(HOME), &entries, &[]);
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(occupied(&items[0]), [Path::new("/home/ana/.cache/big")]);
        assert_eq!(
            occupied(&items[1]),
            [
                Path::new("/home/ana/.cache/fontconfig"),
                Path::new("/home/ana/.cache/zsh"),
            ]
        );

        let claim = claimed("/home/ana/.cache/thumbnails");
        assert_eq!(occupied(&claim), [Path::new("/home/ana/.cache/thumbnails")]);
        // Another detector's tool command is not a group of entries.
        let tool = Item {
            clean: CleanMethod::ToolCommand {
                argv: vec!["rm".into(), "--".into(), "/home/ana/.cache/x".into()],
            },
            ..claimed("/home/ana/.cache/tool")
        };
        assert_eq!(occupied(&tool), [Path::new("/home/ana/.cache/tool")]);
    }

    #[test]
    fn a_pycache_aggregate_occupies_only_its_pycaches() {
        use crate::domain::{ProjectContext, ProjectGroup};

        // A dotfiles repository at the home: its aggregate sits at `/home/ana`.
        let project = ProjectGroup::of(&ProjectContext {
            repo_root: Some(PathBuf::from(HOME)),
            ..ProjectContext::default()
        });
        let member = |path: &str| {
            let item = Item {
                detector: super::super::python_pycache::DETECTOR.id,
                project: project.clone(),
                ..claimed(path)
            };
            (item, true)
        };
        let folded = super::super::python_pycache::aggregate(vec![
            member("/home/ana/b/c/__pycache__"),
            member("/home/ana/a/__pycache__"),
        ]);
        assert_eq!(folded.len(), 1, "{folded:?}");
        let (aggregate, _) = &folded[0];
        assert_eq!(aggregate.path, PathBuf::from(HOME));
        assert_eq!(
            occupied(aggregate),
            [
                Path::new("/home/ana/a/__pycache__"),
                Path::new("/home/ana/b/c/__pycache__"),
            ]
        );
    }

    #[test]
    fn leteos_own_cache_is_never_offered() {
        let entries = [
            entry(OWN_CACHE, 3),
            entry("com.stvcloud.leteo.old", 2),
            entry(OWN_CACHE, THRESHOLD_BYTES * 2),
        ];
        let items = remainder(Path::new(HOME), &entries, &[]);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(
            argv(&items[0])[4..],
            ["/home/ana/.cache/com.stvcloud.leteo.old"]
        );
    }

    #[test]
    fn an_entry_outside_cache_or_with_an_unsafe_name_is_left_out() {
        let entries = [
            CacheEntry {
                path: PathBuf::from("/home/ana"),
                size_bytes: 1,
            },
            CacheEntry {
                path: PathBuf::from("/home/ana/.cache"),
                size_bytes: 1,
            },
            CacheEntry {
                path: PathBuf::from("/home/ana/.cache/a/b"),
                size_bytes: 1,
            },
            CacheEntry {
                path: PathBuf::from("/home/ana/.config/x"),
                size_bytes: 1,
            },
            entry("evil\nname", 1),
            entry("\u{202E}gpj", 1),
        ];
        assert_eq!(remainder(Path::new(HOME), &entries, &[]), []);
    }
}
