//! Tool versions installed by mise, `~/.local/share/mise/installs/<tool>/<version>`.
//!
//! A tool version does not regenerate by itself: a project's `mise.toml` or
//! `.tool-versions`, or mise's global `~/.config/mise/config.toml`, makes mise
//! install it again. Whether it is still needed is the user's call, so its
//! Items are never pre-selected.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `~/.local/share/mise/installs/*/*` directory as its own Item,
/// so every version is chosen on its own. A tool's directory, such as
/// `~/.local/share/mise/installs/node`, is never claimed.
pub const DETECTOR: Detector = Detector {
    id: "mise-install",
    label: "mise tool version",
    signature: Signature::PathPattern {
        patterns: &["~/.local/share/mise/installs/*/*"],
    },
    category: Category::PackageCaches,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean,
    orphaned: never_orphaned,
    note: None,
};

/// `mise uninstall <tool>@<version>` when mise is on the host, so mise
/// updates its own shims. Without mise, when either name starts with `-`
/// (read as an option) or is not UTF-8 (cannot be passed on), or when the
/// tool directory holds `-` or `@` (an escaped backend tool, such as
/// `ubi-foo`, whose real name was not verified offline), the version is
/// removed as one tree instead.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    let tool = c.dir.path.parent().and_then(|p| p.file_name()?.to_str());
    match (tool, c.dir.name()) {
        (Some(tool), Some(version))
            if !tool.contains(['-', '@'])
                && !version.starts_with('-')
                && c.host.has_command("mise") =>
        {
            CleanMethod::ToolCommand {
                argv: vec![
                    "mise".to_string(),
                    "uninstall".to_string(),
                    format!("{tool}@{version}"),
                ],
            }
        }
        _ => remove_tree(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::REGISTRY;
    use crate::domain::{
        preselected, DirEvidence, HostContext, ProjectContext, Settings, Staleness, Toolchain,
        ToolchainManager,
    };
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    const INSTALLS: &str = "/home/ana/.local/share/mise/installs";

    fn with_mise() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["mise".to_string()]),
            ..HostContext::default()
        }
    }

    fn item_named(tool: &str, version: &str, host: &HostContext) -> crate::domain::Item {
        let dir = DirEvidence {
            path: PathBuf::from(INSTALLS).join(tool).join(version),
            ..DirEvidence::default()
        };
        item_at(&DETECTOR, &dir, host, 1)
    }

    #[test]
    fn claims_each_version_two_levels_below_installs() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.local/share/mise/installs/node/20.11.0"
        ));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.local/share/mise/installs/python/3.12.1"
        ));
        for path in [
            INSTALLS,
            "/home/ana/.local/share/mise/installs/node",
            "/home/ana/.local/share/mise/installs/node/20.11.0/bin",
            "/home/ana/.local/share/mise",
            "/home/ana/.local/share/mise/shims",
            "/home/ana/.local/share/mise/plugins/node",
            "/home/bea/.local/share/mise/installs/node/20.11.0",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn it_uninstalls_tool_at_version_with_mise_on_the_host() {
        let item = item_named("node", "20.11.0", &with_mise());
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: vec!["mise".into(), "uninstall".into(), "node@20.11.0".into()],
            }
        );
    }

    #[test]
    fn it_removes_the_exact_version_dir_without_mise_or_for_an_unsafe_name() {
        for (tool, version, host) in [
            ("node", "20.11.0", HostContext::default()),
            ("node", "-x", with_mise()),
            ("-x", "20.11.0", with_mise()),
            ("ubi-foo", "1.0.0", with_mise()),
            ("npm@foo", "1.0.0", with_mise()),
        ] {
            let item = item_named(tool, version, &host);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(INSTALLS).join(tool).join(version)
                },
                "{tool}/{version}"
            );
        }
    }

    #[test]
    fn an_escaped_backend_tool_has_no_toolchain_so_is_never_flagged() {
        let item = item_named("ubi-foo", "1.0.0", &with_mise());
        assert_eq!(item.toolchain, None);
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("node", "20.11.0", &HostContext::default());
        assert_eq!(item.detector, "mise-install");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert_eq!(item.recurrence_tip, None);
        assert_eq!(item.note, None);
        assert!(!item.orphaned);
        assert!(!preselected(&item, 1_800_000_000, &Settings::default()));
        item.orphaned = true;
        assert!(!preselected(&item, 1_800_000_000, &Settings::default()));
    }

    #[test]
    fn a_scanned_node_version_is_installed_at_its_dir_mtime() {
        let tree = Tree::new(HOME)
            .file(".local/share/mise/installs/node/20.11.0/bin/node", 100)
            .mtime(".local/share/mise/installs/node/20.11.0", 1_700_000_000);
        let ours: Vec<_> = tree
            .scan(
                REGISTRY,
                &ProjectContext::default(),
                Path::new(HOME),
                &with_mise(),
            )
            .into_iter()
            .filter(|i| i.detector == DETECTOR.id)
            .map(|i| (i.path, i.toolchain))
            .collect();
        assert_eq!(
            ours,
            [(
                PathBuf::from(INSTALLS).join("node/20.11.0"),
                Some(Toolchain {
                    manager: ToolchainManager::Mise,
                    tool: "node".into(),
                    version: "20.11.0".into(),
                    installed_at: Some(1_700_000_000),
                    unpinned: false,
                })
            )]
        );
    }
}
