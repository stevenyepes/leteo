//! Candidate versions installed by SDKMAN!,
//! `~/.sdkman/candidates/<candidate>/<version>`.
//!
//! A candidate version does not regenerate by itself: a project's
//! `.sdkmanrc`, or the candidate's `current` link, makes SDKMAN! install it
//! again. Whether it is still needed is the user's call, so its Items are
//! never pre-selected.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `~/.sdkman/candidates/*/*` directory as its own Item, so every
/// version is chosen on its own. A candidate directory such as
/// `~/.sdkman/candidates/java` is never claimed, and neither is its
/// `current` symlink, which a Scan never follows.
pub const DETECTOR: Detector = Detector {
    id: "sdkman-candidate",
    label: "SDKMAN! candidate version",
    signature: Signature::PathPattern {
        patterns: &["~/.sdkman/candidates/*/*"],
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

/// Always removes the version directory as one tree, even when `sdk` is on
/// `PATH`. `sdk` is a shell function sourced from `sdkman-init.sh`, so
/// `sdk uninstall` cannot run as a plain argv, and an `sdk` found on `PATH`
/// is not that function, so it is never handed the version.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    remove_tree(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::REGISTRY;
    use crate::domain::{
        canonical_tool, preselected, DirEvidence, HostContext, ProjectContext, Settings, Staleness,
        Toolchain, ToolchainManager,
    };
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    const JAVA: &str = "/home/ana/.sdkman/candidates/java";

    fn with_sdk() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["sdk".to_string()]),
            ..HostContext::default()
        }
    }

    fn item_named(name: &str, host: &HostContext) -> crate::domain::Item {
        let dir = DirEvidence {
            path: PathBuf::from(JAVA).join(name),
            ..DirEvidence::default()
        };
        item_at(&DETECTOR, &dir, host, 1)
    }

    fn scan_ours(tree: &Tree) -> Vec<(PathBuf, CleanMethod, Option<Toolchain>)> {
        tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &with_sdk(),
        )
        .into_iter()
        .filter(|i| i.detector == DETECTOR.id)
        .map(|i| (i.path, i.clean, i.toolchain))
        .collect()
    }

    #[test]
    fn claims_each_version_one_level_below_its_candidate() {
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.sdkman/candidates/java/21.0.2-tem"
        ));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.sdkman/candidates/gradle/8.6"
        ));
        for path in [
            JAVA,
            "/home/ana/.sdkman/candidates",
            "/home/ana/.sdkman/candidates/java/21.0.2-tem/bin",
            "/home/ana/.sdkman",
            "/home/ana/.sdkman/archives",
            "/home/bea/.sdkman/candidates/java/21.0.2-tem",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn the_current_symlink_is_never_claimed() {
        const V21: &str = ".sdkman/candidates/java/21.0.2-tem";
        let tree = Tree::new(HOME)
            .file(&format!("{V21}/bin/java"), 100)
            .symlink(".sdkman/candidates/java/current", V21);
        let claimed: Vec<_> = scan_ours(&tree).into_iter().map(|(p, ..)| p).collect();
        assert_eq!(claimed, [PathBuf::from(JAVA).join("21.0.2-tem")]);
    }

    #[test]
    fn it_removes_the_exact_version_dir_even_with_sdk_on_path() {
        for host in [HostContext::default(), with_sdk()] {
            for name in ["21.0.2-tem", "--force"] {
                let item = item_named(name, &host);
                assert_eq!(
                    item.clean,
                    CleanMethod::RemoveTree {
                        path: PathBuf::from(JAVA).join(name)
                    }
                );
            }
        }
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("21.0.2-tem", &HostContext::default());
        assert_eq!(item.detector, "sdkman-candidate");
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
    fn a_scanned_version_is_its_candidate_installed_at_its_dir_mtime() {
        const V21: &str = "21.0.2-tem";
        let tree = Tree::new(HOME)
            .file(&format!(".sdkman/candidates/java/{V21}/bin/java"), 100)
            .mtime(&format!(".sdkman/candidates/java/{V21}"), 1_700_000_000);
        assert_eq!(
            scan_ours(&tree),
            [(
                PathBuf::from(JAVA).join(V21),
                CleanMethod::RemoveTree {
                    path: PathBuf::from(JAVA).join(V21)
                },
                Some(Toolchain {
                    manager: ToolchainManager::Sdkman,
                    tool: canonical_tool("java"),
                    version: V21.into(),
                    installed_at: Some(1_700_000_000),
                    unpinned: false,
                })
            )]
        );
    }
}
