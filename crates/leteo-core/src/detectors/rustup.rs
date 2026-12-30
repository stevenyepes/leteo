//! Installed Rust toolchains, `~/.rustup/toolchains/<name>`.
//!
//! A toolchain does not regenerate by itself: a project that pins it, or a
//! default that names it, makes rustup download it again. Whether it is still
//! needed is the user's call, so its Items are never pre-selected.

use super::toolchains::uninstall_or_remove;
use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `~/.rustup/toolchains/*` directory as its own Item, so every
/// toolchain is chosen on its own. `~/.rustup/toolchains` itself is never
/// claimed.
pub const DETECTOR: Detector = Detector {
    id: "rustup-toolchain",
    label: "Rust toolchain",
    signature: Signature::PathPattern {
        patterns: &["~/.rustup/toolchains/*"],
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

/// `rustup toolchain uninstall <name>` when rustup is on the host, so rustup
/// updates its own records. Without rustup, or for a name rustup could read as
/// an option or as another toolchain, such as `stable`, or one that is not
/// UTF-8, the toolchain is removed as one tree instead.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    match c.dir.name() {
        Some(name) => uninstall_or_remove(c, &["rustup", "toolchain", "uninstall", name]),
        None => remove_tree(c),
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

    const TOOLCHAINS: &str = "/home/ana/.rustup/toolchains";

    fn with_rustup() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["rustup".to_string()]),
            ..HostContext::default()
        }
    }

    fn item_named(name: &str, host: &HostContext) -> crate::domain::Item {
        let dir = DirEvidence {
            path: PathBuf::from(TOOLCHAINS).join(name),
            ..DirEvidence::default()
        };
        item_at(&DETECTOR, &dir, host, 1)
    }

    #[test]
    fn claims_each_toolchain_one_level_below_toolchains() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.rustup/toolchains/1.97.0-x86_64-unknown-linux-gnu"
        ));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.rustup/toolchains/stable-x86_64-unknown-linux-gnu"
        ));
        for path in [
            TOOLCHAINS,
            "/home/ana/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/lib",
            "/home/ana/.rustup",
            "/home/ana/.rustup/downloads",
            "/home/bea/.rustup/toolchains/stable-x86_64-unknown-linux-gnu",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn it_uninstalls_the_toolchain_by_its_dir_name() {
        let item = item_named("1.97.0-x86_64-unknown-linux-gnu", &with_rustup());
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: vec![
                    "rustup".into(),
                    "toolchain".into(),
                    "uninstall".into(),
                    "1.97.0-x86_64-unknown-linux-gnu".into(),
                ],
                path: PathBuf::from(TOOLCHAINS).join("1.97.0-x86_64-unknown-linux-gnu"),
            }
        );
    }

    #[test]
    fn it_removes_the_exact_dir_without_rustup_or_for_a_name_rustup_reads_otherwise() {
        for (name, host) in [
            ("1.97.0-x86_64-unknown-linux-gnu", HostContext::default()),
            ("--force", with_rustup()),
            // rustup would complete it, and remove `stable-<host>` instead.
            ("stable", with_rustup()),
            ("nightly-x86_64", with_rustup()),
        ] {
            let item = item_named(name, &host);
            assert_eq!(
                item.clean,
                CleanMethod::RemoveTree {
                    path: PathBuf::from(TOOLCHAINS).join(name)
                },
                "{name}"
            );
        }
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("stable-x86_64-unknown-linux-gnu", &with_rustup());
        assert_eq!(item.detector, "rustup-toolchain");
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
    fn a_scanned_toolchain_is_a_rust_toolchain_installed_at_its_dir_mtime() {
        const STABLE: &str = "stable-x86_64-unknown-linux-gnu";
        let tree = Tree::new(HOME)
            .file(&format!(".rustup/toolchains/{STABLE}/bin/rustc"), 100)
            .mtime(&format!(".rustup/toolchains/{STABLE}"), 1_700_000_000);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &with_rustup(),
        );
        let ours: Vec<_> = items
            .iter()
            .filter(|i| i.detector == DETECTOR.id)
            .map(|i| (i.clean.clone(), i.toolchain.clone()))
            .collect();
        assert_eq!(
            ours,
            [(
                CleanMethod::ToolCommandAt {
                    argv: vec![
                        "rustup".into(),
                        "toolchain".into(),
                        "uninstall".into(),
                        STABLE.into(),
                    ],
                    path: PathBuf::from(TOOLCHAINS).join(STABLE),
                },
                Some(Toolchain {
                    manager: ToolchainManager::Rustup,
                    tool: "rust".into(),
                    version: STABLE.into(),
                    installed_at: Some(1_700_000_000),
                    unpinned: false,
                })
            )]
        );
    }

    #[test]
    fn a_toolchain_without_a_recorded_mtime_has_no_install_time() {
        let item = item_named("1.97.0-x86_64-unknown-linux-gnu", &with_rustup());
        assert_eq!(
            item.toolchain
                .map(|t| (t.manager, t.version, t.installed_at)),
            Some((
                ToolchainManager::Rustup,
                "1.97.0-x86_64-unknown-linux-gnu".to_owned(),
                None
            ))
        );
    }
}
