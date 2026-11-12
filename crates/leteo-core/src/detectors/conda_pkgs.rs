//! conda's package cache, `<root>/pkgs` under each conda root the user
//! installed in home: Miniconda, Anaconda, Miniforge, Mambaforge, or
//! `~/.conda`.
//!
//! conda keeps the tarballs it downloaded and the packages it extracted
//! there, and downloads again whatever an install needs, so removing it costs
//! only download time. A root under `/opt` is root-owned and is not claimed.
//!
//! `conda clean --all -y` names no tree: it cleans every package cache the
//! conda on the host resolves, as `bun pm cache rm` does for bun (D221, D277).

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// The conda roots a user installs in home. [`DETECTOR`] and
/// [`conda_env`](super::conda_env) write their patterns out under each one,
/// as a pattern must be a static string.
pub const CONDA_ROOTS: &[&str] = &[
    "~/miniconda3",
    "~/anaconda3",
    "~/miniforge3",
    "~/mambaforge",
    "~/.conda",
];

/// The argv that cleans every package cache the host's conda resolves; `-y`
/// stops it asking for confirmation.
const CONDA_CLEAN: &[&str] = &["conda", "clean", "--all", "-y"];

/// Claims the `pkgs` directory of each [`CONDA_ROOTS`] root as one Item.
pub const DETECTOR: Detector = Detector {
    id: "conda-pkgs",
    label: "conda package cache",
    signature: Signature::PathPattern {
        patterns: &[
            "~/miniconda3/pkgs",
            "~/anaconda3/pkgs",
            "~/miniforge3/pkgs",
            "~/mambaforge/pkgs",
            "~/.conda/pkgs",
        ],
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean,
    orphaned: never_orphaned,
    note: None,
};

/// `conda clean --all -y` when the host has `conda`, otherwise `rm -rf` of
/// the cache itself.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("conda") {
        CleanMethod::ToolCommand {
            argv: CONDA_CLEAN.iter().map(|a| a.to_string()).collect(),
        }
    } else {
        remove_tree(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{DirEvidence, HostContext, Staleness};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/miniconda3/pkgs";

    fn cache(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn with_conda() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["conda".to_string()]),
            ..HostContext::default()
        }
    }

    #[test]
    fn its_patterns_are_each_root_s_pkgs() {
        let Signature::PathPattern { patterns } = DETECTOR.signature else {
            panic!("a path pattern");
        };
        let want: Vec<String> = CONDA_ROOTS.iter().map(|r| format!("{r}/pkgs")).collect();
        assert_eq!(patterns, want);
    }

    #[test]
    fn claims_the_pkgs_dir_of_each_root_and_nothing_else() {
        for root in [
            "miniconda3",
            "anaconda3",
            "miniforge3",
            "mambaforge",
            ".conda",
        ] {
            assert!(
                matches_at(&DETECTOR, &format!("/home/ana/{root}/pkgs")),
                "{root}"
            );
        }
        for path in [
            "/home/ana/miniconda3",
            "/home/ana/miniconda3/pkgs/numpy-1.26.4-py311",
            "/home/ana/miniconda3/envs/ml/pkgs",
            "/home/ana/pkgs",
            "/opt/miniconda3/pkgs",
            "/home/bea/miniconda3/pkgs",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn cleans_through_conda_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_conda(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: ["conda", "clean", "--all", "-y"].map(String::from).to_vec(),
            }
        );
    }

    #[test]
    fn removes_the_tree_without_conda() {
        let item = item_at(&DETECTOR, &cache(PATH), &HostContext::default(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
    }

    #[test]
    fn regenerates_as_a_package_cache_and_is_never_orphaned() {
        let item = item_at(&DETECTOR, &cache(PATH), &with_conda(), 10);
        assert_eq!(item.detector, "conda-pkgs");
        assert_eq!(item.label, "conda package cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }
}
