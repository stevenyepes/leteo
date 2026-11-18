//! Maven: its local repository, `~/.m2/repository`, and each project's
//! `target/`, the build output beside a `pom.xml`.
//!
//! Maven downloads or rebuilds all of it on the next build, so both Items
//! regenerate. Each is removed with `rm`, never `mvn clean`, which runs the
//! project's own plugins and removes whatever the build configures rather
//! than the tree shown (D279). `~/.m2` itself is never claimed: it also
//! holds `settings.xml`.
//!
//! A `target/` is also what cargo writes. One beside a `Cargo.toml`, or
//! holding the `CACHEDIR.TAG` cargo writes, is cargo's, so `cargo-target`
//! lists it and this detector leaves it alone.

use super::{
    never_orphaned, remove_tree, valid_tag, Candidate, Detector, Signature, StalenessSignal,
    CACHEDIR_TAG, CARGO_TAG_TEXT,
};
use crate::domain::{Category, Safety};

/// The project file whose presence beside `target/` makes it Maven's.
const POM: &str = "pom.xml";

/// The manifest whose presence beside `target/` makes it cargo's.
const CARGO_MANIFEST: &str = "Cargo.toml";

/// Claims `~/.m2/repository` as one Item.
pub const REPOSITORY: Detector = Detector {
    id: "maven-repository",
    label: "Maven repository",
    signature: Signature::KnownPath {
        path: "~/.m2/repository",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `target/` beside a `pom.xml` that is not cargo's.
///
/// Its staleness is the newest of its child directories, read from
/// `target/` alone. It reads `CACHEDIR.TAG` itself, so it never depends on
/// `cargo-target` being registered to tell a cargo `target/` apart.
pub const TARGET: Detector = Detector {
    id: "maven-target",
    label: "Maven build output",
    signature: Signature::DirNamed {
        dir_name: "target",
        accept: beside_pom_not_cargo,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::NewestMtime {
        files: &[],
        child_dirs: true,
        nested_dirs: &[],
    },
    files_of_interest: &[],
    files_to_read: &[CACHEDIR_TAG],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Whether the parent holds a `pom.xml` regular file and no `Cargo.toml`, and
/// the candidate holds no `CACHEDIR.TAG` written by cargo. A symlink or a
/// directory named `pom.xml` does not count.
fn beside_pom_not_cargo(c: &Candidate<'_>) -> bool {
    let beside_pom = c
        .parent
        .is_some_and(|p| p.has_file(POM) && !p.has_file(CARGO_MANIFEST));
    beside_pom && !valid_tag(c).is_some_and(|tag| tag.contains(CARGO_TAG_TEXT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::detectors::CACHEDIR_TAG_SIGNATURE;
    use crate::domain::{
        CleanMethod, DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const PROJ: &str = "/home/ana/code/app";
    const TARGET_PATH: &str = "/home/ana/code/app/target";

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    /// The project directory, holding each `(name, kind)` entry.
    fn proj(entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.into(),
                    kind,
                })
                .collect(),
            ..dir(PROJ)
        }
    }

    /// `target/`, holding a `CACHEDIR.TAG` with `text` after the signature.
    fn tagged(text: &str) -> DirEvidence {
        DirEvidence {
            entries: vec![Entry {
                name: CACHEDIR_TAG.into(),
                kind: EntryKind::File,
            }],
            contents: BTreeMap::from([(
                CACHEDIR_TAG.into(),
                format!("{CACHEDIR_TAG_SIGNATURE}\n# {text}\n"),
            )]),
            ..dir(TARGET_PATH)
        }
    }

    fn matches_beside(target: &DirEvidence, parent: &DirEvidence) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        TARGET.matches(&Candidate {
            dir: target,
            parent: Some(parent),
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn the_repository_claims_exactly_its_path() {
        assert!(matches_at(&REPOSITORY, "/home/ana/.m2/repository"));
        for path in [
            "/home/ana/.m2",
            "/home/ana/.m2/repository/org",
            "/home/ana/.m2/wrapper",
            "/home/bea/.m2/repository",
        ] {
            assert!(!matches_at(&REPOSITORY, path), "{path}");
        }
    }

    #[test]
    fn target_is_claimed_beside_a_pom() {
        let pom = proj(&[(POM, EntryKind::File)]);
        assert!(matches_beside(&dir(TARGET_PATH), &pom));
        // Another tool's tag does not make it cargo's.
        assert!(matches_beside(&tagged("created by something"), &pom));
    }

    #[test]
    fn target_is_refused_without_a_regular_pom() {
        for parent in [
            proj(&[]),
            proj(&[(POM, EntryKind::Symlink)]),
            proj(&[(POM, EntryKind::Dir)]),
        ] {
            assert!(!matches_beside(&dir(TARGET_PATH), &parent));
        }
        assert!(!matches_at(&TARGET, TARGET_PATH));
    }

    #[test]
    fn a_cargo_target_is_never_maven_s() {
        let cargo_tag = "This file is a cache directory tag created by cargo.";
        for parent in [
            proj(&[(CARGO_MANIFEST, EntryKind::File)]),
            proj(&[(POM, EntryKind::File), (CARGO_MANIFEST, EntryKind::File)]),
        ] {
            assert!(!matches_beside(&dir(TARGET_PATH), &parent));
        }
        let pom = proj(&[(POM, EntryKind::File)]);
        assert!(!matches_beside(&tagged(cargo_tag), &pom));
    }

    #[test]
    fn it_reads_the_cachedir_tag_itself() {
        assert!(TARGET.files_to_read.contains(&CACHEDIR_TAG));
    }

    #[test]
    fn staleness_is_the_newest_child_dir() {
        let pom = proj(&[(POM, EntryKind::File)]);
        let target = DirEvidence {
            dir_mtimes: BTreeMap::from([("classes".into(), 500), ("surefire".into(), 200)]),
            ..dir(TARGET_PATH)
        };
        let item = item_beside(&TARGET, &target, &pom, &HostContext::default(), 1);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "classes".into(),
                at: 500
            }
        );
    }

    #[test]
    fn each_item_regenerates_and_is_removed_as_one_tree() {
        let host = HostContext::default();
        let repo = item_at(&REPOSITORY, &dir("/home/ana/.m2/repository"), &host, 10);
        assert_eq!(repo.detector, "maven-repository");
        assert_eq!(repo.category, Category::PackageCaches);
        assert_eq!(repo.safety, Safety::Regenerates);
        assert_eq!(repo.staleness, Staleness::Unknown);
        assert_eq!(
            repo.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/.m2/repository")
            }
        );

        let pom = proj(&[(POM, EntryKind::File)]);
        let target = item_beside(&TARGET, &dir(TARGET_PATH), &pom, &host, 10);
        assert_eq!(target.detector, "maven-target");
        assert_eq!(target.category, Category::BuildArtifacts);
        assert_eq!(target.safety, Safety::Regenerates);
        assert!(!target.orphaned);
        assert_eq!(
            target.clean.display(),
            format!("rm -rf --one-file-system -- {TARGET_PATH}")
        );
    }
}
