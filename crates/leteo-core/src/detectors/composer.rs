//! PHP Composer: its download cache, `~/.cache/composer` by default, and
//! each project's `vendor/`, installed from a `composer.lock` beside it.
//!
//! Composer downloads the cache again and `composer install` rebuilds
//! `vendor/` from its lockfile, so both Items regenerate.
//!
//! `composer clear-cache` takes no path: it clears whatever cache
//! `COMPOSER_CACHE_DIR` or Composer's config names. So it is used only when a
//! probe reported the cache claimed, and the Step shows that path beside the
//! command (D280); otherwise the cache is removed with `rm`. A `vendor/` is
//! always removed with `rm`.
//!
//! A `vendor/` beside both a `composer.lock` and a `Gemfile.lock` is left
//! alone: it may also hold Bundler's `vendor/bundle` and hand-vendored code
//! such as Rails' `vendor/javascript`, so the walk descends and `vendor/bundle`
//! is claimed on its own (D281).

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, COMPOSER_CACHE};

/// The lockfile whose presence beside `vendor/` makes it Composer's.
const COMPOSER_LOCK: &str = "composer.lock";

/// Bundler's lockfile; beside it, `vendor/` is not Composer's alone.
const GEMFILE_LOCK: &str = "Gemfile.lock";

/// Claims the Composer cache as one Item: the path a probe reported, when
/// the host supplied it, else the default.
///
/// Its clean method depends on the host (D39): `composer clear-cache` when
/// `composer` is installed and the host reported this cache; otherwise `rm
/// -rf` of the tree.
pub const CACHE: Detector = Detector {
    id: "composer-cache",
    label: "Composer cache",
    signature: Signature::ToolPath {
        key: COMPOSER_CACHE,
        default: "~/.cache/composer",
    },
    category: Category::PackageCaches,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_cache,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `vendor/` beside a `composer.lock` and no `Gemfile.lock`.
///
/// Its staleness is the newest of its child directories, read from
/// `vendor/` alone.
pub const VENDOR: Detector = Detector {
    id: "composer-vendor",
    label: "Composer vendor",
    signature: Signature::DirNamed {
        dir_name: "vendor",
        accept: beside_composer_lock_only,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::NewestMtime {
        files: &[],
        child_dirs: true,
        nested_dirs: &[],
    },
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// `composer clear-cache`, shown with the cache it clears, when the host
/// has `composer` and reported this cache; otherwise the tree is removed.
fn clean_cache(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("composer")
        && c.host.tool_path(COMPOSER_CACHE) == Some(c.dir.path.as_path())
    {
        CleanMethod::ToolCommandAt {
            argv: ["composer", "clear-cache"].map(String::from).to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        remove_tree(c)
    }
}

/// Whether the parent holds a regular `composer.lock` and no
/// `Gemfile.lock`. A symlink or a directory named `composer.lock` does not
/// count.
fn beside_composer_lock_only(c: &Candidate<'_>) -> bool {
    c.parent
        .is_some_and(|p| p.has_file(COMPOSER_LOCK) && !p.has_file(GEMFILE_LOCK))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_beside, matches_at, HOME};
    use crate::domain::{DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Staleness};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const CACHE_PATH: &str = "/home/ana/.cache/composer";
    const PROJ: &str = "/home/ana/code/site";
    const VENDOR_PATH: &str = "/home/ana/code/site/vendor";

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

    fn host(composer: bool, reported: Option<&str>) -> HostContext {
        HostContext {
            commands: if composer {
                BTreeSet::from(["composer".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths: reported
                .map(|p| BTreeMap::from([(COMPOSER_CACHE.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    fn vendor_matches(parent: &DirEvidence) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        VENDOR.matches(&Candidate {
            dir: &dir(VENDOR_PATH),
            parent: Some(parent),
            grandparent: None,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn claims_only_the_default_cache_when_the_host_gave_no_path() {
        assert!(matches_at(&CACHE, CACHE_PATH));
        for path in [
            "/home/ana/.cache",
            "/home/ana/.cache/composer/files",
            "/home/ana/.composer",
            "/home/ana/.config/composer",
            "/home/bea/.cache/composer",
        ] {
            assert!(!matches_at(&CACHE, path), "{path}");
        }
    }

    #[test]
    fn a_host_cache_replaces_the_default() {
        let host = host(false, Some("/data/composer"));
        let project = ProjectContext::default();
        let matches = |path: &str| {
            CACHE.matches(&Candidate {
                dir: &dir(path),
                parent: None,
                grandparent: None,
                project: &project,
                home: Path::new(HOME),
                host: &host,
            })
        };
        assert!(matches("/data/composer"));
        assert!(!matches(CACHE_PATH));
    }

    #[test]
    fn cleans_through_composer_only_at_the_reported_cache() {
        let item = item_at(&CACHE, &dir(CACHE_PATH), &host(true, Some(CACHE_PATH)), 10);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: ["composer", "clear-cache"].map(String::from).to_vec(),
                path: PathBuf::from(CACHE_PATH),
            }
        );
        assert_eq!(
            item.clean.display(),
            format!("composer clear-cache  # {CACHE_PATH}")
        );
        let fallback = CleanMethod::RemoveTree {
            path: PathBuf::from(CACHE_PATH),
        };
        for host in [
            host(true, None),
            host(false, Some(CACHE_PATH)),
            HostContext::default(),
        ] {
            let item = item_at(&CACHE, &dir(CACHE_PATH), &host, 10);
            assert_eq!(item.clean, fallback, "{host:?}");
        }
    }

    #[test]
    fn the_cache_regenerates_as_a_package_cache() {
        let item = item_at(&CACHE, &dir(CACHE_PATH), &HostContext::default(), 10);
        assert_eq!(item.detector, "composer-cache");
        assert_eq!(item.label, "Composer cache");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }

    #[test]
    fn vendor_is_claimed_beside_a_composer_lock() {
        assert!(vendor_matches(&proj(&[(COMPOSER_LOCK, EntryKind::File)])));
        assert!(vendor_matches(&proj(&[
            (COMPOSER_LOCK, EntryKind::File),
            ("composer.json", EntryKind::File),
        ])));
    }

    #[test]
    fn vendor_is_refused_without_a_regular_lock_or_beside_a_gemfile_lock() {
        for parent in [
            proj(&[]),
            proj(&[("composer.json", EntryKind::File)]),
            proj(&[("go.mod", EntryKind::File)]),
            proj(&[(COMPOSER_LOCK, EntryKind::Symlink)]),
            proj(&[(COMPOSER_LOCK, EntryKind::Dir)]),
            proj(&[
                (COMPOSER_LOCK, EntryKind::File),
                (GEMFILE_LOCK, EntryKind::File),
            ]),
        ] {
            assert!(!vendor_matches(&parent), "{parent:?}");
        }
        assert!(!matches_at(&VENDOR, VENDOR_PATH));
    }

    #[test]
    fn vendor_regenerates_and_is_removed_as_one_tree() {
        let lock = proj(&[(COMPOSER_LOCK, EntryKind::File)]);
        let vendor = DirEvidence {
            dir_mtimes: BTreeMap::from([("symfony".into(), 500), ("composer".into(), 200)]),
            ..dir(VENDOR_PATH)
        };
        let item = item_beside(&VENDOR, &vendor, &lock, &host(true, Some(VENDOR_PATH)), 10);
        assert_eq!(item.detector, "composer-vendor");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        assert!(!item.orphaned);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "symfony".into(),
                at: 500
            }
        );
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(VENDOR_PATH)
            }
        );
    }
}
