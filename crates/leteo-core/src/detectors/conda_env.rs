//! conda environments, `<root>/envs/<name>` under each conda root in home
//! ([`CONDA_ROOTS`](super::conda_pkgs::CONDA_ROOTS)).
//!
//! An environment does not regenerate by itself: rebuilding it needs the
//! packages it was made with, which nothing beside it records. Whether it is
//! still needed is the user's call, so its Items are never pre-selected.
//!
//! The clean command pins the environment by `--prefix`, never by `-n`: a
//! name resolves against the `envs_dirs` of whichever conda is on `PATH`, so
//! with two roots each holding an `ml`, `-n ml` could remove the one not
//! shown (D278).

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// Claims each `<root>/envs/*` directory as its own Item, so every
/// environment is chosen on its own. `envs` itself is never claimed, and
/// neither is a symlink inside it, which a Scan never follows.
pub const DETECTOR: Detector = Detector {
    id: "conda-env",
    label: "conda environment",
    signature: Signature::PathPattern {
        patterns: &[
            "~/miniconda3/envs/*",
            "~/anaconda3/envs/*",
            "~/miniforge3/envs/*",
            "~/mambaforge/envs/*",
            "~/.conda/envs/*",
        ],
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

/// `conda env remove -y --prefix <env>` when the host has `conda`; `-y` stops
/// it asking for confirmation. Without conda, or for a path that is not UTF-8
/// (cannot be passed on), the environment is removed as one tree instead.
fn clean(c: &Candidate<'_>) -> CleanMethod {
    match c.dir.path.to_str() {
        Some(prefix) if c.host.has_command("conda") => CleanMethod::ToolCommand {
            argv: ["conda", "env", "remove", "-y", "--prefix", prefix]
                .into_iter()
                .map(str::to_string)
                .collect(),
        },
        _ => remove_tree(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::conda_pkgs::CONDA_ROOTS;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::REGISTRY;
    use crate::domain::{
        preselected, DirEvidence, HostContext, ProjectContext, Settings, Staleness,
    };
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    const ENVS: &str = "/home/ana/miniconda3/envs";

    fn with_conda() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["conda".to_string()]),
            ..HostContext::default()
        }
    }

    fn item_named(name: &str, host: &HostContext) -> crate::domain::Item {
        let dir = DirEvidence {
            path: PathBuf::from(ENVS).join(name),
            ..DirEvidence::default()
        };
        item_at(&DETECTOR, &dir, host, 1)
    }

    #[test]
    fn its_patterns_are_each_root_s_envs() {
        let Signature::PathPattern { patterns } = DETECTOR.signature else {
            panic!("a path pattern");
        };
        let want: Vec<String> = CONDA_ROOTS.iter().map(|r| format!("{r}/envs/*")).collect();
        assert_eq!(patterns, want);
    }

    #[test]
    fn claims_each_env_one_level_below_envs() {
        assert!(matches_at(&DETECTOR, "/home/ana/miniconda3/envs/ml"));
        assert!(matches_at(&DETECTOR, "/home/ana/.conda/envs/tool"));
        assert!(matches_at(&DETECTOR, "/home/ana/mambaforge/envs/py312"));
        for path in [
            ENVS,
            "/home/ana/miniconda3/envs/ml/bin",
            "/home/ana/miniconda3",
            "/home/ana/miniconda3/pkgs",
            "/opt/miniconda3/envs/ml",
            "/home/bea/miniconda3/envs/ml",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn a_symlinked_env_is_never_claimed() {
        let tree = Tree::new(HOME)
            .file("miniconda3/envs/ml/bin/python", 100)
            .symlink("miniconda3/envs/alias", "miniconda3/envs/ml");
        let claimed: Vec<_> = tree
            .scan(
                REGISTRY,
                &ProjectContext::default(),
                Path::new(HOME),
                &with_conda(),
            )
            .into_iter()
            .filter(|i| i.detector == DETECTOR.id)
            .map(|i| i.path)
            .collect();
        assert_eq!(claimed, [PathBuf::from(ENVS).join("ml")]);
    }

    #[test]
    fn it_removes_the_env_by_its_prefix_with_conda_on_the_host() {
        let item = item_named("ml", &with_conda());
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommand {
                argv: [
                    "conda",
                    "env",
                    "remove",
                    "-y",
                    "--prefix",
                    "/home/ana/miniconda3/envs/ml",
                ]
                .map(String::from)
                .to_vec(),
            }
        );
    }

    #[test]
    fn it_removes_the_exact_env_dir_without_conda() {
        let item = item_named("ml", &HostContext::default());
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(ENVS).join("ml")
            }
        );
    }

    #[test]
    fn item_is_the_users_call_and_never_preselected() {
        let mut item = item_named("ml", &HostContext::default());
        assert_eq!(item.detector, "conda-env");
        assert_eq!(item.label, "conda environment");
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
}
