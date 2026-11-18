//! Node versions installed by nvm, `~/.nvm/versions/node/<version>`.
//!
//! A Node version does not regenerate by itself: a project that pins it, or
//! nvm's `default` alias, makes nvm install it again. Whether it is still
//! needed is the user's call, so its Items are never pre-selected.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `~/.nvm/versions/node/*` directory as its own Item, so every
/// version is chosen on its own. `~/.nvm/versions/node` itself is never
/// claimed.
pub const DETECTOR: Detector = Detector {
    id: "nvm-node",
    label: "nvm Node version",
    signature: Signature::PathPattern {
        patterns: &["~/.nvm/versions/node/*"],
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

/// Always removes the version directory as one tree, even when `nvm` is on
/// `PATH`. nvm is a shell function sourced from `nvm.sh`, so `nvm uninstall`
/// cannot run as a plain argv, and an `nvm` found on `PATH` is not that
/// function, so it is never handed the version.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    remove_tree(c)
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

    const VERSIONS: &str = "/home/ana/.nvm/versions/node";

    fn with_nvm() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["nvm".to_string()]),
            ..HostContext::default()
        }
    }

    fn item_named(name: &str, host: &HostContext) -> crate::domain::Item {
        let dir = DirEvidence {
            path: PathBuf::from(VERSIONS).join(name),
            ..DirEvidence::default()
        };
        item_at(&DETECTOR, &dir, host, 1)
    }

    #[test]
    fn claims_each_version_one_level_below_node() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.nvm/versions/node/v20.11.0"
        ));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.nvm/versions/node/v16.20.2"
        ));
        for path in [
            VERSIONS,
            "/home/ana/.nvm/versions/node/v20.11.0/lib",
            "/home/ana/.nvm/versions",
            "/home/ana/.nvm/versions/io.js/v3.3.1",
            "/home/ana/.nvm",
            "/home/ana/.nvm/.cache",
            "/home/bea/.nvm/versions/node/v20.11.0",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn it_removes_the_exact_version_dir_even_with_nvm_on_path() {
        for host in [HostContext::default(), with_nvm()] {
            for name in ["v20.11.0", "--force"] {
                let item = item_named(name, &host);
                assert_eq!(
                    item.clean,
                    CleanMethod::RemoveTree {
                        path: PathBuf::from(VERSIONS).join(name)
                    }
                );
            }
        }
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("v20.11.0", &HostContext::default());
        assert_eq!(item.detector, "nvm-node");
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
    fn a_scanned_version_is_node_installed_at_its_dir_mtime() {
        const V20: &str = "v20.11.0";
        let tree = Tree::new(HOME)
            .file(&format!(".nvm/versions/node/{V20}/bin/node"), 100)
            .mtime(&format!(".nvm/versions/node/{V20}"), 1_700_000_000);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &with_nvm(),
        );
        let ours: Vec<_> = items
            .iter()
            .filter(|i| i.detector == DETECTOR.id)
            .map(|i| (i.clean.clone(), i.toolchain.clone()))
            .collect();
        assert_eq!(
            ours,
            [(
                CleanMethod::RemoveTree {
                    path: PathBuf::from(VERSIONS).join(V20)
                },
                Some(Toolchain {
                    manager: ToolchainManager::Nvm,
                    tool: "node".into(),
                    version: V20.into(),
                    installed_at: Some(1_700_000_000),
                    unpinned: false,
                })
            )]
        );
    }
}
