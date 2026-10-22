//! Tool versions installed by asdf, `~/.asdf/installs/<plugin>/<version>`.
//!
//! A tool version does not regenerate by itself: a project's
//! `.tool-versions`, or asdf's global `~/.tool-versions`, makes asdf install
//! it again. Whether it is still needed is the user's call, so its Items are
//! never pre-selected.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `~/.asdf/installs/*/*` directory as its own Item, so every
/// version is chosen on its own. A plugin's directory, such as
/// `~/.asdf/installs/nodejs`, is never claimed.
pub const DETECTOR: Detector = Detector {
    id: "asdf-install",
    label: "asdf tool version",
    signature: Signature::PathPattern {
        patterns: &["~/.asdf/installs/*/*"],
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

/// `asdf uninstall <plugin> <version>` when asdf is on the host, so asdf
/// updates its own shims. The plugin is the directory's raw name (`nodejs`),
/// which is what asdf expects, not the canonical tool (`node`). Without
/// asdf, or when either name starts with `-` (read as an option) or is not
/// UTF-8 (cannot be passed on), the version is removed as one tree instead.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    let plugin = c.dir.path.parent().and_then(|p| p.file_name()?.to_str());
    match (plugin, c.dir.name()) {
        (Some(plugin), Some(version))
            if !plugin.starts_with('-')
                && !version.starts_with('-')
                && c.host.has_command("asdf") =>
        {
            CleanMethod::ToolCommand {
                argv: ["asdf", "uninstall", plugin, version]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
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

    const INSTALLS: &str = "/home/ana/.asdf/installs";

    fn with_asdf() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["asdf".to_string()]),
            ..HostContext::default()
        }
    }

    fn item_named(plugin: &str, version: &str, host: &HostContext) -> crate::domain::Item {
        let dir = DirEvidence {
            path: PathBuf::from(INSTALLS).join(plugin).join(version),
            ..DirEvidence::default()
        };
        item_at(&DETECTOR, &dir, host, 1)
    }

    fn uninstall(plugin: &str, version: &str) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: vec![
                "asdf".into(),
                "uninstall".into(),
                plugin.into(),
                version.into(),
            ],
        }
    }

    #[test]
    fn claims_each_version_two_levels_below_installs() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.asdf/installs/nodejs/20.11.0"
        ));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.asdf/installs/python/3.12.1"
        ));
        for path in [
            INSTALLS,
            "/home/ana/.asdf/installs/nodejs",
            "/home/ana/.asdf/installs/nodejs/20.11.0/bin",
            "/home/ana/.asdf",
            "/home/ana/.asdf/shims",
            "/home/ana/.asdf/plugins/nodejs",
            "/home/bea/.asdf/installs/nodejs/20.11.0",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn it_uninstalls_with_the_raw_plugin_name_with_asdf_on_the_host() {
        let item = item_named("nodejs", "20.11.0", &with_asdf());
        assert_eq!(item.clean, uninstall("nodejs", "20.11.0"));
    }

    #[test]
    fn it_removes_the_exact_version_dir_without_asdf_or_for_a_dash_name() {
        for (plugin, version, host) in [
            ("nodejs", "20.11.0", HostContext::default()),
            ("nodejs", "-x", with_asdf()),
            ("-x", "20.11.0", with_asdf()),
            ("-x", "-y", HostContext::default()),
        ] {
            let item = item_named(plugin, version, &host);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(INSTALLS).join(plugin).join(version)
                },
                "{plugin}/{version}"
            );
        }
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("nodejs", "20.11.0", &HostContext::default());
        assert_eq!(item.detector, "asdf-install");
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
    fn a_scanned_nodejs_version_is_node_installed_at_its_dir_mtime() {
        let tree = Tree::new(HOME)
            .file(".asdf/installs/nodejs/20.11.0/bin/node", 100)
            .mtime(".asdf/installs/nodejs/20.11.0", 1_700_000_000);
        let ours: Vec<_> = tree
            .scan(
                REGISTRY,
                &ProjectContext::default(),
                Path::new(HOME),
                &with_asdf(),
            )
            .into_iter()
            .filter(|i| i.detector == DETECTOR.id)
            .map(|i| (i.path, i.clean, i.toolchain))
            .collect();
        assert_eq!(
            ours,
            [(
                PathBuf::from(INSTALLS).join("nodejs/20.11.0"),
                uninstall("nodejs", "20.11.0"),
                Some(Toolchain {
                    manager: ToolchainManager::Asdf,
                    tool: "node".into(),
                    version: "20.11.0".into(),
                    installed_at: Some(1_700_000_000),
                    unpinned: false,
                })
            )]
        );
    }
}
