//! Ruby: the gems `gem install --user-install` keeps under each Ruby ABI
//! dir, `~/.gem/ruby/<abi>` or `~/.local/share/gem/ruby/<abi>`, and each
//! project's `vendor/bundle`, where Bundler installs a `Gemfile.lock`'s gems
//! when its path is set there.
//!
//! A user gem does not regenerate by itself: it may be a tool the user
//! installed on purpose, and an ABI dir left by an older Ruby still holds
//! what the user chose. So each ABI dir is its own Item and the user's call.
//! `~/.gem` and `~/.local/share/gem` themselves are never claimed: they also
//! hold `credentials`, the RubyGems API key, and `specs/` (D281).
//!
//! `gem cleanup --user-install` takes no path and removes only the older
//! versions of each gem, so it is used only when a probe of `gem env
//! user_gemhome` reported the ABI dir claimed, and the Step shows that path
//! beside the command (D280). Its Reconciliation then frees far less than
//! the Item's size. Otherwise the ABI dir is removed with `rm`.
//!
//! `bundle install` reinstalls a `vendor/bundle` from its lockfile, so that
//! Item regenerates and is removed with `rm`. Without a regular
//! `Gemfile.lock` two levels up, a `vendor/bundle` is not Bundler's to
//! claim.

use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Safety, GEM_USER_DIR};

/// The lockfile whose presence beside `vendor/` makes its `bundle/`
/// Bundler's.
const GEMFILE_LOCK: &str = "Gemfile.lock";

/// The directory Bundler's `vendor/bundle` sits in.
const VENDOR: &str = "vendor";

/// Claims each RubyGems user-install ABI dir as its own Item, so every Ruby
/// version is chosen on its own.
///
/// Its clean method depends on the host (D39): `gem cleanup
/// --user-install` when `gem` is installed and the host reported this dir;
/// otherwise `rm -rf` of the tree.
pub const GEMS: Detector = Detector {
    id: "ruby-gems",
    label: "RubyGems user gems",
    signature: Signature::PathPattern {
        patterns: &["~/.gem/ruby/*", "~/.local/share/gem/ruby/*"],
    },
    category: Category::PackageCaches,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_gems,
    orphaned: never_orphaned,
    note: None,
};

/// Claims a `vendor/bundle` whose project holds a `Gemfile.lock`.
///
/// Its staleness is the newest of its child directories, read from
/// `bundle/` alone.
pub const BUNDLE: Detector = Detector {
    id: "bundler-vendor",
    label: "Bundler vendored gems",
    signature: Signature::DirNamed {
        dir_name: "bundle",
        accept: in_vendor_beside_gemfile_lock,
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

/// `gem cleanup --user-install`, shown with the ABI dir it cleans, when the
/// host has `gem` and reported this dir; otherwise the tree is removed.
fn clean_gems(c: &Candidate<'_>) -> CleanMethod {
    if c.host.has_command("gem") && c.host.tool_path(GEM_USER_DIR) == Some(c.dir.path.as_path()) {
        CleanMethod::ToolCommandAt {
            argv: ["gem", "cleanup", "--user-install"]
                .map(String::from)
                .to_vec(),
            path: c.dir.path.clone(),
        }
    } else {
        remove_tree(c)
    }
}

/// Whether the parent is named `vendor` and the grandparent holds a regular
/// `Gemfile.lock`. A symlink or a directory by that name does not count.
fn in_vendor_beside_gemfile_lock(c: &Candidate<'_>) -> bool {
    c.parent.is_some_and(|p| p.name() == Some(VENDOR))
        && c.grandparent.is_some_and(|g| g.has_file(GEMFILE_LOCK))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, item_below, matches_at, HOME};
    use crate::domain::{
        preselected, DirEvidence, Entry, EntryKind, HostContext, ProjectContext, Settings,
        Staleness,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const ABI: &str = "/home/ana/.local/share/gem/ruby/3.3.0";
    const PROJ: &str = "/home/ana/code/app";
    const BUNDLE_PATH: &str = "/home/ana/code/app/vendor/bundle";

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

    fn host(gem: bool, reported: Option<&str>) -> HostContext {
        HostContext {
            commands: if gem {
                BTreeSet::from(["gem".to_string()])
            } else {
                BTreeSet::new()
            },
            tool_paths: reported
                .map(|p| BTreeMap::from([(GEM_USER_DIR.to_string(), PathBuf::from(p))]))
                .unwrap_or_default(),
            ..HostContext::default()
        }
    }

    /// Whether `BUNDLE` matches `path` below `parent` and `grandparent`.
    fn bundle_matches(
        path: &str,
        parent: Option<&DirEvidence>,
        grandparent: Option<&DirEvidence>,
    ) -> bool {
        let (project, host) = (ProjectContext::default(), HostContext::default());
        BUNDLE.matches(&Candidate {
            dir: &dir(path),
            parent,
            grandparent,
            project: &project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    #[test]
    fn claims_each_abi_dir_and_never_the_gem_home_itself() {
        for path in [
            "/home/ana/.gem/ruby/3.3.0",
            "/home/ana/.gem/ruby/2.7.0",
            ABI,
        ] {
            assert!(matches_at(&GEMS, path), "{path}");
        }
        for path in [
            "/home/ana/.gem",
            "/home/ana/.gem/ruby",
            "/home/ana/.gem/credentials",
            "/home/ana/.gem/specs",
            "/home/ana/.gem/specs/rubygems.org",
            "/home/ana/.gem/ruby/3.3.0/gems",
            "/home/ana/.local/share/gem",
            "/home/ana/.local/share/gem/ruby",
            "/home/ana/.local/share/gem/specs",
            "/home/bea/.gem/ruby/3.3.0",
        ] {
            assert!(!matches_at(&GEMS, path), "{path}");
        }
    }

    #[test]
    fn a_gem_dir_is_the_users_call_and_never_preselected() {
        let item = item_at(&GEMS, &dir(ABI), &HostContext::default(), 10);
        assert_eq!(item.detector, "ruby-gems");
        assert_eq!(item.label, "RubyGems user gems");
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
        assert!(!preselected(&item, 1_800_000_000, &Settings::default()));
    }

    #[test]
    fn cleans_through_gem_only_at_the_reported_abi_dir() {
        let item = item_at(&GEMS, &dir(ABI), &host(true, Some(ABI)), 10);
        assert_eq!(
            item.clean,
            CleanMethod::ToolCommandAt {
                argv: ["gem", "cleanup", "--user-install"]
                    .map(String::from)
                    .to_vec(),
                path: PathBuf::from(ABI),
            }
        );
        assert_eq!(
            item.clean.display(),
            format!("gem cleanup --user-install  # {ABI}")
        );
        let fallback = CleanMethod::RemoveTree {
            path: PathBuf::from(ABI),
        };
        for host in [
            host(true, None),
            host(true, Some("/home/ana/.gem/ruby/3.3.0")),
            host(false, Some(ABI)),
            HostContext::default(),
        ] {
            let item = item_at(&GEMS, &dir(ABI), &host, 10);
            assert_eq!(item.clean, fallback, "{host:?}");
        }
    }

    #[test]
    fn bundle_is_claimed_in_vendor_beside_a_gemfile_lock() {
        let lock = proj(&[(GEMFILE_LOCK, EntryKind::File)]);
        let vendor = dir("/home/ana/code/app/vendor");
        assert!(bundle_matches(BUNDLE_PATH, Some(&vendor), Some(&lock)));
    }

    #[test]
    fn bundle_is_refused_without_a_regular_lockfile_or_outside_vendor() {
        let vendor = dir("/home/ana/code/app/vendor");
        for grandparent in [
            proj(&[]),
            proj(&[("Gemfile", EntryKind::File)]),
            proj(&[(GEMFILE_LOCK, EntryKind::Symlink)]),
            proj(&[(GEMFILE_LOCK, EntryKind::Dir)]),
        ] {
            assert!(!bundle_matches(
                BUNDLE_PATH,
                Some(&vendor),
                Some(&grandparent)
            ));
        }
        let lock = proj(&[(GEMFILE_LOCK, EntryKind::File)]);
        // Not inside a `vendor/`.
        let lib = dir("/home/ana/code/app/lib");
        assert!(!bundle_matches(
            "/home/ana/code/app/lib/bundle",
            Some(&lib),
            Some(&lock)
        ));
        // No grandparent: the parent is where the Scan started.
        assert!(!bundle_matches(BUNDLE_PATH, Some(&vendor), None));
        assert!(!bundle_matches(BUNDLE_PATH, None, None));
        // Another name inside `vendor/`.
        assert!(!bundle_matches(
            "/home/ana/code/app/vendor/javascript",
            Some(&vendor),
            Some(&lock)
        ));
    }

    #[test]
    fn a_bundle_regenerates_and_is_removed_as_one_tree() {
        let lock = proj(&[(GEMFILE_LOCK, EntryKind::File)]);
        let vendor = dir("/home/ana/code/app/vendor");
        let bundle = DirEvidence {
            dir_mtimes: BTreeMap::from([("ruby".into(), 500)]),
            ..dir(BUNDLE_PATH)
        };
        let item = item_below(
            &BUNDLE,
            &bundle,
            &vendor,
            &lock,
            &host(true, Some(BUNDLE_PATH)),
            10,
        );
        assert_eq!(item.detector, "bundler-vendor");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        assert!(!item.orphaned);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "ruby".into(),
                at: 500
            }
        );
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from(BUNDLE_PATH)
            }
        );
    }
}
