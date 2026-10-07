//! cargo's git dependency cache, `~/.cargo/git`.
//!
//! It holds the bare clones of git dependencies (`db`) and the checkouts
//! built from them (`checkouts`); cargo clones each again the next time a
//! build needs it. `cargo clean gc` would prune it, but it is nightly-only,
//! so the present subdirectories are removed instead. The git dir itself and
//! its `CACHEDIR.TAG` stay.

use super::{never_orphaned, remove_present, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// The subdirectories cargo regenerates.
const SUBDIRS: &[&str] = &["checkouts", "db"];

/// Claims `~/.cargo/git` as one Item, with a note to close running cargo
/// builds first: a build holds the package lock while it fetches.
pub const DETECTOR: Detector = Detector {
    id: "cargo-git",
    label: "Rust git dependencies",
    signature: Signature::KnownPath {
        path: "~/.cargo/git",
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

    const PATH: &str = "/home/ana/.cargo/git";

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
    fn claims_only_the_git_dir_in_home() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.cargo",
            "/home/ana/.cargo/git/db",
            "/home/ana/.cargo/registry",
            "/home/bea/.cargo/git",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn it_removes_only_the_present_subdirs_sorted() {
        let dir = holding(&[
            ("db", EntryKind::Dir),
            ("CACHEDIR.TAG", EntryKind::File),
            ("checkouts", EntryKind::Dir),
        ]);
        let item = item_at(&DETECTOR, &dir, &HostContext::default(), 1);
        assert_eq!(
            item.clean.display(),
            "rm -rf --one-file-system -- /home/ana/.cargo/git/checkouts /home/ana/.cargo/git/db"
        );
        let only_db = holding(&[("db", EntryKind::Dir), ("checkouts", EntryKind::File)]);
        assert_eq!(
            item_at(&DETECTOR, &only_db, &HostContext::default(), 1)
                .clean
                .display(),
            "rm -rf --one-file-system -- /home/ana/.cargo/git/db"
        );
    }

    #[test]
    fn with_none_present_it_removes_the_tree() {
        let dir = holding(&[
            ("CACHEDIR.TAG", EntryKind::File),
            ("db", EntryKind::Symlink),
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
            ("checkouts", EntryKind::Dir),
            ("db", EntryKind::Dir),
        ]);
        let argv = argv_of(&item_at(&DETECTOR, &dir, &HostContext::default(), 1).clean);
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
        assert_eq!(item.detector, "cargo-git");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert_eq!(item.note, Some("Close running cargo builds first."));
    }
}
