//! Hugging Face models, datasets and Spaces in the hub cache,
//! `~/.cache/huggingface/hub/<kind>--<owner>--<name>`, or the `hub` directory
//! under `$HF_HOME` when the user set it.
//!
//! Each repo directory is its own Item, so every model is chosen on its own,
//! and removed as one tree: `huggingface-cli delete-cache` is interactive, and
//! a repo's blobs are never shared with another repo. A model is the user's
//! call — downloading it again can take hours — so it is never pre-selected.
//! Its staleness is the mtime of its `refs/` directory, which changes when a
//! new revision is pulled (D227). `.locks/` and `version.txt` are never
//! claimed.

use std::path::{Path, PathBuf};

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety, HF_HUB};

/// The repo kinds the hub cache keeps, each a directory name prefix.
const REPO_PREFIXES: &[&str] = &["models--", "datasets--", "spaces--"];

/// Claims each repo directory of the hub cache as its own Large files & games
/// Item.
pub const DETECTOR: Detector = Detector {
    id: "hugging-face",
    label: "Hugging Face model",
    signature: Signature::ToolPathChild {
        key: HF_HUB,
        default: "~/.cache/huggingface/hub",
        accept: is_repo_dir,
    },
    category: Category::LargeFilesGames,
    safety: Safety::YourCall,
    staleness: StalenessSignal::ChildDirMtime { dir: "refs" },
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Whether `name` is a repo directory: a [`REPO_PREFIXES`] prefix followed by
/// at least one character.
fn is_repo_dir(name: &str) -> bool {
    REPO_PREFIXES.iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty())
    })
}

/// The hub cache under `hf_home`, the value of `$HF_HOME`, for the host to
/// supply under [`HF_HUB`]. Unset or empty gives `None`, so the default is
/// used.
pub fn hub_dir(hf_home: Option<&Path>) -> Option<PathBuf> {
    hf_home
        .filter(|home| !home.as_os_str().is_empty())
        .map(|home| home.join("hub"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::scan::known_roots;
    use crate::detectors::{Candidate, REGISTRY};
    use crate::domain::{CleanMethod, DirEvidence, HostContext, ProjectContext, Staleness};
    use std::collections::BTreeMap;

    const HUB: &str = "/home/ana/.cache/huggingface/hub";

    fn host_with(hub: &str) -> HostContext {
        HostContext {
            tool_paths: BTreeMap::from([(HF_HUB.to_string(), PathBuf::from(hub))]),
            ..HostContext::default()
        }
    }

    #[test]
    fn claims_each_repo_dir_of_the_default_hub() {
        for name in [
            "models--a--b",
            "datasets--a--b",
            "spaces--a--b",
            "models--x",
        ] {
            assert!(matches_at(&DETECTOR, &format!("{HUB}/{name}")), "{name}");
        }
    }

    #[test]
    fn refuses_the_hub_its_other_entries_and_anything_deeper() {
        for path in [
            HUB.to_string(),
            format!("{HUB}/.locks"),
            format!("{HUB}/models--"),
            format!("{HUB}/datasets--"),
            format!("{HUB}/model--a--b"),
            format!("{HUB}/models--a--b/snapshots"),
            format!("{HUB}/.locks/models--a--b"),
            "/home/ana/.cache/huggingface/models--a--b".to_string(),
            "/home/bea/.cache/huggingface/hub/models--a--b".to_string(),
        ] {
            assert!(!matches_at(&DETECTOR, &path), "{path}");
        }
    }

    #[test]
    fn a_host_hub_replaces_the_default() {
        let host = host_with("/data/hf/hub");
        let project = ProjectContext::default();
        let matches = |path: &str| {
            let dir = DirEvidence {
                path: PathBuf::from(path),
                ..DirEvidence::default()
            };
            DETECTOR.matches(&Candidate {
                dir: &dir,
                parent: None,
                grandparent: None,
                project: &project,
                home: Path::new(HOME),
                host: &host,
            })
        };
        assert!(matches("/data/hf/hub/models--x--y"));
        assert!(!matches(&format!("{HUB}/models--x--y")));
        assert!(!matches("/data/hf/hub/.locks"));
    }

    #[test]
    fn a_rescan_lists_the_children_of_the_resolved_hub() {
        let home = Path::new(HOME);
        let roots = known_roots(&DETECTOR, home, &HostContext::default());
        assert!(roots.exact.is_empty());
        assert_eq!(roots.patterns, [PathBuf::from(HUB).join("*")]);
        let roots = known_roots(&DETECTOR, home, &host_with("/data/hf/hub"));
        assert_eq!(roots.patterns, [PathBuf::from("/data/hf/hub/*")]);
    }

    #[test]
    fn an_item_removes_its_repo_dir_and_ages_by_refs() {
        let dir = DirEvidence {
            path: PathBuf::from(HUB).join("models--a--b"),
            dir_mtimes: BTreeMap::from([
                ("refs".into(), 1_700_000_000),
                ("blobs".into(), 1_790_000_000),
            ]),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 4_000_000_000);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(HUB).join("models--a--b")
            }
        );
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "refs".into(),
                at: 1_700_000_000
            }
        );
        assert_eq!(item.detector, "hugging-face");
        assert_eq!(item.label, "Hugging Face model");
        assert_eq!(item.category, Category::LargeFilesGames);
        assert_eq!(item.safety, Safety::YourCall);
    }

    #[test]
    fn hub_dir_is_hf_home_s_hub() {
        assert_eq!(
            hub_dir(Some(Path::new("/data/hf"))),
            Some(PathBuf::from("/data/hf/hub"))
        );
        assert_eq!(hub_dir(None), None);
        assert_eq!(hub_dir(Some(Path::new(""))), None);
    }

    #[test]
    fn a_scan_of_the_hub_gives_one_item_per_repo_and_none_for_locks() {
        let tree = Tree::new(HOME)
            .file(
                ".cache/huggingface/hub/models--meta--llama/blobs/aa11",
                4_000,
            )
            .file(
                ".cache/huggingface/hub/models--meta--llama/snapshots/abc/model.safetensors",
                0,
            )
            .file(".cache/huggingface/hub/models--meta--llama/refs/main", 40)
            .mtime(
                ".cache/huggingface/hub/models--meta--llama/refs",
                1_700_000_000,
            )
            .file(
                ".cache/huggingface/hub/models--qwen--coder/blobs/bb22",
                3_000,
            )
            .file(
                ".cache/huggingface/hub/datasets--org--set/blobs/cc33",
                2_000,
            )
            .file(".cache/huggingface/hub/spaces--org--demo/blobs/dd44", 1_000)
            .file(
                ".cache/huggingface/hub/.locks/models--meta--llama/aa11.lock",
                0,
            )
            .file(".cache/huggingface/hub/version.txt", 1);
        let items = tree.scan(
            REGISTRY,
            &ProjectContext::default(),
            Path::new(HOME),
            &HostContext::default(),
        );
        let ours: Vec<_> = items
            .iter()
            .filter(|i| i.detector == DETECTOR.id)
            .map(|i| (i.path.clone(), i.size_bytes, i.clean.clone()))
            .collect();
        let repo = |name: &str, size: u64| {
            let path = PathBuf::from(HUB).join(name);
            (path.clone(), size, CleanMethod::RemoveTree { path })
        };
        assert_eq!(
            ours,
            [
                repo("datasets--org--set", 2_000),
                repo("models--meta--llama", 4_040),
                repo("models--qwen--coder", 3_000),
                repo("spaces--org--demo", 1_000),
            ],
            "{items:?}"
        );
        assert!(
            items
                .iter()
                .all(|i| !i.path.starts_with(format!("{HUB}/.locks"))),
            "{items:?}"
        );
        let llama = items
            .iter()
            .find(|i| i.path.ends_with("models--meta--llama"))
            .expect("llama is listed");
        assert_eq!(
            llama.staleness,
            Staleness::EvidenceMtime {
                file: "refs".into(),
                at: 1_700_000_000
            }
        );
    }
}
