//! The shared target dir a cargo config names: `build.target-dir` in
//! `~/.cargo/config.toml`, or `CARGO_TARGET_DIR`.
//!
//! Every project builds into it, so no `Cargo.toml` sits beside it and none
//! owns it. cargo rebuilds what is removed, so it regenerates. `cargo clean`
//! needs a manifest, so it is removed as one tree, and it is never orphaned:
//! the config that names it is its owner.

use super::{
    never_orphaned, remove_tree, Detector, Signature, StalenessSignal, CACHEDIR_TAG,
    CARGO_PROFILE_SUBDIRS, RUSTC_INFO,
};
use crate::domain::{Category, Safety};

/// Claims a directory listed in
/// [`HostContext::cargo_target_dirs`](crate::domain::HostContext::cargo_target_dirs)
/// that holds cargo's `CACHEDIR.TAG`. It outranks `cargo-target`, so the
/// configured dir is never mistaken for an orphan.
///
/// Its staleness reads like `cargo-target`'s: the newest of
/// `.rustc_info.json`, the child directories and the `deps/`, `.fingerprint/`
/// and `incremental/` inside each (D64).
pub const DETECTOR: Detector = Detector {
    id: "cargo-shared-target",
    label: "Rust shared build output",
    signature: Signature::ConfiguredTargetDir,
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::NewestMtime {
        files: &[RUSTC_INFO],
        child_dirs: true,
        nested_dirs: CARGO_PROFILE_SUBDIRS,
    },
    files_of_interest: &[RUSTC_INFO],
    files_to_read: &[CACHEDIR_TAG],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::item_at;
    use crate::domain::{CleanMethod, DirEvidence, HostContext};
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/shared/target";

    fn listed() -> HostContext {
        HostContext {
            cargo_target_dirs: [PathBuf::from(PATH)].into(),
            ..HostContext::default()
        }
    }

    fn shared() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(PATH),
            ..DirEvidence::default()
        }
    }

    #[test]
    fn it_removes_exactly_its_own_tree() {
        let item = item_at(&DETECTOR, &shared(), &listed(), 1);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
        assert_eq!(
            item.clean.display(),
            format!("rm -rf --one-file-system -- {PATH}")
        );
    }

    #[test]
    fn it_is_never_orphaned() {
        for host in [listed(), HostContext::default()] {
            assert!(!item_at(&DETECTOR, &shared(), &host, 1).orphaned);
        }
    }

    #[test]
    fn it_is_build_artifacts_regenerates_without_a_tip_or_note() {
        let item = item_at(&DETECTOR, &shared(), &listed(), 1);
        assert_eq!(item.detector, "cargo-shared-target");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        assert!(item.recurrence_tip.is_none());
        assert!(item.note.is_none());
    }
}
