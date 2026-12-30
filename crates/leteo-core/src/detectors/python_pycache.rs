//! A repository's `__pycache__` directories, the bytecode Python writes beside
//! the modules it imports.
//!
//! Python rewrites a `.pyc` the next time its module is imported, so the Item
//! regenerates. It is claimed only inside a repository (`in_a_project`): an
//! installed package's `__pycache__` under `site-packages` looks the same, and
//! whatever installed the package owns it.
//!
//! A repository holds one `__pycache__` per package directory, often dozens,
//! each a few KiB. One row per directory would bury every other Build
//! artifacts Item, so [`aggregate`] folds a repository's `__pycache__` Items
//! into one Item at the repository root. That Item is removed with
//! `rm -rf --one-file-system -- <p1> … <pN>`, and **the operands after `--` are
//! its detail list**: the Step shows the command verbatim, every path in it.
//! [`Item`] has no field for a detail list, and none is added.
//!
//! The command is not `find <root> -name __pycache__ -exec rm …`: the Plan
//! refuses `find … -exec` (D64, D66), and that form would delete directories
//! the Scan never showed. The exact paths are what the user saw.
//!
//! One `execve` takes about 2 MiB of argv and environment, so a repository
//! with many thousands of `__pycache__` directories could exceed it. Splitting
//! one repository's Item into several past a byte budget is deferred.
//!
//! The fold must run only after `cache_remainder::remainder`: the grouped Item
//! sits at the repository root, and the remainder would otherwise read it as a
//! claim on that whole tree.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::node_modules::is_a_plugin_clone;
use super::{never_orphaned, remove_tree, Candidate, Detector, Signature, StalenessSignal};
use crate::domain::{Category, CleanMethod, Item, ProjectGroup, Safety, Staleness};

/// The directory components under which a `__pycache__` belongs to installed
/// packages or to a Node project's dependencies, never to the repository.
const THIRD_PARTY: &[&str] = &["site-packages", "dist-packages", "node_modules"];

/// Claims each `__pycache__` in a repository as one Item, sized as its whole
/// tree; [`aggregate`] then folds a repository's Items into one.
pub const DETECTOR: Detector = Detector {
    id: "python-pycache",
    label: "Python bytecode cache",
    signature: Signature::DirNamed {
        dir_name: "__pycache__",
        accept: in_a_project,
    },
    category: Category::BuildArtifacts,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: remove_tree,
    orphaned: never_orphaned,
    note: None,
};

/// Whether the `__pycache__` belongs to a repository's own code.
///
/// It must be inside a repository, and never under a `site-packages`,
/// `dist-packages` or `node_modules` component, whose code a package manager
/// installed, even when that sits inside the repository. Under a
/// dot-directory of home such as `~/.local`, the repository must be rooted
/// strictly below that dot-directory and not be a plugin manager's clone, as
/// for `node_modules`: a dotfiles repo at home does not open up
/// `~/.local/lib/python3.12/…`.
fn in_a_project(c: &Candidate<'_>) -> bool {
    let Some(root) = c.project.repo_root.as_ref() else {
        return false;
    };
    let third_party = c
        .dir
        .path
        .components()
        .any(|part| THIRD_PARTY.iter().any(|name| part.as_os_str() == *name));
    if third_party {
        return false;
    }
    let first_below_home = c
        .dir
        .path
        .strip_prefix(c.home)
        .ok()
        .and_then(|below| below.components().next())
        .map(|first| first.as_os_str());
    match first_below_home {
        Some(first) if first.as_encoded_bytes().starts_with(b".") => {
            let dot_dir = c.home.join(first);
            root.starts_with(&dot_dir) && *root != dot_dir && !is_a_plugin_clone(root)
        }
        _ => true,
    }
}

/// Folds each repository's `python-pycache` Items into one, keeping every
/// other Item as it is.
///
/// Items of any other detector, and a `python-pycache` Item with no
/// repository root or with a path that is not UTF-8, come first, unchanged
/// and in order. A non-UTF-8 path would reach `rm` only as a lossy operand
/// it silently skips, so that Item stays the `RemoveTree` it is, and the Plan
/// refuses it as it refuses any other.
///
/// Then comes one Item per repository root that has a member left, in root
/// order. Its members are sorted by path, and of several with the same path
/// only the first is kept. It sits at the root, sized as the `saturating_add`
/// sum of those members, size-complete only if every one of them is, and
/// removed by one `rm -rf --one-file-system --` over their paths. Its
/// staleness is Unknown and it is not orphaned. Its project, owner, label,
/// Category, safety and detector are the first member's.
pub fn aggregate(items: Vec<(Item, bool)>) -> Vec<(Item, bool)> {
    let mut out = Vec::with_capacity(items.len());
    let mut groups: BTreeMap<PathBuf, Vec<(Item, bool)>> = BTreeMap::new();
    for (item, complete) in items {
        let root = (item.detector == DETECTOR.id && item.path.to_str().is_some())
            .then(|| item.project.as_ref().and_then(repo_root))
            .flatten()
            .map(Path::to_path_buf);
        match root {
            Some(root) => groups.entry(root).or_default().push((item, complete)),
            None => out.push((item, complete)),
        }
    }
    out.extend(
        groups
            .into_iter()
            .filter_map(|(root, members)| fold(root, members)),
    );
    out
}

/// The repository root a group names, if it has one.
fn repo_root(group: &ProjectGroup) -> Option<&Path> {
    match group {
        ProjectGroup::AgentCheckout { repo_root } => repo_root.as_deref(),
        ProjectGroup::Worktree { repo_root, .. } | ProjectGroup::Repo { repo_root } => {
            Some(repo_root)
        }
    }
}

/// One repository's members as one Item at `root`; `None` for no members.
fn fold(root: PathBuf, mut members: Vec<(Item, bool)>) -> Option<(Item, bool)> {
    members.sort_by(|(a, _), (b, _)| a.path.cmp(&b.path));
    members.dedup_by(|(later, _), (kept, _)| later.path == kept.path);
    let size_bytes = members
        .iter()
        .fold(0u64, |sum, (item, _)| sum.saturating_add(item.size_bytes));
    let complete = members.iter().all(|(_, complete)| *complete);
    let mut argv: Vec<String> = ["rm", "-rf", "--one-file-system", "--"]
        .map(String::from)
        .to_vec();
    argv.extend(
        members
            .iter()
            .map(|(item, _)| item.path.to_string_lossy().into_owned()),
    );
    let (first, _) = members.into_iter().next()?;
    let item = Item {
        path: root,
        category: first.category,
        safety: first.safety,
        clean: CleanMethod::ToolCommand { argv },
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: first.project,
        detector: first.detector,
        label: first.label,
        recurrence_tip: None,
        note: None,
        owner: first.owner,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    };
    Some((item, complete))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at, HOME};
    use crate::domain::{DirEvidence, HostContext, ProjectContext};

    fn dir(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    fn in_repo(root: &str) -> ProjectContext {
        ProjectContext {
            repo_root: Some(PathBuf::from(root)),
            ..ProjectContext::default()
        }
    }

    /// Whether the detector matches a `__pycache__` at `path` inside
    /// `project`, with no parent.
    fn matches_in(path: &str, project: &ProjectContext) -> bool {
        let (dir, host) = (dir(path), HostContext::default());
        DETECTOR.matches(&Candidate {
            dir: &dir,
            parent: None,
            grandparent: None,
            project,
            home: Path::new(HOME),
            host: &host,
        })
    }

    /// A `python-pycache` Item at `path` in the repository at `root`, as the
    /// detector makes it.
    fn pyc(path: &str, root: &str, size_bytes: u64, complete: bool) -> (Item, bool) {
        let mut item = item_at(&DETECTOR, &dir(path), &HostContext::default(), size_bytes);
        item.project = ProjectGroup::of(&in_repo(root));
        (item, complete)
    }

    /// An Item of another detector at `path`, in the repository at `root`.
    fn other(path: &str, root: &str) -> (Item, bool) {
        let mut item = item_at(
            &super::super::node_modules::DETECTOR,
            &dir(path),
            &HostContext::default(),
            7,
        );
        item.project = ProjectGroup::of(&in_repo(root));
        (item, true)
    }

    fn argv(item: &Item) -> &[String] {
        match &item.clean {
            CleanMethod::ToolCommand { argv } => argv,
            other => panic!("not a ToolCommand: {other:?}"),
        }
    }

    const PROJ: &str = "/home/ana/proj";

    #[test]
    fn claims_a_pycache_only_inside_a_repository() {
        let path = "/home/ana/proj/pkg/__pycache__";
        assert!(matches_in(path, &in_repo(PROJ)));
        assert!(!matches_at(&DETECTOR, path));
        assert!(!matches_in(path, &ProjectContext::default()));
        let checkout = ProjectContext {
            under_agent_checkout: true,
            ..ProjectContext::default()
        };
        assert!(!matches_in(path, &checkout));
        assert!(matches_in(
            "/srv/code/app/__pycache__",
            &in_repo("/srv/code/app")
        ));
    }

    #[test]
    fn refuses_one_under_installed_packages_even_inside_a_repo() {
        for path in [
            "/home/ana/proj/.venv/lib/python3.12/site-packages/pkg/__pycache__",
            "/home/ana/proj/vendor/dist-packages/pkg/__pycache__",
            "/home/ana/proj/node_modules/node-gyp/gyp/pylib/__pycache__",
            "/usr/lib/python3/dist-packages/pkg/__pycache__",
        ] {
            assert!(!matches_in(path, &in_repo(PROJ)), "{path}");
            assert!(!matches_in(path, &in_repo("/usr")), "{path}");
        }
    }

    #[test]
    fn a_repo_spanning_a_home_dot_directory_does_not_open_it_up() {
        for (path, repo) in [
            (
                "/home/ana/.local/lib/python3.12/site-x/pkg/__pycache__",
                HOME,
            ),
            ("/home/ana/.local/lib/pkg/__pycache__", "/home/ana/.local"),
            ("/home/ana/.config/tool/__pycache__", "/home"),
            (
                "/home/ana/.local/share/nvim/lazy/plugin/rplugin/__pycache__",
                "/home/ana/.local/share/nvim/lazy/plugin",
            ),
        ] {
            assert!(!matches_in(path, &in_repo(repo)), "{path} in {repo}");
        }
        // A repository rooted strictly below the dot-directory is a project.
        let path = "/home/ana/.config/qtile/__pycache__";
        assert!(matches_in(path, &in_repo("/home/ana/.config/qtile")));
        // A dotfiles repo at home still claims outside its dot-directories.
        assert!(matches_in("/home/ana/bin/__pycache__", &in_repo(HOME)));
    }

    #[test]
    fn refuses_a_dir_not_named_exactly_pycache() {
        for path in ["/home/ana/proj/pycache", "/home/ana/proj/__PYCACHE__"] {
            assert!(!matches_in(path, &in_repo(PROJ)), "{path}");
        }
    }

    #[test]
    fn item_is_a_regenerating_build_artifact() {
        let (item, _) = pyc("/home/ana/proj/__pycache__", PROJ, 10, true);
        assert_eq!(item.detector, "python-pycache");
        assert_eq!(item.category, Category::BuildArtifacts);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!item.orphaned);
    }

    #[test]
    fn aggregate_folds_each_repository_into_one_item_at_its_root() {
        let items = vec![
            pyc("/home/ana/proj/b/__pycache__", PROJ, 30, true),
            pyc("/home/ana/other/__pycache__", "/home/ana/other", 5, true),
            pyc("/home/ana/proj/a/__pycache__", PROJ, 20, true),
            pyc("/home/ana/proj/__pycache__", PROJ, 10, true),
        ];
        let out = aggregate(items);
        assert_eq!(out.len(), 2);
        let (other, proj) = (&out[0].0, &out[1].0);
        assert_eq!(other.path, PathBuf::from("/home/ana/other"));
        assert_eq!(proj.path, PathBuf::from(PROJ));
        assert_eq!(proj.size_bytes, 60);
        assert_eq!(
            argv(proj),
            [
                "rm",
                "-rf",
                "--one-file-system",
                "--",
                "/home/ana/proj/__pycache__",
                "/home/ana/proj/a/__pycache__",
                "/home/ana/proj/b/__pycache__",
            ]
        );
        assert_eq!(proj.detector, "python-pycache");
        assert_eq!(proj.label, DETECTOR.label);
        assert_eq!(proj.category, Category::BuildArtifacts);
        assert_eq!(proj.safety, Safety::Regenerates);
        assert_eq!(proj.staleness, Staleness::Unknown);
        assert_eq!(proj.project, ProjectGroup::of(&in_repo(PROJ)));
        assert!(!proj.orphaned);
        assert_eq!(
            (proj.note, proj.recurrence_tip.as_ref(), proj.unavailable),
            (None, None, None)
        );
        assert_eq!(proj.toolchain, None);
    }

    #[test]
    fn aggregate_passes_other_items_through_unchanged_and_in_order() {
        let first = other("/home/ana/proj/node_modules", PROJ);
        let second = other("/home/ana/web/node_modules", "/home/ana/web");
        let mut loose = pyc("/home/ana/proj/__pycache__", PROJ, 3, false);
        loose.0.project = None;
        let items = vec![
            first.clone(),
            pyc("/home/ana/proj/__pycache__", PROJ, 1, true),
            loose.clone(),
            second.clone(),
        ];
        let out = aggregate(items);
        assert_eq!(out[..3], [first, loose, second]);
        assert_eq!(out.len(), 4);
        assert_eq!(out[3].0.path, PathBuf::from(PROJ));
    }

    #[test]
    fn aggregate_sums_with_saturating_add() {
        let out = aggregate(vec![
            pyc("/home/ana/proj/a/__pycache__", PROJ, u64::MAX, true),
            pyc("/home/ana/proj/b/__pycache__", PROJ, u64::MAX, true),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0.size_bytes, u64::MAX);
    }

    #[test]
    fn aggregate_is_size_complete_only_if_every_member_is() {
        let fold = |a, b| {
            aggregate(vec![
                pyc("/home/ana/proj/a/__pycache__", PROJ, 1, a),
                pyc("/home/ana/proj/b/__pycache__", PROJ, 1, b),
            ])[0]
                .1
        };
        assert!(fold(true, true));
        assert!(!fold(true, false));
        assert!(!fold(false, true));
    }

    #[test]
    fn aggregate_sorts_and_dedups_the_paths() {
        let out = aggregate(vec![
            pyc("/home/ana/proj/z/__pycache__", PROJ, 1, true),
            pyc("/home/ana/proj/a/__pycache__", PROJ, 1, true),
            pyc("/home/ana/proj/z/__pycache__", PROJ, 1, true),
        ]);
        assert_eq!(
            argv(&out[0].0)[4..],
            [
                "/home/ana/proj/a/__pycache__",
                "/home/ana/proj/z/__pycache__"
            ]
        );
        assert_eq!(out[0].0.size_bytes, 2);
    }

    #[test]
    fn aggregate_counts_a_duplicated_member_once_for_completeness() {
        let out = aggregate(vec![
            pyc("/home/ana/proj/a/__pycache__", PROJ, 1, true),
            pyc("/home/ana/proj/a/__pycache__", PROJ, 1, false),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0.size_bytes, 1);
        assert!(out[0].1);
    }

    // A non-UTF-8 member needs a non-UTF-8 PathBuf, which only `std::os` or
    // `unsafe` can build; neither is allowed in this crate. src-tauri's scan
    // tests cover it.

    #[test]
    fn aggregate_of_nothing_is_nothing() {
        assert!(aggregate(Vec::new()).is_empty());
    }
}
