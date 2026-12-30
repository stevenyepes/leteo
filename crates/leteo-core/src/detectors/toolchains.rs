//! Installed toolchain versions: which manager, tool and version a claimed
//! version directory is.
//!
//! `identity` reads them from the directory's path alone, so every
//! toolchain detector's Item gets one through [`Claim::item`](super::Claim::item).
//! After the walk, [`flag_unpinned`] marks the versions no pin keeps. When a
//! version was installed is its directory's mtime, which the engine records
//! for the directories [`holds_versions`] names.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::{matches_pattern, remove_tree, Candidate};
use crate::adapters::pins::indexes_pins_at;
use crate::domain::{
    canonical_tool, uninstalls_exactly, CleanMethod, DeniedPath, Item, Pin, PinIndex, Toolchain,
    ToolchainDefaults, ToolchainManager,
};

/// The directories whose children the toolchain detectors claim, relative to
/// home: each detector's pattern without its last component.
const VERSION_PARENTS: [&str; 6] = [
    ".local/share/mise/installs/*",
    ".asdf/installs/*",
    ".nvm/versions/node",
    ".pyenv/versions",
    ".sdkman/candidates/*",
    ".rustup/toolchains",
];

/// Whether the children of `dir` are installed toolchain versions, so the
/// engine records their mtimes in
/// [`DirEvidence::dir_mtimes`](crate::domain::DirEvidence::dir_mtimes), where
/// [`Toolchain::installed_at`] is read from.
pub fn holds_versions(dir: &Path, home: &Path) -> bool {
    dir.strip_prefix(home).is_ok_and(|below| {
        VERSION_PARENTS
            .iter()
            .any(|parent| matches_pattern(below, Path::new(parent)))
    })
}

/// The toolchain the directory claimed by `detector_id` holds: the version is
/// its name as on disk, and the tool comes from its parent's name (mise,
/// asdf, SDKMAN!) or from the manager (nvm, pyenv, rustup). `unpinned` is
/// always `false` here.
///
/// `None` for any other detector, and when the version name starts with `.`,
/// is SDKMAN!'s `current` link, is a mise tool directory holding `-` or `@`
/// (an escaped backend tool), or either name is not UTF-8.
pub(crate) fn identity(detector_id: &str, c: &Candidate<'_>) -> Option<Toolchain> {
    let version = c.dir.name()?;
    if version.starts_with('.') {
        return None;
    }
    let tool_dir = || c.dir.path.parent()?.file_name()?.to_str();
    let (manager, tool) = match detector_id {
        "mise-install" => {
            let tool = tool_dir()?;
            if tool.contains(['-', '@']) {
                return None;
            }
            (ToolchainManager::Mise, canonical_tool(tool))
        }
        "asdf-install" => (ToolchainManager::Asdf, canonical_tool(tool_dir()?)),
        "nvm-node" => (ToolchainManager::Nvm, "node".to_owned()),
        "pyenv-version" => (ToolchainManager::Pyenv, "python".to_owned()),
        "sdkman-candidate" if version != "current" => {
            (ToolchainManager::Sdkman, canonical_tool(tool_dir()?))
        }
        "rustup-toolchain" => (ToolchainManager::Rustup, "rust".to_owned()),
        _ => return None,
    };
    Some(Toolchain {
        manager,
        tool,
        version: version.to_owned(),
        installed_at: c.parent.and_then(|p| p.dir_mtime(version)),
        unpinned: false,
    })
}

/// How a toolchain manager's version directory is cleaned: `argv`, its
/// uninstall command, shown with the directory it removes, when its program is
/// on the host and [`uninstalls_exactly`] says it removes that directory and
/// no other; else the directory is removed as one tree.
pub(super) fn uninstall_or_remove(c: &Candidate<'_>, argv: &[&str]) -> CleanMethod {
    let on_host = argv.first().is_some_and(|p| c.host.has_command(p));
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    if on_host && uninstalls_exactly(&argv, &c.dir.path, c.home) {
        CleanMethod::ToolCommandAt {
            argv,
            path: c.dir.path.clone(),
        }
    } else {
        remove_tree(c)
    }
}

/// Sets `unpinned` on every Item that has a toolchain; Items without one are
/// untouched. The flag fails closed: `unpinned` is `false`
///
/// - when its manager's default in `defaults` was not read;
/// - for every Item, when some pin's tool could not be told: an any-tool
///   unknown in `pins`, a tool key holding `:` that names no tool, or a
///   `denied` directory under `home` (not `home` itself) whose pins would
///   have been indexed (D124);
/// - for every Item of a tool, when a pin for that tool could not be read
///   (in `pins`, or in its own manager's default), or when an alias pin for
///   it names none of its versions in `items`;
/// - when a version pin for its tool matches its version, from `pins` or
///   from its own manager's default.
///
/// It is `true` otherwise.
///
/// A tool key holding `:` is a mise backend (D125): `asdf:x` and `vfox:x`
/// name `x`, `aqua:a/…/b` names `b`, and every other one names no tool. An
/// alias is a non-rust pin that, after one leading `v` is stripped, does not
/// start with an ASCII digit (`lts/*`, `latest`, `system`); it resolves only
/// to a version named exactly as it is.
///
/// A rust pin `p` matches `v` when `v == p` or `v` starts with `p` and `-`.
/// Any other pin matches after one leading `v` is stripped from each side:
/// when the two are equal, when `v` continues `p` with `-`, or when `p` is
/// dot-separated digits and `v` continues it with `.`. So `3.12` matches
/// `3.12.1` but not `3.120.0`.
pub fn flag_unpinned(
    items: &mut [Item],
    pins: &PinIndex,
    defaults: &ToolchainDefaults,
    denied: &[DeniedPath],
    home: &Path,
) {
    let mut any_tool_unknown = !pins.unknown_any_tool().is_empty()
        || denied.iter().any(|d| hides_pins(Path::new(&d.path), home));
    let mut indexed: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (key, versions) in pins.pinned() {
        match tool_of_key(key) {
            Some(tool) => indexed
                .entry(tool)
                .or_default()
                .extend(versions.keys().map(String::as_str)),
            None => any_tool_unknown = true,
        }
    }
    let mut unknown_tools = BTreeSet::new();
    for (key, projects) in pins.unknown() {
        match tool_of_key(key) {
            Some(tool) if !projects.is_empty() => {
                unknown_tools.insert(tool);
            }
            Some(_) => {}
            None => any_tool_unknown = true,
        }
    }
    let installed: BTreeSet<(String, String)> = items
        .iter()
        .filter_map(|i| i.toolchain.as_ref())
        .map(|t| (t.tool.clone(), t.version.clone()))
        .collect();

    for t in items.iter_mut().filter_map(|i| i.toolchain.as_mut()) {
        let Some(default) = default_of(defaults, t.manager) else {
            t.unpinned = false;
            continue;
        };
        if any_tool_unknown || unknown_tools.contains(&t.tool) {
            t.unpinned = false;
            continue;
        }
        let mut default_unknown = false;
        let mut defaulted = Vec::new();
        for pin in default {
            match pin {
                Pin::Version { tool, version } => match tool_of_key(tool) {
                    Some(tool) if tool == t.tool => defaulted.push(version.as_str()),
                    Some(_) => {}
                    None => default_unknown = true,
                },
                Pin::Unknown { tool } => {
                    default_unknown |= tool
                        .as_deref()
                        .and_then(tool_of_key)
                        .is_none_or(|tool| tool == t.tool);
                }
            }
        }
        let rust = t.tool == "rust";
        let candidates = || {
            indexed
                .get(&t.tool)
                .into_iter()
                .flatten()
                .copied()
                .chain(defaulted.iter().copied())
        };
        let unresolved_alias = !rust
            && candidates()
                .any(|pin| is_alias(pin) && !installed.contains(&(t.tool.clone(), pin.to_owned())));
        let pinned = candidates().any(|pin| version_matches(rust, &t.version, pin));
        t.unpinned = !default_unknown && !unresolved_alias && !pinned;
    }
}

/// Whether the walk being denied `path` hid pins from the index: it is under
/// `home`, is not `home` itself, and is where pins are indexed (D124).
fn hides_pins(path: &Path, home: &Path) -> bool {
    path.starts_with(home) && path != home && indexes_pins_at(path, home)
}

/// The canonical tool a pin's tool key names; `None` when it is a mise
/// backend key that names no tool (see [`flag_unpinned`]).
fn tool_of_key(key: &str) -> Option<String> {
    let key = canonical_tool(key);
    let Some((backend, rest)) = key.split_once(':') else {
        return Some(key);
    };
    let name = match backend {
        "asdf" | "vfox" if !rest.contains('/') => rest,
        "aqua" => rest.rsplit_once('/')?.1,
        _ => return None,
    };
    (!name.is_empty() && !name.contains(':')).then(|| canonical_tool(name))
}

/// Whether the non-rust `pin` is an alias: after one leading `v` is
/// stripped, it does not start with an ASCII digit.
fn is_alias(pin: &str) -> bool {
    let pin = pin.strip_prefix('v').unwrap_or(pin);
    !pin.starts_with(|c: char| c.is_ascii_digit())
}

/// `manager`'s default pins; `None` when they were not read.
fn default_of(defaults: &ToolchainDefaults, manager: ToolchainManager) -> Option<&[Pin]> {
    match manager {
        ToolchainManager::Mise => defaults.mise.as_deref(),
        ToolchainManager::Asdf => defaults.asdf.as_deref(),
        ToolchainManager::Nvm => defaults.nvm.as_deref(),
        ToolchainManager::Pyenv => defaults.pyenv.as_deref(),
        ToolchainManager::Sdkman => defaults.sdkman.as_deref(),
        ToolchainManager::Rustup => defaults.rustup.as_deref(),
    }
}

/// Whether `pin` keeps the installed `version` (see [`flag_unpinned`]).
fn version_matches(rust: bool, version: &str, pin: &str) -> bool {
    if rust {
        return version
            .strip_prefix(pin)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
    }
    let version = version.strip_prefix('v').unwrap_or(version);
    let pin = pin.strip_prefix('v').unwrap_or(pin);
    version.strip_prefix(pin).is_some_and(|rest| {
        rest.is_empty() || rest.starts_with('-') || (rest.starts_with('.') && is_dotted_digits(pin))
    })
}

/// Whether `s` is one or more runs of ASCII digits joined by single dots.
fn is_dotted_digits(s: &str) -> bool {
    s.split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::pins::{mise_toml, nvmrc, python_version, tool_versions};
    use crate::adapters::toolchain_defaults::{rustup_settings, sdkman_current};
    use crate::domain::{
        Category, CleanMethod, DeniedReason, DirEvidence, HostContext, ProjectContext, Safety,
        Staleness,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    fn identity_at(detector_id: &str, path: &str) -> Option<Toolchain> {
        identity_beside(detector_id, path, None)
    }

    fn identity_beside(
        detector_id: &str,
        path: &str,
        parent: Option<&DirEvidence>,
    ) -> Option<Toolchain> {
        let dir = DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        };
        let (project, host) = (ProjectContext::default(), HostContext::default());
        identity(
            detector_id,
            &Candidate {
                dir: &dir,
                parent,
                grandparent: None,
                project: &project,
                home: Path::new("/home/ana"),
                host: &host,
            },
        )
    }

    fn tool_and_version(t: Option<Toolchain>) -> Option<(ToolchainManager, String, String)> {
        t.map(|t| (t.manager, t.tool, t.version))
    }

    #[test]
    fn each_manager_maps_its_dir_to_a_tool_and_version() {
        let cases = [
            (
                "mise-install",
                "/home/ana/.local/share/mise/installs/node/20.11.0",
                ToolchainManager::Mise,
                "node",
                "20.11.0",
            ),
            (
                "asdf-install",
                "/home/ana/.asdf/installs/nodejs/18.20.0",
                ToolchainManager::Asdf,
                "node",
                "18.20.0",
            ),
            (
                "nvm-node",
                "/home/ana/.nvm/versions/node/v20.11.0",
                ToolchainManager::Nvm,
                "node",
                "v20.11.0",
            ),
            (
                "pyenv-version",
                "/home/ana/.pyenv/versions/3.12.1",
                ToolchainManager::Pyenv,
                "python",
                "3.12.1",
            ),
            (
                "sdkman-candidate",
                "/home/ana/.sdkman/candidates/java/21.0.2-tem",
                ToolchainManager::Sdkman,
                "java",
                "21.0.2-tem",
            ),
            (
                "rustup-toolchain",
                "/home/ana/.rustup/toolchains/stable-x86_64-unknown-linux-gnu",
                ToolchainManager::Rustup,
                "rust",
                "stable-x86_64-unknown-linux-gnu",
            ),
        ];
        for (id, path, manager, tool, version) in cases {
            assert_eq!(
                tool_and_version(identity_at(id, path)),
                Some((manager, tool.to_owned(), version.to_owned())),
                "{id}"
            );
        }
    }

    #[test]
    fn installed_at_is_the_parents_record_of_the_version_dir() {
        let parent = DirEvidence {
            path: PathBuf::from("/home/ana/.pyenv/versions"),
            dir_mtimes: BTreeMap::from([("3.12.1".into(), 1_700_000_000)]),
            ..DirEvidence::default()
        };
        let path = "/home/ana/.pyenv/versions/3.12.1";
        let with = identity_beside("pyenv-version", path, Some(&parent));
        assert_eq!(
            with.map(|t| (t.installed_at, t.unpinned)),
            Some((Some(1_700_000_000), false))
        );
        let without = identity_at("pyenv-version", path);
        assert_eq!(without.map(|t| t.installed_at), Some(None));
    }

    #[test]
    fn a_dot_name_is_no_toolchain() {
        for (id, path) in [
            ("nvm-node", "/home/ana/.nvm/versions/node/.cache"),
            ("pyenv-version", "/home/ana/.pyenv/versions/.tmp"),
            (
                "mise-install",
                "/home/ana/.local/share/mise/installs/node/.mise-tmp",
            ),
            ("rustup-toolchain", "/home/ana/.rustup/toolchains/.tmp"),
        ] {
            assert_eq!(identity_at(id, path), None, "{path}");
        }
    }

    #[test]
    fn sdkmans_current_link_is_no_toolchain() {
        assert_eq!(
            identity_at(
                "sdkman-candidate",
                "/home/ana/.sdkman/candidates/java/current"
            ),
            None
        );
    }

    #[test]
    fn a_mise_tool_dir_holding_a_dash_or_at_is_no_toolchain() {
        for tool in ["ubi-foo", "npm-prettier", "aqua@cli"] {
            let path = format!("/home/ana/.local/share/mise/installs/{tool}/1.0.0");
            assert_eq!(identity_at("mise-install", &path), None, "{tool}");
        }
    }

    #[test]
    fn an_unrelated_detector_has_no_toolchain() {
        for id in ["cargo-target", "node-modules", ""] {
            assert_eq!(
                identity_at(id, "/home/ana/.nvm/versions/node/v20.11.0"),
                None,
                "{id}"
            );
        }
    }

    /// An Item of `manager` holding `version` of `tool`, not yet flagged.
    fn toolchain_item(manager: ToolchainManager, tool: &str, version: &str) -> Item {
        let path = PathBuf::from(format!("/home/ana/toolchains/{tool}/{version}"));
        Item {
            path: path.clone(),
            category: Category::PackageCaches,
            safety: Safety::YourCall,
            clean: CleanMethod::RemoveTree { path },
            size_bytes: 1,
            staleness: Staleness::Unknown,
            orphaned: false,
            project: None,
            detector: "toolchain",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: Some(Toolchain {
                manager,
                tool: tool.to_owned(),
                version: version.to_owned(),
                installed_at: None,
                unpinned: false,
            }),
            snapshot: None,
            game: None,
            agent_worktree: None,
        }
    }

    /// Every manager's default read, and none set.
    fn read_with_no_default() -> ToolchainDefaults {
        ToolchainDefaults {
            mise: Some(Vec::new()),
            asdf: Some(Vec::new()),
            nvm: Some(Vec::new()),
            pyenv: Some(Vec::new()),
            sdkman: Some(Vec::new()),
            rustup: Some(Vec::new()),
        }
    }

    fn index_pinning(tool: &str, version: &str) -> PinIndex {
        let mut index = PinIndex::default();
        let pin = Pin::Version {
            tool: tool.to_owned(),
            version: version.to_owned(),
        };
        index.insert(Path::new("/home/ana/code/app"), [pin]);
        index
    }

    fn index_of(pins: Vec<Pin>) -> PinIndex {
        let mut index = PinIndex::default();
        index.insert(Path::new("/home/ana/code/app"), pins);
        index
    }

    fn unknown_for(tool: Option<&str>) -> Pin {
        Pin::Unknown {
            tool: tool.map(str::to_owned),
        }
    }

    /// Each Item's version and its flag, after the pass.
    fn flags(
        items: Vec<Item>,
        pins: &PinIndex,
        defaults: &ToolchainDefaults,
    ) -> Vec<(String, bool)> {
        flags_beside(items, pins, defaults, &[])
    }

    /// [`flags`], with the walk unable to read `denied`.
    fn flags_beside(
        mut items: Vec<Item>,
        pins: &PinIndex,
        defaults: &ToolchainDefaults,
        denied: &[DeniedPath],
    ) -> Vec<(String, bool)> {
        flag_unpinned(&mut items, pins, defaults, denied, Path::new("/home/ana"));
        items
            .into_iter()
            .filter_map(|i| i.toolchain)
            .map(|t| (t.version, t.unpinned))
            .collect()
    }

    fn every_manager_item() -> Vec<Item> {
        vec![
            toolchain_item(ToolchainManager::Mise, "node", "20.11.0"),
            toolchain_item(ToolchainManager::Asdf, "node", "18.20.0"),
            toolchain_item(ToolchainManager::Nvm, "node", "v16.20.2"),
            toolchain_item(ToolchainManager::Pyenv, "python", "3.12.1"),
            toolchain_item(ToolchainManager::Sdkman, "java", "21.0.2-tem"),
            toolchain_item(
                ToolchainManager::Rustup,
                "rust",
                "stable-x86_64-unknown-linux-gnu",
            ),
        ]
    }

    #[test]
    fn no_flag_when_the_managers_default_was_not_read() {
        let flagged = flags(
            every_manager_item(),
            &PinIndex::default(),
            &ToolchainDefaults::default(),
        );
        assert_eq!(flagged.len(), 6);
        assert!(flagged.iter().all(|(_, unpinned)| !unpinned), "{flagged:?}");
        // Read, the same Items are flagged: the empty index pins nothing.
        let flagged = flags(
            every_manager_item(),
            &PinIndex::default(),
            &read_with_no_default(),
        );
        assert!(flagged.iter().all(|(_, unpinned)| *unpinned), "{flagged:?}");
    }

    #[test]
    fn an_item_with_no_toolchain_is_untouched() {
        let mut item = toolchain_item(ToolchainManager::Nvm, "node", "v20.11.0");
        item.toolchain = None;
        let mut items = vec![item.clone()];
        flag_unpinned(
            &mut items,
            &PinIndex::default(),
            &read_with_no_default(),
            &[],
            Path::new("/home/ana"),
        );
        assert_eq!(items, vec![item]);
    }

    #[test]
    fn prefix_pins_match_whole_numeric_components() {
        use ToolchainManager::{Mise, Nvm, Pyenv, Rustup};
        let cases = [
            (Nvm, "node", "20", "v20.11.0", true),
            (Mise, "node", "v20.11.0", "20.11.0", true),
            (Pyenv, "python", "3.12", "3.12.1", true),
            (Pyenv, "python", "3.12", "3.120.0", false),
            (
                Rustup,
                "rust",
                "stable",
                "stable-x86_64-unknown-linux-gnu",
                true,
            ),
            (
                Rustup,
                "rust",
                "1.75",
                "1.75.0-x86_64-unknown-linux-gnu",
                false,
            ),
            (
                Rustup,
                "rust",
                "nightly-2024-01-01",
                "nightly-2024-01-01-x86_64-unknown-linux-gnu",
                true,
            ),
        ];
        for (manager, tool, pin, version, pinned) in cases {
            let items = vec![toolchain_item(manager, tool, version)];
            let flagged = flags(items, &index_pinning(tool, pin), &read_with_no_default());
            assert_eq!(
                flagged,
                [(version.to_owned(), !pinned)],
                "{tool} pin {pin} vs {version}"
            );
        }
        // An SDKMAN! pin names one vendor build: it protects only that dir.
        let items = [
            "21.0.2-tem",
            "21.0.2-graal",
            "21.0.1-tem",
            "21.0.2",
            "17.0.9-tem",
        ]
        .map(|v| toolchain_item(ToolchainManager::Sdkman, "java", v))
        .to_vec();
        let flagged = flags(
            items,
            &index_pinning("java", "21.0.2-tem"),
            &read_with_no_default(),
        );
        let protected: Vec<_> = flagged
            .iter()
            .filter(|(_, unpinned)| !unpinned)
            .map(|(v, _)| v.as_str())
            .collect();
        assert_eq!(protected, ["21.0.2-tem"]);
    }

    #[test]
    fn the_global_default_counts_as_pinned_for_its_manager() {
        use ToolchainManager::{Asdf, Mise, Nvm, Pyenv, Rustup, Sdkman};
        let cases = [
            (
                Rustup,
                "rust",
                "stable-x86_64-unknown-linux-gnu",
                rustup_settings("default_toolchain = \"stable\"\n"),
            ),
            (
                Sdkman,
                "java",
                "21.0.2-tem",
                sdkman_current("java", "21.0.2-tem"),
            ),
            (Pyenv, "python", "3.12.1", python_version::parse("3.12.1\n")),
            (
                Mise,
                "node",
                "20.11.0",
                mise_toml::parse("[tools]\nnode = \"20\"\n"),
            ),
            (
                Asdf,
                "node",
                "20.11.0",
                tool_versions::parse("nodejs 20.11.0\n"),
            ),
            (Nvm, "node", "v20.11.0", nvmrc::parse("20\n")),
        ];
        for (manager, tool, version, default) in cases {
            assert!(!default.is_empty(), "{manager:?} default parsed to nothing");
            let mut defaults = read_with_no_default();
            let slot = match manager {
                Mise => &mut defaults.mise,
                Asdf => &mut defaults.asdf,
                Nvm => &mut defaults.nvm,
                Pyenv => &mut defaults.pyenv,
                Sdkman => &mut defaults.sdkman,
                Rustup => &mut defaults.rustup,
            };
            *slot = Some(default);
            let items = || vec![toolchain_item(manager, tool, version)];
            assert_eq!(
                flags(items(), &PinIndex::default(), &defaults),
                [(version.to_owned(), false)],
                "{manager:?}"
            );
            // Without the default the same Item is flagged.
            assert_eq!(
                flags(items(), &PinIndex::default(), &read_with_no_default()),
                [(version.to_owned(), true)],
                "{manager:?}"
            );
        }
    }

    #[test]
    fn a_default_protects_only_its_own_managers_items() {
        let defaults = ToolchainDefaults {
            mise: Some(mise_toml::parse("[tools]\nnode = \"20\"\n")),
            ..read_with_no_default()
        };
        let items = vec![
            toolchain_item(ToolchainManager::Mise, "node", "20.11.0"),
            toolchain_item(ToolchainManager::Nvm, "node", "v20.11.0"),
        ];
        assert_eq!(
            flags(items, &PinIndex::default(), &defaults),
            [("20.11.0".to_owned(), false), ("v20.11.0".to_owned(), true)]
        );
    }

    fn node_items() -> Vec<Item> {
        vec![
            toolchain_item(ToolchainManager::Mise, "node", "20.11.0"),
            toolchain_item(ToolchainManager::Asdf, "node", "18.20.0"),
            toolchain_item(ToolchainManager::Nvm, "node", "v16.20.2"),
        ]
    }

    /// Every flag is `want`.
    fn assert_all(flagged: &[(String, bool)], want: bool, context: &str) {
        assert!(!flagged.is_empty(), "{context}");
        assert!(
            flagged.iter().all(|(_, unpinned)| *unpinned == want),
            "{context}: {flagged:?}"
        );
    }

    #[test]
    fn an_unreadable_node_pin_suppresses_every_node_flag() {
        let index = index_of(vec![unknown_for(Some("node"))]);
        let flagged = flags(node_items(), &index, &read_with_no_default());
        assert_all(&flagged, false, "unknown node pin");
        // Without it, the same Items are flagged.
        let flagged = flags(node_items(), &PinIndex::default(), &read_with_no_default());
        assert_all(&flagged, true, "no pin");
    }

    #[test]
    fn an_unknown_node_pin_leaves_python_flags_alone() {
        let index = index_of(vec![unknown_for(Some("node"))]);
        let mut items = node_items();
        items.push(toolchain_item(ToolchainManager::Pyenv, "python", "3.11.9"));
        let defaults = ToolchainDefaults {
            pyenv: Some(Vec::new()),
            ..read_with_no_default()
        };
        assert_eq!(
            flags(items, &index, &defaults),
            [
                ("20.11.0".to_owned(), false),
                ("18.20.0".to_owned(), false),
                ("v16.20.2".to_owned(), false),
                ("3.11.9".to_owned(), true),
            ]
        );
    }

    #[test]
    fn an_any_tool_unknown_suppresses_every_flag() {
        let index = index_of(vec![unknown_for(None)]);
        let flagged = flags(every_manager_item(), &index, &read_with_no_default());
        assert_eq!(flagged.len(), 6);
        assert_all(&flagged, false, "any-tool unknown");
    }

    #[test]
    fn a_denied_project_dir_under_home_suppresses_every_flag() {
        let denied = |path: &str| DeniedPath {
            path: path.to_owned(),
            reason: DeniedReason::PermissionDenied,
            uid: Some(0),
            mode: Some(0o700),
        };
        let cases = [
            ("/home/ana/code/locked", false),
            // Outside home, home itself, and an install tree hold no project
            // whose pins would be indexed (D124).
            ("/root", true),
            ("/home/ana", true),
            ("/home/ana/.nvm/versions/x", true),
        ];
        for (path, unpinned) in cases {
            let flagged = flags_beside(
                every_manager_item(),
                &PinIndex::default(),
                &read_with_no_default(),
                &[denied(path)],
            );
            assert_eq!(flagged.len(), 6);
            assert_all(&flagged, unpinned, path);
        }
    }

    #[test]
    fn an_unresolvable_alias_is_an_unknown_for_its_tool() {
        let items = || {
            let mut items = node_items();
            items.push(toolchain_item(ToolchainManager::Pyenv, "python", "3.12.1"));
            items
        };
        let node_suppressed = [
            ("20.11.0".to_owned(), false),
            ("18.20.0".to_owned(), false),
            ("v16.20.2".to_owned(), false),
            ("3.12.1".to_owned(), true),
        ];
        for alias in ["lts/*", "latest", "node", "system"] {
            let index = index_pinning("node", alias);
            assert_eq!(
                flags(items(), &index, &read_with_no_default()),
                node_suppressed,
                "index {alias}"
            );
            // From the manager's own default, too.
            let defaults = ToolchainDefaults {
                nvm: Some(nvmrc::parse(alias)),
                ..read_with_no_default()
            };
            let flagged = flags(
                vec![toolchain_item(ToolchainManager::Nvm, "node", "v16.20.2")],
                &PinIndex::default(),
                &defaults,
            );
            assert_eq!(flagged, [("v16.20.2".to_owned(), false)], "default {alias}");
        }
        // An alias naming an installed version resolves to it alone.
        let mut resolvable = items();
        resolvable.push(toolchain_item(ToolchainManager::Mise, "node", "latest"));
        let flagged = flags(
            resolvable,
            &index_pinning("node", "latest"),
            &read_with_no_default(),
        );
        assert_eq!(
            flagged,
            [
                ("20.11.0".to_owned(), true),
                ("18.20.0".to_owned(), true),
                ("v16.20.2".to_owned(), true),
                ("3.12.1".to_owned(), true),
                ("latest".to_owned(), false),
            ]
        );
        // A numeric pin that matches nothing suppresses nothing.
        let flagged = flags(
            items(),
            &index_pinning("node", "18.19"),
            &read_with_no_default(),
        );
        assert_eq!(flagged[1], ("18.20.0".to_owned(), true));
        let flagged = flags(
            vec![
                toolchain_item(ToolchainManager::Mise, "node", "20.11.0"),
                toolchain_item(ToolchainManager::Nvm, "node", "v16.20.2"),
            ],
            &index_pinning("node", "18"),
            &read_with_no_default(),
        );
        assert_all(&flagged, true, "numeric 18");
    }

    #[test]
    fn mise_backend_pins_map_or_suppress() {
        let items = || {
            vec![
                toolchain_item(ToolchainManager::Mise, "node", "18.20.0"),
                toolchain_item(ToolchainManager::Nvm, "node", "v16.20.2"),
                toolchain_item(ToolchainManager::Pyenv, "python", "3.12.1"),
            ]
        };
        for key in ["asdf:nodejs", "vfox:nodejs", "aqua:nodejs/node"] {
            assert_eq!(
                flags(items(), &index_pinning(key, "18"), &read_with_no_default()),
                [
                    ("18.20.0".to_owned(), false),
                    ("v16.20.2".to_owned(), true),
                    ("3.12.1".to_owned(), true),
                ],
                "{key}"
            );
        }
        // A mapped backend's unreadable pin is an unknown for its tool only.
        let index = index_of(vec![unknown_for(Some("asdf:nodejs"))]);
        assert_eq!(
            flags(items(), &index, &read_with_no_default()),
            [
                ("18.20.0".to_owned(), false),
                ("v16.20.2".to_owned(), false),
                ("3.12.1".to_owned(), true),
            ]
        );
        // Any other backend, read or not, is an any-tool unknown (D125).
        let unmappable = [
            index_pinning("ubi:foo/bar", "1.0.0"),
            index_of(vec![unknown_for(Some("ubi:foo/bar"))]),
        ];
        for index in unmappable {
            let flagged = flags(every_manager_item(), &index, &read_with_no_default());
            assert_eq!(flagged.len(), 6);
            assert_all(&flagged, false, "ubi:foo/bar");
        }
    }

    #[test]
    fn the_version_parents_are_the_toolchain_detectors_patterns() {
        use crate::detectors::{asdf, mise, nvm, pyenv, rustup, sdkman, Signature};
        let patterns: Vec<String> = [
            mise::DETECTOR,
            asdf::DETECTOR,
            nvm::DETECTOR,
            pyenv::DETECTOR,
            sdkman::DETECTOR,
            rustup::DETECTOR,
        ]
        .iter()
        .flat_map(|d| match d.signature {
            Signature::PathPattern { patterns } => patterns,
            _ => panic!("{} has no path pattern", d.id),
        })
        .map(|p| p.to_string())
        .collect();
        assert_eq!(patterns, VERSION_PARENTS.map(|p| format!("~/{p}/*")));
        let holds = |dir: &str| holds_versions(Path::new(dir), Path::new("/home/ana"));
        assert!(holds("/home/ana/.pyenv/versions"));
        assert!(holds("/home/ana/.asdf/installs/nodejs"));
        assert!(!holds("/home/ana/.asdf/installs"));
        assert!(!holds("/home/ana/.pyenv/versions/3.12.1"));
        assert!(!holds("/home/bea/.pyenv/versions"));
    }
}
