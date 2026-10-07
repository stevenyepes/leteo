//! cargo's crate registry cache, `~/.cargo/registry`.
//!
//! It holds the downloaded `.crate` archives (`cache`), the registry index
//! (`index`) and their unpacked sources (`src`); cargo fetches each again the
//! next time a build needs it. `cargo clean gc` would prune it, but it is
//! nightly-only, so the present subdirectories are removed instead. The
//! registry dir itself, its `CACHEDIR.TAG` and `.package-cache` lock stay.

use super::{never_orphaned, remove_present, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// The subdirectories cargo regenerates.
const SUBDIRS: &[&str] = &["cache", "index", "src"];

/// Claims `~/.cargo/registry` as one Item, with a note to close running
/// cargo builds first: a build holds the registry lock while it fetches.
pub const DETECTOR: Detector = Detector {
    id: "cargo-registry",
    label: "Rust crate registry",
    signature: Signature::KnownPath {
        path: "~/.cargo/registry",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean,
    orphaned: never_orphaned,
    note: Some("Close running cargo builds first."),
};

fn clean(c: &Candidate<'_>) -> CleanMethod {
    remove_present(c, SUBDIRS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, Staleness};
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.cargo/registry";

    fn holding(entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(PATH),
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

    fn argv_of(clean: &CleanMethod) -> Vec<String> {
        match clean {
            CleanMethod::ToolCommand { argv } => argv.clone(),
            other => panic!("expected a ToolCommand, got {other:?}"),
        }
    }

    #[test]
    fn claims_only_the_registry_dir_in_home() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cargo",
            "/home/ana/.cargo/registry/cache",
            "/home/ana/.cargo/git",
            "/home/bea/.cargo/registry",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn it_removes_only_the_present_subdirs_sorted() {
        let dir = holding(&[
            ("src", EntryKind::Dir),
            ("CACHEDIR.TAG", EntryKind::File),
            (".package-cache", EntryKind::File),
            ("cache", EntryKind::Dir),
        ]);
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 1);
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cargo/registry/cache /home/ana/.cargo/registry/src"
        );
    }

    #[test]
    fn with_none_present_it_removes_the_tree() {
        let dir = holding(&[
            ("CACHEDIR.TAG", EntryKind::File),
            ("index", EntryKind::Symlink),
        ]);
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 1);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
    }

    #[test]
    fn the_argv_never_names_the_tag_the_lock_or_the_cargo_root() {
        let dir = holding(&[
            ("CACHEDIR.TAG", EntryKind::File),
            (".package-cache", EntryKind::File),
            ("cache", EntryKind::Dir),
            ("index", EntryKind::Dir),
            ("src", EntryKind::Dir),
        ]);
        let argv = argv_of(&item_at(&DETECTOR, &dir, &HostContext::default(), 1).clean);
        assert_eq!(
            &argv[4..],
            [
                "/home/ana/.cargo/registry/cache",
                "/home/ana/.cargo/registry/index",
                "/home/ana/.cargo/registry/src",
            ]
        );
        for arg in &argv {
            assert!(!arg.contains("CACHEDIR.TAG"), "{arg}");
            assert!(!arg.contains(".package-cache"), "{arg}");
            assert_ne!(arg, "/home/ana/.cargo");
            assert_ne!(arg, PATH);
        }
    }

    #[test]
    fn item_is_a_regenerating_package_cache_with_a_note() {
        let item = item_at(&DETECTOR, &holding(&[]), &HostContext::default(), 1);
        assert_eq!(item.detector, "cargo-registry");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(item.note, Some("Close running cargo builds first."));
    }
}
