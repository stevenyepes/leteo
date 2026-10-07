//! The user's Trash, `~/.local/share/Trash`, per the freedesktop Trash
//! specification.
//!
//! What is in it was deleted by the user once already, but it is still the
//! user's files: the Item is amber and never pre-selected.

use super::{never_orphaned, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety};

/// The subdirectories the `find` fallback empties: the trashed files and
/// their `.trashinfo` records.
const EMPTIED: [&str; 2] = ["files", "info"];

/// Claims `~/.local/share/Trash` as one Item, sized as the whole directory.
///
/// Its clean method depends on the host (D39): `gio trash --empty` when `gio`
/// is installed, so the desktop's own Trash empties it; otherwise a `find`
/// that empties `files/` and `info/` without crossing filesystems.
pub const DETECTOR: Detector = Detector {
    id: "trash",
    label: "Trash",
    signature: Signature::KnownPath {
        path: "~/.local/share/Trash",
    },
    category: Category::SystemApps,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: empty_trash,
    orphaned: never_orphaned,
    note: None,
};

/// `gio trash --empty` when the host has `gio`. Otherwise `find <present>
/// -xdev -mindepth 1 -delete` over whichever of `files/` and `info/` the
/// Trash holds; with neither, the Trash directory itself is removed, so the
/// `find` never runs without a starting path, where it would default to `.`.
fn empty_trash(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("gio") {
        return CleanMethod::ToolCommand {
            argv: vec!["gio".into(), "trash".into(), "--empty".into()],
        };
    }
    let present: Vec<String> = EMPTIED
        .iter()
        .filter(|sub| c.dir.has_dir(sub))
        .map(|sub| c.dir.path.join(sub).to_string_lossy().into_owned())
        .collect();
    if present.is_empty() {
        return CleanMethod::RemoveTree {
            path: c.dir.path.clone(),
        };
    }
    let mut argv = vec!["find".to_string()];
    argv.extend(present);
    argv.extend(["-xdev", "-mindepth", "1", "-delete"].map(String::from));
    CleanMethod::ToolCommand { argv }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::domain::{preselected, DirEvidence, Entry, EntryKind, HostContext, Settings};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const PATH: &str = "/home/ana/.local/share/Trash";

    fn trash(subdirs: &[&str]) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(PATH),
            entries: subdirs
                .iter()
                .map(|name| Entry {
                    name: name.to_string(),
                    kind: EntryKind::Dir,
                })
                .collect(),
            ..DirEvidence::default()
        }
    }

    fn with_gio() -> HostContext {
        HostContext {
            commands: BTreeSet::from(["gio".to_string()]),
            cargo_target_dirs: BTreeSet::new(),
        }
    }

    #[test]
    fn claims_only_the_trash_dir_in_home() {
        assert!(matches_at(&DETECTOR, PATH));
        for path in [
            "/home/ana/.local/share/Trash/files",
            "/home/ana/.Trash",
            "/home/bea/.local/share/Trash",
        ] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }

    #[test]
    fn empties_through_gio_when_the_host_has_it() {
        let item = item_at(&DETECTOR, &trash(&["files", "info"]), &with_gio(), 10);
        assert_eq!(item.clean.display(), "gio trash --empty");
    }

    #[test]
    fn empties_files_and_info_with_find_without_gio() {
        let item = item_at(
            &DETECTOR,
            &trash(&["files", "info", "expunged"]),
            &HostContext::default(),
            10,
        );
        assert_eq!(
            item.clean.display(),
            "find /home/ana/.local/share/Trash/files /home/ana/.local/share/Trash/info \
             -xdev -mindepth 1 -delete"
        );
    }

    #[test]
    fn find_lists_only_the_subdirs_present() {
        let item = item_at(&DETECTOR, &trash(&["files"]), &HostContext::default(), 10);
        assert_eq!(
            item.clean.display(),
            "find /home/ana/.local/share/Trash/files -xdev -mindepth 1 -delete"
        );
    }

    #[test]
    fn find_never_runs_without_a_starting_path() {
        let item = item_at(&DETECTOR, &trash(&[]), &HostContext::default(), 10);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(PATH)
            }
        );
    }

    #[test]
    fn is_the_users_call_and_never_preselected() {
        let item = item_at(&DETECTOR, &trash(&["files"]), &with_gio(), 10);
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::YourCall);
        assert!(!item.orphaned);
        assert_eq!(item.label, "Trash");
        assert!(!preselected(&item, 1_800_000_000, &Settings::default()));
    }
}
