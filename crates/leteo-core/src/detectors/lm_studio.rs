//! LM Studio models, `~/.lmstudio/models/<publisher>/<model>`, and the older
//! `~/.cache/lm-studio/models/<publisher>/<model>`.
//!
//! Each model directory is its own Item, removed as one tree. A model is the
//! user's call — downloading it again can take hours — so it is never
//! pre-selected. LM Studio keeps no record of when a model was last loaded
//! that the evidence holds, so its staleness is unknown (D227).

use super::{never_orphaned, remove_tree, Detector, Signature, StalenessSignal};
use crate::domain::{Category, Safety};

/// Claims each `publisher/model` directory as its own Large files & games
/// Item. Neither `models` nor a publisher directory is ever claimed.
pub const DETECTOR: Detector = Detector {
    id: "lm-studio",
    label: "LM Studio model",
    signature: Signature::PathPattern {
        patterns: &["~/.lmstudio/models/*/*", "~/.cache/lm-studio/models/*/*"],
    },
    category: Category::LargeFilesGames,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, Tree, HOME};
    use crate::detectors::REGISTRY;
    use crate::domain::{CleanMethod, DirEvidence, HostContext, ProjectContext, Staleness};
    use std::path::{Path, PathBuf};

    const MODELS: &str = "/home/ana/.lmstudio/models";

    #[test]
    fn claims_each_publisher_model_dir_in_either_location() {
        assert!(matches_at(&DETECTOR, &format!("{MODELS}/pub/model")));
        assert!(matches_at(
            &DETECTOR,
            "/home/ana/.cache/lm-studio/models/pub/model"
        ));
    }

    #[test]
    fn refuses_models_a_publisher_and_anything_inside_a_model() {
        for path in [
            MODELS.to_string(),
            format!("{MODELS}/pub"),
            format!("{MODELS}/pub/model/file-dir"),
            "/home/ana/.cache/lm-studio/models/pub".to_string(),
            "/home/bea/.lmstudio/models/pub/model".to_string(),
        ] {
            assert!(!matches_at(&DETECTOR, &path), "{path}");
        }
    }

    #[test]
    fn an_item_removes_its_model_dir() {
        let path = PathBuf::from(MODELS).join("lmstudio-community/Qwen2.5-Coder-32B-Instruct-GGUF");
        let dir = DirEvidence {
            path: path.clone(),
            ..DirEvidence::default()
        };
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 1);
        assert_eq!(item.clean, CleanMethod::RemoveTree { path });
        assert_eq!(item.staleness, Staleness::Unknown);
        assert_eq!(item.category, Category::LargeFilesGames);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.label, "LM Studio model");
    }

    #[test]
    fn a_scan_gives_one_item_per_publisher_model_dir() {
        let tree = Tree::new(HOME)
            .file(
                ".lmstudio/models/lmstudio-community/Qwen2.5-Coder-32B-Instruct-GGUF/q4.gguf",
                3_000,
            )
            .file(
                ".lmstudio/models/lmstudio-community/Llama-3.2-3B-Instruct-GGUF/q8.gguf",
                2_000,
            )
            .file(
                ".lmstudio/models/bartowski/gemma-2-9b-it-GGUF/q4.gguf",
                1_000,
            )
            .file(".lmstudio/models/bartowski/gemma-2-9b-it-GGUF/sub/extra", 5);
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
        let model = |rel: &str, size: u64| {
            let path = PathBuf::from(MODELS).join(rel);
            (path.clone(), size, CleanMethod::RemoveTree { path })
        };
        assert_eq!(
            ours,
            [
                model("bartowski/gemma-2-9b-it-GGUF", 1_005),
                model("lmstudio-community/Llama-3.2-3B-Instruct-GGUF", 2_000),
                model("lmstudio-community/Qwen2.5-Coder-32B-Instruct-GGUF", 3_000),
            ],
            "{items:?}"
        );
    }
}
