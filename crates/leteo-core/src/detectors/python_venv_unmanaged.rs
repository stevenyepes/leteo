//! A Python virtualenv with no project manifest beside it: a directory
//! holding a `pyvenv.cfg` whose parent holds no `pyproject.toml`, `uv.lock`,
//! `poetry.lock` or `requirements*.txt`.
//!
//! Nothing beside it says what it holds, so it may hold packages installed by
//! hand that nothing rebuilds. Marking it the user's call is a judgement made
//! when the feature was decomposed, not something the evidence proves: its
//! Items are never pre-selected, whatever their age. A venv beside a manifest
//! is `python-venv`'s, so no venv is claimed by both. Neither claims an
//! installed tool's venv under pipx or `uv tool`, a protected root such as a
//! repository root, or a directory that is not shaped like a venv, such as a
//! folder of scripts venv'd in place (D235, D237).
//!
//! A `.tox` or `.nox` venv has no manifest beside it either, so it shows
//! amber although tox or nox rebuilds it; telling those apart waits for Tier 2.
//!
//! Its staleness is `python-venv`'s proxy: the newest mtime of `pyvenv.cfg`
//! and of the venv's child directories.

use super::python_venv::{self, has_manifest_beside, is_tool_install, is_venv_shaped, PYVENV_CFG};
use super::{never_orphaned, remove_tree, Candidate, Detector, Signature};
use crate::domain::{Category, Safety};

/// Claims each venv with no manifest beside it as one Item, sized as its
/// whole tree.
pub const DETECTOR: Detector = Detector {
    id: "python-venv-unmanaged",
    label: "Python virtualenv without a manifest",
    signature: Signature::HoldsFile {
        file: PYVENV_CFG,
        accept: unmanaged,
    },
    category: Category::BuildArtifacts,
    safety: Safety::YourCall,
    staleness: python_venv::DETECTOR.staleness,
    files_of_interest: python_venv::DETECTOR.files_of_interest,
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: Some("May hold packages installed by hand."),
};

/// Whether the venv is no project's: no manifest sits beside it, it is
/// shaped like a venv, and it is not an installed tool's.
fn unmanaged(c: &Candidate<'_>) -> bool {
    !has_manifest_beside(c) && is_venv_shaped(c) && !is_tool_install(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_beside, HOME};
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext};
    use std::path::{Path, PathBuf};

    const VENV: &str = "/home/ana/scratch/venv";
    const SCRATCH: &str = "/home/ana/scratch";

    fn with(path: &str, entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.into(),
                    kind,
                })
                .collect(),
            ..DirEvidence::default()
        }
    }

    fn venv(path: &str) -> DirEvidence {
        with(path, &[(PYVENV_CFG, EntryKind::File)])
    }

    /// Whether `detector` matches `dir` with `parent` beside it.
    fn matches(detector: &Detector, dir: &DirEvidence, parent: Option<&DirEvidence>) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        detector.matches(&Candidate {
            dir,
            parent,
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn claims_a_venv_with_nothing_beside_it() {
        assert!(matches(&DETECTOR, &venv(VENV), Some(&with(SCRATCH, &[]))));
        let notes = with(SCRATCH, &[("notes.txt", EntryKind::File)]);
        assert!(matches(&DETECTOR, &venv(VENV), Some(&notes)));
    }

    #[test]
    fn the_scan_root_is_never_claimed() {
        assert!(!matches(&DETECTOR, &venv(VENV), None));
    }

    #[test]
    fn a_dir_holding_its_own_manifest_is_claimed_by_neither_venv_detector() {
        for name in [
            "pyproject.toml",
            "uv.lock",
            "poetry.lock",
            "requirements.txt",
        ] {
            let dir = with(
                VENV,
                &[(PYVENV_CFG, EntryKind::File), (name, EntryKind::File)],
            );
            for parent in [
                with(SCRATCH, &[]),
                with(SCRATCH, &[("requirements.txt", EntryKind::File)]),
            ] {
                for d in [&DETECTOR, &python_venv::DETECTOR] {
                    assert!(!matches(d, &dir, Some(&parent)), "{}: {name}", d.id);
                }
            }
        }
    }

    #[test]
    fn a_near_miss_name_or_a_non_file_manifest_leaves_it_unmanaged() {
        for name in ["requirements.in", "pyproject.toml.bak", "Pipfile"] {
            let parent = with(SCRATCH, &[(name, EntryKind::File)]);
            assert!(matches(&DETECTOR, &venv(VENV), Some(&parent)), "{name}");
        }
        for kind in [EntryKind::Symlink, EntryKind::Dir] {
            let parent = with(SCRATCH, &[("pyproject.toml", kind)]);
            assert!(matches(&DETECTOR, &venv(VENV), Some(&parent)), "{kind:?}");
        }
    }

    #[test]
    fn is_not_claimed_beside_any_manifest() {
        for name in [
            "pyproject.toml",
            "uv.lock",
            "poetry.lock",
            "requirements.txt",
            "requirements-dev.txt",
        ] {
            let parent = with(SCRATCH, &[(name, EntryKind::File)]);
            assert!(!matches(&DETECTOR, &venv(VENV), Some(&parent)), "{name}");
        }
    }

    #[test]
    fn a_venv_whose_pyvenv_cfg_is_a_symlink_or_directory_is_not_matched() {
        for kind in [EntryKind::Symlink, EntryKind::Dir] {
            let dir = with(VENV, &[(PYVENV_CFG, kind)]);
            assert!(
                !matches(&DETECTOR, &dir, Some(&with(SCRATCH, &[]))),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn an_installed_tools_venv_is_claimed_by_neither_venv_detector() {
        for (path, root) in [
            (
                "/home/ana/.local/share/pipx/venvs/black",
                "/home/ana/.local/share/pipx/venvs",
            ),
            (
                "/home/ana/.local/share/uv/tools/ruff",
                "/home/ana/.local/share/uv/tools",
            ),
            (
                "/home/ana/.local/pipx/venvs/black",
                "/home/ana/.local/pipx/venvs",
            ),
        ] {
            for parent in [
                with(root, &[]),
                with(root, &[("pyproject.toml", EntryKind::File)]),
            ] {
                for d in [&DETECTOR, &python_venv::DETECTOR] {
                    assert!(!matches(d, &venv(path), Some(&parent)), "{}: {path}", d.id);
                }
            }
        }
    }

    #[test]
    fn item_is_a_never_preselected_build_artifact_removed_as_one_tree() {
        let item = item_beside(
            &DETECTOR,
            &venv(VENV),
            &with(SCRATCH, &[]),
            &HostContext::default(),
            10,
        );
        assert_eq!(item.detector, "python-venv-unmanaged");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.note, Some("May hold packages installed by hand."));
        assert!(!item.orphaned);
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/scratch/venv"
        );
    }
}
