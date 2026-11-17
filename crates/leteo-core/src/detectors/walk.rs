//! The descent rule every walk over a Volume follows.
//!
//! Two decisions, both pure: whether a child entry may be entered at all
//! ([`may_enter`]), and whether a directory is claimed and sized whole or
//! descended into ([`visit`]). The scan engine in `src-tauri` and the test
//! fixture both call these rather than restating them, so the rule that keeps
//! a Scan on one filesystem, off symlinks, and from counting a directory twice
//! has one home.

use super::{classify_enabled, Candidate, Claim, Detector, REGISTRY};
use crate::domain::EntryKind;

/// Whether a walk may enter a child entry, either to classify it or to add
/// it to a claimed directory's size.
///
/// True only for a [`EntryKind::Dir`] on `scan_dev`, the device of the
/// directory the Scan started from. Scans never cross filesystems and never
/// follow symlinks, so a symlink, a regular file, anything in
/// [`EntryKind::Other`], or a directory on another device is never entered.
/// `kind` and `dev` must come from an `lstat` of the entry, not a `stat`.
pub fn may_enter(kind: EntryKind, dev: u64, scan_dev: u64) -> bool {
    kind == EntryKind::Dir && dev == scan_dev
}

/// What a walk does with one directory, decided by [`visit`].
#[derive(Debug)]
pub enum Visit<'a> {
    /// A detector claimed the directory. Size it as its whole subtree,
    /// entering only what [`may_enter`] allows, and classify nothing inside
    /// it, so no directory is counted twice.
    Claimed(Claim<'a>),
    /// No detector claimed it. Offer each child for which [`may_enter`] holds
    /// as a [`Candidate`] of its own, with this directory as its parent.
    Descend,
}

/// What a walk does with the candidate, judged against [`REGISTRY`]. See
/// [`visit_with`].
pub fn visit(c: Candidate<'_>) -> Visit<'_> {
    visit_with(REGISTRY, c)
}

/// What a walk does with the candidate, judged against `registry`: stop on
/// the claim [`classify_with`](super::classify_with) returns, or descend
/// when there is none.
pub fn visit_with<'a>(registry: &'static [Detector], c: Candidate<'a>) -> Visit<'a> {
    visit_enabled(registry, &[], c)
}

/// What a walk does with the candidate, judged against `registry` without
/// the detectors whose ids are in `disabled`: stop on the claim
/// [`classify_enabled`] returns, or descend when there is none. A directory
/// only a disabled detector would claim is descended into, so an enabled
/// detector may still claim inside it.
pub fn visit_enabled<'a>(
    registry: &'static [Detector],
    disabled: &[String],
    c: Candidate<'a>,
) -> Visit<'a> {
    match classify_enabled(registry, disabled, c) {
        Some(claim) => Visit::Claimed(claim),
        None => Visit::Descend,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::{CACHEDIR_TAG, CACHEDIR_TAG_SIGNATURE};
    use crate::domain::{DirEvidence, Entry, HostContext, ProjectContext};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const SCAN_DEV: u64 = 1;

    #[test]
    fn a_dir_on_the_scan_device_is_entered() {
        assert!(may_enter(EntryKind::Dir, SCAN_DEV, SCAN_DEV));
    }

    #[test]
    fn a_dir_on_another_device_is_not_entered() {
        assert!(!may_enter(EntryKind::Dir, 2, SCAN_DEV));
    }

    #[test]
    fn a_symlink_is_not_entered_on_any_device() {
        assert!(!may_enter(EntryKind::Symlink, SCAN_DEV, SCAN_DEV));
        assert!(!may_enter(EntryKind::Symlink, 2, SCAN_DEV));
    }

    #[test]
    fn a_file_or_other_entry_is_not_entered() {
        for kind in [EntryKind::File, EntryKind::Other] {
            assert!(!may_enter(kind, SCAN_DEV, SCAN_DEV), "{kind:?}");
        }
    }

    fn cache_dir(tagged: bool) -> DirEvidence {
        let mut dir = DirEvidence {
            path: PathBuf::from("/home/ana/proj/cache"),
            dev: SCAN_DEV,
            ..DirEvidence::default()
        };
        if tagged {
            dir.entries.push(Entry {
                name: CACHEDIR_TAG.into(),
                kind: EntryKind::File,
            });
            dir.contents = BTreeMap::from([(CACHEDIR_TAG.into(), CACHEDIR_TAG_SIGNATURE.into())]);
        }
        dir
    }

    fn parent() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/proj"),
            dev: SCAN_DEV,
            ..DirEvidence::default()
        }
    }

    #[test]
    fn a_tagged_candidate_is_claimed() {
        let (dir, parent, project) = (cache_dir(true), parent(), ProjectContext::default());
        let c = Candidate {
            dir: &dir,
            parent: Some(&parent),
            grandparent: None,
            project: &project,
            home: Path::new("/home/ana"),
            host: &HostContext::default(),
        };
        match visit(c) {
            Visit::Claimed(claim) => {
                assert_eq!(claim.detector.id, "cachedir-tag");
                assert_eq!(claim.candidate.dir.path, dir.path);
            }
            Visit::Descend => panic!("a tagged directory must be claimed"),
        }
    }

    #[test]
    fn an_untagged_candidate_is_descended_into() {
        let (dir, parent, project) = (cache_dir(false), parent(), ProjectContext::default());
        let c = Candidate {
            dir: &dir,
            parent: Some(&parent),
            grandparent: None,
            project: &project,
            home: Path::new("/home/ana"),
            host: &HostContext::default(),
        };
        assert!(matches!(visit(c), Visit::Descend));
    }

    #[test]
    fn a_candidate_only_a_disabled_detector_claims_is_descended_into() {
        let (dir, parent, project) = (cache_dir(true), parent(), ProjectContext::default());
        let c = Candidate {
            dir: &dir,
            parent: Some(&parent),
            grandparent: None,
            project: &project,
            home: Path::new("/home/ana"),
            host: &HostContext::default(),
        };
        let disabled = ["cachedir-tag".to_string()];
        assert!(matches!(
            visit_enabled(REGISTRY, &disabled, c),
            Visit::Descend
        ));
        assert!(matches!(visit_enabled(REGISTRY, &[], c), Visit::Claimed(_)));
    }
}
