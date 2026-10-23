//! A project's Python virtualenv: a directory holding a `pyvenv.cfg`, beside
//! the manifest that describes it.
//!
//! The manifest beside it — `pyproject.toml`, `uv.lock`, `poetry.lock` or a
//! `requirements*.txt` — rebuilds it with `uv sync`, `poetry install` or
//! `pip install -r`, so the Item regenerates. A venv with no manifest beside
//! it is `python-venv-unmanaged`'s to claim. Neither claims an installed
//! tool's venv under pipx or `uv tool`, a protected root such as a repository
//! root, or a directory holding a manifest itself: a real venv never holds
//! one, while a project venv'd in place with `python -m venv .` does, and
//! claiming it would remove the project's source (D235).
//!
//! Its staleness is a proxy: the newest mtime of `pyvenv.cfg` and of the
//! venv's child directories, such as `bin/`, which an install touches. The
//! exact signal, the newest `lib/python*/site-packages` entry, needs a walker
//! change, since the walk never descends into a claimed directory; that is a
//! follow-up.

use super::{
    expand_home, never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal,
};
use crate::domain::{Category, DirEvidence, EntryKind, Safety};

/// The file every venv holds at its root.
pub(super) const PYVENV_CFG: &str = "pyvenv.cfg";

/// The manifests with a fixed name that rebuild a venv beside them.
const MANIFESTS: &[&str] = &["pyproject.toml", "uv.lock", "poetry.lock"];

/// The directories whose direct children are installed tools' venvs: pipx's,
/// its legacy `~/.local/pipx/venvs` (which pipx keeps using when it exists),
/// and `uv tool`'s. `PIPX_HOME` and `UV_TOOL_DIR` move them; only the shell can
/// read those (OPEN_QUESTIONS §16).
const TOOL_VENV_ROOTS: &[&str] = &[
    "~/.local/share/pipx/venvs",
    "~/.local/pipx/venvs",
    "~/.local/share/uv/tools",
];

/// Claims each venv beside a project manifest as one Item, sized as its whole
/// tree.
pub const DETECTOR: Detector = Detector {
    id: "python-venv",
    label: "Python virtualenv",
    signature: Signature::HoldsFile {
        file: PYVENV_CFG,
        accept: managed,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::NewestMtime {
        files: &[PYVENV_CFG],
        child_dirs: true,
        nested_dirs: &[],
    },
    files_of_interest: &[PYVENV_CFG],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Whether the venv is a project's: a manifest sits beside it, none sits in
/// it, and it is not an installed tool's.
fn managed(c: &Candidate<'_>) -> bool {
    has_manifest_beside(c) && !holds_manifest(c) && !is_tool_install(c)
}

/// Whether the venv's parent holds a manifest ([`holds_any_manifest`]). A
/// venv with no parent in the Scan has none beside it.
pub(super) fn has_manifest_beside(c: &Candidate<'_>) -> bool {
    c.parent.is_some_and(holds_any_manifest)
}

/// Whether the candidate itself holds a manifest ([`holds_any_manifest`]):
/// it is a project venv'd in place, not a venv.
pub(super) fn holds_manifest(c: &Candidate<'_>) -> bool {
    holds_any_manifest(c.dir)
}

/// Whether `dir` holds a regular file named `pyproject.toml`, `uv.lock` or
/// `poetry.lock`, or one whose name starts with `requirements` and ends with
/// `.txt`. A directory or a symlink by that name does not count.
fn holds_any_manifest(dir: &DirEvidence) -> bool {
    dir.entries.iter().any(|e| {
        e.kind == EntryKind::File
            && (MANIFESTS.contains(&e.name.as_str())
                || (e.name.starts_with("requirements") && e.name.ends_with(".txt")))
    })
}

/// Whether the venv is a direct child of one of [`TOOL_VENV_ROOTS`]:
/// `~/.local/share/pipx/venvs`, the legacy `~/.local/pipx/venvs` or
/// `~/.local/share/uv/tools`. Nothing in a project rebuilds an installed
/// tool's venv, so neither venv detector claims it, whatever sits beside it.
pub(super) fn is_tool_install(c: &Candidate<'_>) -> bool {
    c.dir.path.parent().is_some_and(|parent| {
        TOOL_VENV_ROOTS
            .iter()
            .any(|root| parent == expand_home(root, c.home))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_beside, HOME};
    use crate::domain::{
        preselected, DirEvidence, Entry, HostContext, ProjectContext, Settings, Staleness,
    };
    use std::path::{Path, PathBuf};

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
    const VENV: &str = "/home/ana/proj/.venv";
    const PROJ: &str = "/home/ana/proj";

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

    /// Whether the detector matches `dir` with `parent` beside it.
    fn matches(dir: &DirEvidence, parent: &DirEvidence) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        DETECTOR.matches(&Candidate {
            dir,
            parent: Some(parent),
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    fn beside(name: &str) -> DirEvidence {
        with(PROJ, &[(name, EntryKind::File)])
    }

    #[test]
    fn claims_a_venv_beside_each_kind_of_manifest() {
        for name in [
            "pyproject.toml",
            "uv.lock",
            "poetry.lock",
            "requirements.txt",
            "requirements-dev.txt",
        ] {
            assert!(matches(&venv(VENV), &beside(name)), "{name}");
        }
    }

    #[test]
    fn a_near_miss_name_is_not_a_manifest() {
        for name in [
            "requirements.in",
            "pyproject.toml.bak",
            "dev-requirements.txt",
            "Pipfile",
        ] {
            assert!(!matches(&venv(VENV), &beside(name)), "{name}");
        }
        assert!(!matches(&venv(VENV), &with(PROJ, &[])));
        let (dir, project, host) = (
            venv(VENV),
            ProjectContext::default(),
            HostContext::default(),
        );
        assert!(!DETECTOR.matches(&Candidate {
            dir: &dir,
            parent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        }));
    }

    #[test]
    fn a_symlinked_or_directory_manifest_is_not_a_manifest() {
        for kind in [EntryKind::Symlink, EntryKind::Dir] {
            let parent = with(PROJ, &[("pyproject.toml", kind)]);
            assert!(!matches(&venv(VENV), &parent), "{kind:?}");
            let parent = with(PROJ, &[("requirements.txt", kind)]);
            assert!(!matches(&venv(VENV), &parent), "{kind:?}");
        }
    }

    #[test]
    fn a_venv_whose_pyvenv_cfg_is_a_symlink_or_directory_is_not_matched() {
        for kind in [EntryKind::Symlink, EntryKind::Dir] {
            let dir = with(VENV, &[(PYVENV_CFG, kind)]);
            assert!(!matches(&dir, &beside("pyproject.toml")), "{kind:?}");
        }
        assert!(!matches(&with(VENV, &[]), &beside("pyproject.toml")));
    }

    #[test]
    fn an_installed_tools_venv_is_not_claimed_even_beside_a_manifest() {
        for (path, parent) in [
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
            let parent = with(parent, &[("pyproject.toml", EntryKind::File)]);
            assert!(!matches(&venv(path), &parent), "{path}");
        }
        // Deeper inside a tool root, or the same layout under another home,
        // is not a tool install.
        let deeper = "/home/ana/.local/share/uv/tools/ruff/proj/.venv";
        let parent = with(
            "/home/ana/.local/share/uv/tools/ruff/proj",
            &[("pyproject.toml", EntryKind::File)],
        );
        assert!(matches(&venv(deeper), &parent));
        let other = "/home/bea/.local/share/pipx/venvs/black";
        let parent = with(
            "/home/bea/.local/share/pipx/venvs",
            &[("pyproject.toml", EntryKind::File)],
        );
        assert!(matches(&venv(other), &parent));
    }

    /// The Item made of a venv beside `pyproject.toml`, with `pyvenv.cfg`
    /// and `bin/` last modified at the given times.
    fn item_with(cfg_at: i64, bin_at: i64) -> crate::domain::Item {
        let mut dir = with(
            VENV,
            &[(PYVENV_CFG, EntryKind::File), ("bin", EntryKind::Dir)],
        );
        dir.mtimes.insert(PYVENV_CFG.into(), cfg_at);
        dir.dir_mtimes.insert("bin".into(), bin_at);
        item_beside(
            &DETECTOR,
            &dir,
            &beside("pyproject.toml"),
            &HostContext::default(),
            10,
        )
    }

    #[test]
    fn a_recent_install_into_an_old_venv_keeps_it_fresh() {
        let item = item_with(NOW - 400 * DAY, NOW - DAY);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "bin".into(),
                at: NOW - DAY
            }
        );
        assert!(!preselected(&item, NOW, &Settings::default()));
    }

    #[test]
    fn an_all_old_venv_is_stale() {
        let item = item_with(NOW - 400 * DAY, NOW - 500 * DAY);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: PYVENV_CFG.into(),
                at: NOW - 400 * DAY
            }
        );
        assert!(preselected(&item, NOW, &Settings::default()));
    }

    #[test]
    fn item_is_a_regenerating_build_artifact_removed_as_one_tree() {
        let item = item_with(NOW, NOW);
        assert_eq!(item.detector, "python-venv");
        assert_eq!(item.label, "Python virtualenv");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        assert!(!item.orphaned);
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/proj/.venv"
        );
    }
}
