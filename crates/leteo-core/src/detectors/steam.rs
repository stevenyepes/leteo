//! Steam: the games installed in each Steam library, their Proton prefixes
//! (`steamapps/compatdata/<appid>`) and their shader caches
//! (`steamapps/shadercache/<appid>`).
//!
//! A game is Steam's, never Leteo's to remove (D17): [`games`] lists each one
//! with [`CleanMethod::InSteam`], links that hand the user to Steam, and as
//! [`unavailable`](Item::unavailable), so it has no toggle and a Plan refuses
//! it (D272). It is a pass over the app manifests the engine reads, not a
//! [`Detector`]: the walk never claims a game's directory.
//!
//! A Proton prefix and a shader cache are plain directories, claimed by
//! [`PREFIX`] and [`SHADER_CACHE`] through
//! [`Signature::SteamLibraryChild`] in every library [`library_roots`]
//! gives (D273). A prefix holds the game's Windows user profile, where many
//! games keep their saves, so it is the user's call; it is orphaned — "game
//! not installed" — only when the installed app ids were read. A shader
//! cache is rebuilt by Steam the next time the game runs.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::adapters::vdf::AppManifest;
use crate::domain::{
    is_unsafe_display_char, Category, CleanMethod, HostContext, Item, Safety, Staleness, SteamGame,
};

/// The id of every Item [`games`] returns.
pub const GAME_ID: &str = "steam-game";

/// The name the games are listed under.
pub const GAME_LABEL: &str = "Steam game";

/// The rail screen every Item [`games`] returns is listed under.
pub const GAME_CATEGORY: Category = Category::LargeFilesGames;

/// Why a game has no toggle, shown in its place.
pub const GAME_UNAVAILABLE: &str = "Uninstall or move it in Steam.";

/// Where Steam keeps its default library, relative to home: the native
/// install, the link to it Steam keeps, and the Flatpak's.
const DEFAULT_ROOTS: [&str; 3] = [
    ".local/share/Steam",
    ".steam/steam",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
];

/// The lowest app id Steam gives a non-Steam game added as a shortcut: it
/// sets the high bit. Such a game has a prefix but never an app manifest.
const SHORTCUT_APPID_MIN: u32 = 1 << 31;

/// Claims each `steamapps/compatdata/<appid>` directory as its own Item.
pub const PREFIX: Detector = Detector {
    id: "proton-prefix",
    label: "Proton prefix",
    signature: Signature::SteamLibraryChild { dir: "compatdata" },
    category: Category::LargeFilesGames,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: game_not_installed,
    note: Some("Can hold save games."),
};

/// Claims each `steamapps/shadercache/<appid>` directory as its own Item.
pub const SHADER_CACHE: Detector = Detector {
    id: "steam-shader-cache",
    label: "Shader cache",
    signature: Signature::SteamLibraryChild { dir: "shadercache" },
    category: Category::LargeFilesGames,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// One Steam library folder and the text of each `appmanifest_*.acf` in its
/// `steamapps`, as the engine read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamLibrary {
    /// The library folder, the one holding `steamapps`.
    pub path: PathBuf,
    /// The text of each app manifest in it.
    pub manifests: Vec<String>,
}

/// The Steam library folders to look in: `.local/share/Steam`,
/// `.steam/steam` and the Flatpak's
/// `.var/app/com.valvesoftware.Steam/.local/share/Steam` under `home`, then
/// [`HostContext::steam_libraries`], each once, in that order.
///
/// A path that is not absolute, holds a `..` component, is not valid UTF-8
/// or holds a control or bidi formatting character is dropped.
pub fn library_roots(home: &Path, host: &HostContext) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let candidates = DEFAULT_ROOTS
        .iter()
        .map(|root| home.join(root))
        .chain(host.steam_libraries.iter().cloned());
    for root in candidates {
        if is_usable_root(&root) && !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// One amber, unavailable Item per game in `libraries`, removed only in
/// Steam ([`CleanMethod::in_steam`]).
///
/// A manifest [`AppManifest::parse`] cannot read is skipped, as is one whose
/// `installdir` is empty, `.`, holds a `/` or `..`, or a control or bidi
/// formatting character, and every library a [`library_roots`] would drop.
/// An app id listed in two libraries is kept in the first only. The Item's
/// path is `<library>/steamapps/common/<installdir>`, its size the
/// manifest's `SizeOnDisk`, and its staleness the manifest's `LastPlayed`, or
/// Unknown for a game never played.
pub fn games(libraries: &[SteamLibrary]) -> Vec<Item> {
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for library in libraries.iter().filter(|l| is_usable_root(&l.path)) {
        for manifest in library
            .manifests
            .iter()
            .filter_map(|m| AppManifest::parse(m))
        {
            if is_usable_installdir(&manifest.installdir) && seen.insert(manifest.appid) {
                items.push(game_item(&library.path, manifest));
            }
        }
    }
    items
}

/// The app ids of every manifest in `libraries` that
/// [`AppManifest::parse`] reads: what the engine puts in
/// [`HostContext::steam_apps`].
pub fn installed_appids(libraries: &[SteamLibrary]) -> BTreeSet<u32> {
    libraries
        .iter()
        .flat_map(|l| &l.manifests)
        .filter_map(|m| AppManifest::parse(m))
        .map(|m| m.appid)
        .collect()
}

/// Whether the candidate is a [`Signature::SteamLibraryChild`] of `dir`: an
/// app id directly inside `<root>/steamapps/<dir>` for a root in
/// [`library_roots`].
pub(super) fn is_library_child(c: &Candidate<'_>, dir: &str) -> bool {
    if c.dir.name().and_then(appid).is_none() {
        return false;
    }
    let Some(parent) = c.dir.path.parent() else {
        return false;
    };
    let shaped = parent.file_name() == Some(dir.as_ref())
        && parent.parent().and_then(Path::file_name) == Some("steamapps".as_ref());
    shaped
        && library_roots(c.home, c.host)
            .iter()
            .any(|root| parent == root.join("steamapps").join(dir))
}

/// The app id a directory name is: ASCII digits only, fitting a `u32`, with
/// no leading zero, as Steam writes it. `0570` is not app 570.
fn appid(name: &str) -> Option<u32> {
    let digits = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
    let padded = name.len() > 1 && name.starts_with('0');
    (digits && !padded).then(|| name.parse().ok()).flatten()
}

/// Whether the prefix's game is not installed: the host read the installed
/// app ids and this one is not among them. Never for a non-Steam shortcut,
/// which has no manifest to find.
fn game_not_installed(c: &Candidate<'_>) -> bool {
    let Some(id) = c.dir.name().and_then(appid) else {
        return false;
    };
    id < SHORTCUT_APPID_MIN
        && c.host
            .steam_apps
            .as_ref()
            .is_some_and(|installed| !installed.contains(&id))
}

fn is_usable_root(path: &Path) -> bool {
    path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
        && path
            .to_str()
            .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
}

fn is_usable_installdir(dir: &str) -> bool {
    !dir.is_empty()
        && dir != "."
        && !dir.contains('/')
        && !dir.contains("..")
        && !dir.chars().any(is_unsafe_display_char)
}

fn game_item(library: &Path, manifest: AppManifest) -> Item {
    let path = library
        .join("steamapps")
        .join("common")
        .join(&manifest.installdir);
    let name = manifest
        .name
        .chars()
        .map(|c| {
            if is_unsafe_display_char(c) {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect();
    Item {
        agent_worktree: None,
        path,
        category: GAME_CATEGORY,
        safety: Safety::YourCall,
        clean: CleanMethod::in_steam(manifest.appid),
        size_bytes: manifest.size_on_disk,
        staleness: if manifest.last_played > 0 {
            Staleness::Explicit {
                at: manifest.last_played,
            }
        } else {
            Staleness::Unknown
        },
        orphaned: false,
        project: None,
        detector: GAME_ID,
        label: GAME_LABEL,
        recurrence_tip: None,
        note: None,
        owner: None,
        unavailable: Some(GAME_UNAVAILABLE),
        toolchain: None,
        snapshot: None,
        game: Some(SteamGame {
            appid: manifest.appid,
            name,
            library: library.to_path_buf(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{matches_at, Tree, HOME};
    use crate::detectors::scan::known_roots;
    use crate::detectors::REGISTRY;
    use crate::domain::{
        preselected, ItemId, Plan, PlanError, ProjectContext, ScanResult, Settings, STEAM_MOVE_URL,
    };

    const NOW: i64 = 1_800_000_000;
    const DEFAULT_LIBRARY: &str = "/home/ana/.local/share/Steam";
    const SECOND_LIBRARY: &str = "/mnt/games/SteamLibrary";

    // Hand-written in the shape Steam writes them; not captured from a real
    // Steam client.
    const DOTA: &str = include_str!("../adapters/fixtures/steam/appmanifest_570.acf.txt");
    const PORTAL: &str = include_str!("../adapters/fixtures/steam/appmanifest_620.acf.txt");
    const CYBERPUNK: &str = include_str!("../adapters/fixtures/steam/appmanifest_1091500.acf.txt");
    const LIBRARIES: &str = include_str!("../adapters/fixtures/steam/libraryfolders.vdf.txt");

    fn fixture_libraries() -> Vec<SteamLibrary> {
        let paths = crate::adapters::vdf::library_paths(LIBRARIES);
        let [first, second] = paths.as_slice() else {
            panic!("two libraries: {paths:?}");
        };
        vec![
            SteamLibrary {
                path: first.clone(),
                manifests: vec![DOTA.into(), PORTAL.into()],
            },
            SteamLibrary {
                path: second.clone(),
                manifests: vec![CYBERPUNK.into()],
            },
        ]
    }

    fn host(libraries: &[&str], apps: Option<&[u32]>) -> HostContext {
        HostContext {
            steam_libraries: libraries.iter().map(PathBuf::from).collect(),
            steam_apps: apps.map(|ids| ids.iter().copied().collect()),
            ..HostContext::default()
        }
    }

    fn scan(tree: &Tree, host: &HostContext) -> Vec<Item> {
        tree.scan(REGISTRY, &ProjectContext::default(), Path::new(HOME), host)
    }

    fn manifest(appid: u32, installdir: &str) -> String {
        format!(
            "\"AppState\" {{ \"appid\" \"{appid}\" \"name\" \"G\" \"installdir\" \"{installdir}\" \"SizeOnDisk\" \"1\" }}"
        )
    }

    #[test]
    fn two_libraries_and_three_manifests_are_three_amber_games() {
        let items = games(&fixture_libraries());
        let found: Vec<_> = items
            .iter()
            .map(|i| {
                let game = i.game.as_ref().unwrap();
                (
                    game.appid,
                    game.name.as_str(),
                    game.library.to_str().unwrap(),
                    i.path.to_str().unwrap(),
                    i.size_bytes,
                    i.staleness.clone(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    570,
                    "Dota 2",
                    DEFAULT_LIBRARY,
                    "/home/ana/.local/share/Steam/steamapps/common/dota 2 beta",
                    39_512_345_678,
                    Staleness::Explicit { at: 1_730_000_000 },
                ),
                (
                    620,
                    "Portal 2",
                    DEFAULT_LIBRARY,
                    "/home/ana/.local/share/Steam/steamapps/common/Portal 2",
                    12_873_293_463,
                    Staleness::Unknown,
                ),
                (
                    1_091_500,
                    "Cyberpunk 2077 \"Ultimate\"",
                    SECOND_LIBRARY,
                    "/mnt/games/SteamLibrary/steamapps/common/Cyberpunk 2077",
                    70_867_181_568,
                    Staleness::Explicit { at: 1_726_000_000 },
                ),
            ]
        );
        for item in &items {
            assert_eq!(item.safety, Safety::YourCall);
            assert_eq!(item.category, Category::LargeFilesGames);
            assert_eq!((item.detector, item.label), (GAME_ID, GAME_LABEL));
            assert_eq!(item.unavailable, Some(GAME_UNAVAILABLE));
            assert!(!item.orphaned);
            assert!(!preselected(item, NOW, &Settings::default()));
        }
    }

    #[test]
    fn every_game_is_removed_only_in_steam() {
        for item in games(&fixture_libraries()) {
            let appid = item.game.as_ref().unwrap().appid;
            let CleanMethod::InSteam { actions } = &item.clean else {
                panic!("not in-steam: {:?}", item.clean);
            };
            let urls: Vec<_> = actions.iter().map(|a| a.url.as_str()).collect();
            assert_eq!(
                urls,
                [
                    format!("steam://uninstall/{appid}").as_str(),
                    STEAM_MOVE_URL
                ]
            );
            assert!(item.clean.commands().is_empty());
            assert!(!item.clean.display().contains("rm"));
            assert!(!item.needs_root());
        }
    }

    #[test]
    fn a_plan_refuses_a_game() {
        let items = games(&fixture_libraries());
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        assert_eq!(
            Plan::from_selection(&scan, &[ItemId(1)], &[]),
            Err(PlanError::Unavailable { item: ItemId(1) })
        );
    }

    #[test]
    fn an_unsafe_installdir_and_a_repeated_appid_are_skipped() {
        let libraries = [
            SteamLibrary {
                path: PathBuf::from("/a"),
                manifests: [
                    manifest(1, ""),
                    manifest(2, "."),
                    manifest(3, "../../etc"),
                    manifest(4, "a/b"),
                    manifest(5, "x\u{202e}y"),
                    manifest(6, "ok"),
                    "not a manifest".into(),
                ]
                .into(),
            },
            SteamLibrary {
                path: PathBuf::from("/b"),
                manifests: vec![manifest(6, "again"), manifest(1, "fine")],
            },
            SteamLibrary {
                path: PathBuf::from("relative"),
                manifests: vec![manifest(7, "lost")],
            },
        ];
        let paths: Vec<_> = games(&libraries).into_iter().map(|i| i.path).collect();
        assert_eq!(
            paths,
            [
                PathBuf::from("/a/steamapps/common/ok"),
                PathBuf::from("/b/steamapps/common/fine"),
            ]
        );
        assert_eq!(
            installed_appids(&libraries),
            BTreeSet::from([1, 2, 3, 4, 5, 6, 7])
        );
    }

    #[test]
    fn an_unsafe_character_in_a_name_is_replaced() {
        let libraries = [SteamLibrary {
            path: PathBuf::from("/a"),
            manifests: vec![
                "\"AppState\" { \"appid\" \"1\" \"name\" \"a\u{202e}b\" \"installdir\" \"g\" \"SizeOnDisk\" \"1\" }".into(),
            ],
        }];
        assert_eq!(
            games(&libraries)[0].game.as_ref().unwrap().name,
            "a\u{FFFD}b"
        );
    }

    #[test]
    fn library_roots_are_the_defaults_then_the_hosts_each_once() {
        let host = host(
            &[
                SECOND_LIBRARY,
                DEFAULT_LIBRARY,
                "relative",
                "/x/../y",
                "/a\u{202e}b",
            ],
            None,
        );
        assert_eq!(
            library_roots(Path::new(HOME), &host),
            [
                PathBuf::from(DEFAULT_LIBRARY),
                PathBuf::from("/home/ana/.steam/steam"),
                PathBuf::from("/home/ana/.var/app/com.valvesoftware.Steam/.local/share/Steam"),
                PathBuf::from(SECOND_LIBRARY),
            ]
        );
    }

    #[test]
    fn only_an_appid_directly_inside_compatdata_or_shadercache_matches() {
        let compat = "/home/ana/.local/share/Steam/steamapps/compatdata";
        assert!(matches_at(&PREFIX, &format!("{compat}/570")));
        assert!(matches_at(
            &PREFIX,
            "/home/ana/.steam/steam/steamapps/compatdata/570"
        ));
        assert!(matches_at(
            &SHADER_CACHE,
            "/home/ana/.local/share/Steam/steamapps/shadercache/570"
        ));
        for path in [
            compat.to_owned(),
            format!("{compat}/foo"),
            format!("{compat}/570a"),
            format!("{compat}/+570"),
            format!("{compat}/99999999999"),
            format!("{compat}/570/pfx"),
            "/home/ana/.local/share/Steam/steamapps/shadercache/570".to_owned(),
            "/home/ana/.local/share/Steam/compatdata/570".to_owned(),
            "/home/ana/other/steamapps/compatdata/570".to_owned(),
            "/mnt/games/SteamLibrary/steamapps/compatdata/570".to_owned(),
        ] {
            assert!(!matches_at(&PREFIX, &path), "{path}");
        }
    }

    #[test]
    fn a_prefix_without_a_manifest_is_orphaned_amber_and_never_preselected() {
        let tree = Tree::new(HOME)
            .file(
                ".local/share/Steam/steamapps/compatdata/570/pfx/user.reg",
                100,
            )
            .file(
                ".local/share/Steam/steamapps/compatdata/999/pfx/user.reg",
                200,
            )
            .file(
                ".local/share/Steam/steamapps/compatdata/3000000000/pfx/user.reg",
                300,
            );
        let items = scan(&tree, &host(&[], Some(&[570])));
        let found: Vec<_> = items
            .iter()
            .map(|i| (i.path.file_name().unwrap().to_str().unwrap(), i.orphaned))
            .collect();
        assert_eq!(
            found,
            [("3000000000", false), ("570", false), ("999", true)]
        );
        for item in &items {
            assert_eq!(item.detector, PREFIX.id);
            assert_eq!(item.safety, Safety::YourCall);
            assert_eq!(item.category, Category::LargeFilesGames);
            assert_eq!(item.note, Some("Can hold save games."));
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: item.path.clone()
                }
            );
            assert!(!preselected(item, NOW, &Settings::default()));
        }
    }

    #[test]
    fn no_prefix_is_orphaned_when_the_manifests_were_not_read() {
        let tree = Tree::new(HOME)
            .file(
                ".local/share/Steam/steamapps/compatdata/570/pfx/user.reg",
                100,
            )
            .file(
                ".local/share/Steam/steamapps/compatdata/999/pfx/user.reg",
                200,
            );
        let items = scan(&tree, &host(&[], None));
        assert_eq!(items.len(), 2, "{items:?}");
        assert!(items.iter().all(|i| !i.orphaned));
    }

    #[test]
    fn a_shader_cache_regenerates_and_is_removed_as_one_tree() {
        let tree = Tree::new(HOME).file(
            ".local/share/Steam/steamapps/shadercache/570/fozpipelinesv6/steam_pipeline_cache.foz",
            100,
        );
        let items = scan(&tree, &host(&[], Some(&[])));
        let [item] = items.as_slice() else {
            panic!("one shader cache: {items:?}");
        };
        assert_eq!(item.detector, SHADER_CACHE.id);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.category, Category::LargeFilesGames);
        assert!(!item.orphaned);
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.local/share/Steam/steamapps/shadercache/570"
        );
    }

    #[test]
    fn non_appid_children_and_the_parents_are_not_claimed() {
        let tree = Tree::new(HOME)
            .file(".local/share/Steam/steamapps/compatdata/foo/file", 100)
            .file(".local/share/Steam/steamapps/compatdata/loose", 100)
            .file(".local/share/Steam/steamapps/compatdata/0570/file", 100)
            .file(
                ".local/share/Steam/steamapps/common/Portal 2/portal2.sh",
                100,
            );
        assert_eq!(scan(&tree, &host(&[], Some(&[]))), []);
    }

    #[test]
    fn a_prefix_in_a_second_library_is_claimed_only_when_the_host_lists_it() {
        let tree = Tree::new("/").file(
            "mnt/games/SteamLibrary/steamapps/compatdata/1091500/pfx/user.reg",
            100,
        );
        let path = PathBuf::from("/mnt/games/SteamLibrary/steamapps/compatdata/1091500");
        let listed: Vec<_> = scan(&tree, &host(&[SECOND_LIBRARY], Some(&[1_091_500])))
            .into_iter()
            .map(|i| (i.path, i.detector, i.orphaned))
            .collect();
        assert_eq!(listed, [(path, PREFIX.id, false)]);
        assert_eq!(scan(&tree, &host(&[], None)), []);
    }

    #[test]
    fn known_roots_list_each_librarys_dir_as_a_pattern() {
        let roots = known_roots(
            &SHADER_CACHE,
            Path::new(HOME),
            &host(&[SECOND_LIBRARY], None),
        );
        assert!(roots.exact.is_empty());
        assert_eq!(
            roots.patterns,
            [
                PathBuf::from("/home/ana/.local/share/Steam/steamapps/shadercache/*"),
                PathBuf::from("/home/ana/.steam/steam/steamapps/shadercache/*"),
                PathBuf::from(
                    "/home/ana/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/shadercache/*"
                ),
                PathBuf::from("/mnt/games/SteamLibrary/steamapps/shadercache/*"),
            ]
        );
    }
}
