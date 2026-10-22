//! Python versions installed by pyenv, `~/.pyenv/versions/<version>`.
//!
//! A Python version does not regenerate by itself: a project's
//! `.python-version`, or pyenv's global `version` file, makes pyenv install it
//! again. Whether it is still needed is the user's call, so its Items are
//! never pre-selected.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `~/.pyenv/versions/*` directory as its own Item, so every
/// version is chosen on its own. `~/.pyenv/versions` itself is never claimed,
/// and neither is a symlink inside it, which a Scan never follows.
pub const DETECTOR: Detector = Detector {
    id: "pyenv-version",
    label: "pyenv Python version",
    signature: Signature::PathPattern {
        patterns: &["~/.pyenv/versions/*"],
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

/// `pyenv uninstall -f <version>` when pyenv is on the host, so pyenv updates
/// its own shims; `-f` stops it asking for confirmation. Without pyenv, or
/// for a name starting with `-` (read as an option) or one that is not UTF-8
/// (cannot be passed on), the version is removed as one tree instead.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    match c.dir.name() {
        Some(name) if !name.starts_with('-') && c.host.has_command("pyenv") => {
            CleanMethod::ToolCommand {
                argv: ["pyenv", "uninstall", "-f", name]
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

    const VERSIONS: &str = "/home/ana/.pyenv/versions";

    fn with_pyenv() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["pyenv".to_string()]),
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

    fn scan_ours(tree: &Tree) -> Vec<(PathBuf, CleanMethod, Option<Toolchain>)> {
        tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &with_pyenv(),
        )
        .into_iter()
        .filter(|i| i.detector == DETECTOR.id)
        .map(|i| (i.path, i.clean, i.toolchain))
        .collect()
    }

    #[test]
    fn claims_each_version_one_level_below_versions() {
        assert!(matches_at(&DETECTOR, "/home/ana/.pyenv/versions/3.11.9"));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.pyenv/versions/pypy3.10-7.3.15"
        ));
        for path in [
            VERSIONS,
            "/home/ana/.pyenv/versions/3.11.9/bin",
            "/home/ana/.pyenv",
            "/home/ana/.pyenv/shims",
            "/home/bea/.pyenv/versions/3.11.9",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_symlinked_version_is_never_claimed() {
        const V3119: &str = ".pyenv/versions/3.11.9";
        let tree = Tree::new(HOME)
            .file(&format!("{V3119}/bin/python3"), 100)
            .symlink(".pyenv/versions/myenv", V3119);
        let claimed: Vec<_> = scan_ours(&tree).into_iter().map(|(p, ..)| p).collect();
        assert_eq!(claimed, [PathBuf::from(VERSIONS).join("3.11.9")]);
    }

    #[test]
    fn it_uninstalls_the_version_with_pyenv_on_the_host() {
        let item = item_named("3.11.9", &with_pyenv());
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: vec![
                    "pyenv".into(),
                    "uninstall".into(),
                    "-f".into(),
                    "3.11.9".into(),
                ]
            }
        );
    }

    #[test]
    fn it_removes_the_exact_version_dir_without_pyenv_or_for_a_dash_name() {
        for (name, host) in [
            ("3.11.9", HostContext::default()),
            ("-x", with_pyenv()),
            ("-x", HostContext::default()),
        ] {
            let item = item_named(name, &host);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(VERSIONS).join(name)
                },
                "{name}"
            );
        }
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("3.11.9", &HostContext::default());
        assert_eq!(item.detector, "pyenv-version");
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
    fn a_scanned_version_is_python_installed_at_its_dir_mtime() {
        const V3119: &str = "3.11.9";
        let tree = Tree::new(HOME)
            .file(&format!(".pyenv/versions/{V3119}/bin/python3"), 100)
            .mtime(&format!(".pyenv/versions/{V3119}"), 1_700_000_000);
        assert_eq!(
            scan_ours(&tree),
            [(
                PathBuf::from(VERSIONS).join(V3119),
                CleanMethod::ToolCommand {
                    argv: vec![
                        "pyenv".into(),
                        "uninstall".into(),
                        "-f".into(),
                        V3119.into(),
                    ]
                },
                Some(Toolchain {
                    manager: ToolchainManager::Pyenv,
                    tool: "python".into(),
                    version: V3119.into(),
                    installed_at: Some(1_700_000_000),
                    unpinned: false,
                })
            )]
        );
    }
}
