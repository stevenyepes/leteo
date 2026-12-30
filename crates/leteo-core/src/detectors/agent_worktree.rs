//! Git worktrees that coding agents made: a pass over the linked worktrees the
//! walk reached, not a registry detector (D315).
//!
//! A registry detector claims a directory whole, which would hide the
//! `target/` and `node_modules` inside a worktree, Items that regenerate and
//! may be pre-selected. So the walk still descends into a worktree, and this
//! pass lists the worktree itself beside them: one amber Item, sized whole,
//! removed by `git worktree remove`, never forced.
//!
//! Git refuses to remove a worktree with changes, but deletes ignored files
//! and commits only a detached HEAD holds without a word. This pass lists the
//! first ([`AgentWorktree::ignored`]) and refuses the second.

use std::path::{Component, Path};

use crate::adapters::git::{ListedWorktree, Status};
use crate::domain::{
    is_unsafe_display_char, AgentWorktree, Category, CleanMethod, Item, Owner, ProjectContext,
    ProjectGroup, Safety, Staleness,
};

/// The pass's id.
pub const ID: &str = "agent-worktree";
/// The pass's label.
pub const LABEL: &str = "Agent worktree";
/// The rail screen its Items are listed under.
pub const CATEGORY: Category = Category::BuildArtifacts;

/// Shown on every Item, since its size overlaps other Items'.
const NOTE: &str = "Removes the whole checkout, with the build output listed on its own.";

/// Why a worktree cannot be removed.
pub const NO_GIT: &str = "Install git to remove this worktree.";
/// See [`NO_GIT`].
pub const UNREADABLE: &str = "Git could not read this worktree, so what it holds is unknown.";
/// See [`NO_GIT`].
pub const NOT_LISTED: &str = "Its repository no longer lists this worktree.";
/// See [`NO_GIT`].
pub const LOCKED: &str = "This worktree is locked in git.";
/// See [`NO_GIT`].
pub const HOLDS_ANOTHER: &str = "Another worktree is inside this one.";
/// See [`NO_GIT`].
pub const DIRTY: &str = "It has uncommitted changes or untracked files.";
/// See [`NO_GIT`].
pub const UNREFERENCED: &str = "It has commits that no branch or tag holds.";

/// The names of folders that hold only what a build, test or install writes.
const BUILD_OUTPUT: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".ruff_cache",
    ".mypy_cache",
    ".import_linter_cache",
    ".tox",
    ".nox",
    ".next",
    ".nuxt",
    ".turbo",
    ".svelte-kit",
    ".parcel-cache",
    ".gradle",
    ".expo",
    ".cache",
    "coverage",
];

/// Whether the directory at `path`, in `project`, is the root of a linked
/// worktree an agent made: under `~/.codex/worktrees`, under a
/// `.claude/worktrees` folder, or under one of the user's agent checkout
/// roots. A worktree made anywhere else is the user's own and never listed.
///
/// Neither is one whose path, or whose main repository's, cannot be shown
/// exactly.
pub fn is_agent_worktree(path: &Path, project: &ProjectContext, home: &Path) -> bool {
    let Some(main) = &project.worktree_of else {
        return false;
    };
    project.repo_root.as_deref() == Some(path)
        && displayable(path)
        && displayable(main)
        && (project.under_agent_checkout
            || under(path, &home.join(".codex/worktrees"))
            || in_claude_worktrees(path))
}

fn under(path: &Path, dir: &Path) -> bool {
    path != dir && path.starts_with(dir)
}

/// Whether a `.claude/worktrees` folder is above `path`.
fn in_claude_worktrees(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .any(|dir| dir.ends_with(".claude/worktrees"))
}

fn displayable(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
        && path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
}

/// What git says about one worktree, for [`judge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// Its status, ignored files included.
    pub status: Status,
    /// Every worktree of its repository.
    pub worktrees: Vec<ListedWorktree>,
    /// How many commits of its HEAD no remote-tracking branch holds.
    pub unpushed: u64,
    /// Whether a branch or a tag holds its HEAD, so its removal loses no
    /// commit.
    pub head_kept: bool,
}

/// What to show of the worktree at `path`, a worktree of `main`, and why it
/// cannot be removed, if it cannot. `resolved` is `path` with its symlinks
/// resolved, as git may list it. `None` for `facts` when git could not read
/// it, which blocks it.
pub fn judge(
    path: &Path,
    resolved: &Path,
    main: &Path,
    facts: Option<&Facts>,
) -> (AgentWorktree, Option<&'static str>) {
    let Some(facts) = facts else {
        let unknown = AgentWorktree {
            main: main.to_path_buf(),
            branch: None,
            unpushed: None,
            ignored: Vec::new(),
        };
        return (unknown, Some(UNREADABLE));
    };
    let shown = AgentWorktree {
        main: main.to_path_buf(),
        branch: facts.status.branch.as_deref().map(shown_text),
        unpushed: Some(facts.unpushed),
        ignored: unknown_ignored(&facts.status.ignored),
    };
    let here = |p: &Path| p == path || p == resolved;
    // The first listed is the main worktree, which git never removes.
    let listed = facts.worktrees.iter().skip(1).find(|w| here(&w.path));
    let blocked = match listed {
        None => Some(NOT_LISTED),
        Some(w) if w.locked => Some(LOCKED),
        Some(_)
            if facts
                .worktrees
                .iter()
                .any(|w| under(&w.path, path) || under(&w.path, resolved)) =>
        {
            Some(HOLDS_ANOTHER)
        }
        Some(_) if facts.status.dirty => Some(DIRTY),
        Some(_) if !facts.head_kept => Some(UNREFERENCED),
        Some(_) => None,
    };
    (shown, blocked)
}

/// Why the worktree the user reviewed as `reviewed` must not be removed now
/// that [`judge`] gives `now` and `blocked`, if it must not: it is blocked,
/// or it holds an ignored file the user was not shown.
pub fn changed_since_review(
    reviewed: &AgentWorktree,
    now: &AgentWorktree,
    blocked: Option<&'static str>,
) -> Option<String> {
    if let Some(reason) = blocked {
        return Some(reason.to_owned());
    }
    now.ignored
        .iter()
        .find(|path| !reviewed.ignored.contains(path))
        .map(|path| format!("It now holds an ignored file you were not shown: {path}"))
}

/// The ignored entries that are not known build output, sorted.
fn unknown_ignored(ignored: &[String]) -> Vec<String> {
    let mut unknown: Vec<String> = ignored
        .iter()
        .filter(|entry| !is_build_output(entry))
        .map(|entry| shown_text(entry))
        .collect();
    unknown.sort();
    unknown
}

/// Whether an ignored entry is a folder of [`BUILD_OUTPUT`], or a
/// `node_modules` that is a symlink, which git lists as a file: removing the
/// link leaves what it points at.
fn is_build_output(entry: &str) -> bool {
    let folder = entry.strip_suffix('/');
    let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    match folder {
        Some(path) => BUILD_OUTPUT.contains(&name(path).as_str()),
        None => name(entry) == "node_modules",
    }
}

/// `text` with each character that would show differently replaced.
fn shown_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_unsafe_display_char(c) {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

/// The Item for the worktree at `path` in `project`, from what [`judge`]
/// gave.
pub fn item(
    path: &Path,
    project: &ProjectContext,
    worktree: AgentWorktree,
    blocked: Option<&'static str>,
    size_bytes: u64,
) -> Item {
    let argv = ["git", "-C"]
        .map(str::to_owned)
        .into_iter()
        .chain([worktree.main.to_string_lossy().into_owned()])
        .chain(["worktree", "remove", "--"].map(str::to_owned))
        .chain([path.to_string_lossy().into_owned()])
        .collect();
    Item {
        path: path.to_path_buf(),
        category: CATEGORY,
        safety: Safety::YourCall,
        clean: CleanMethod::ToolCommand { argv },
        size_bytes,
        staleness: project
            .last_commit_at
            .map_or(Staleness::Unknown, |at| Staleness::Explicit { at }),
        orphaned: false,
        project: ProjectGroup::of(project),
        detector: ID,
        label: LABEL,
        recurrence_tip: None,
        note: Some(NOTE),
        owner: Owner::of(project, path),
        unavailable: blocked,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: Some(worktree),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ItemId, MoveRequest, Plan, PlanError, ScanResult};
    use std::path::PathBuf;

    const HOME: &str = "/home/ana";
    const MAIN: &str = "/home/ana/app";
    const PATH: &str = "/home/ana/app/.claude/worktrees/fix";

    fn project(path: &str) -> ProjectContext {
        ProjectContext {
            repo_root: Some(PathBuf::from(path)),
            worktree_of: Some(PathBuf::from(MAIN)),
            last_commit_at: Some(9),
            ..ProjectContext::default()
        }
    }

    fn facts() -> Facts {
        let listed = |path: &str| ListedWorktree {
            path: PathBuf::from(path),
            locked: false,
        };
        Facts {
            status: Status {
                head: Some("abc".into()),
                branch: Some("fix".into()),
                dirty: false,
                ignored: Vec::new(),
            },
            worktrees: vec![listed(MAIN), listed(PATH)],
            unpushed: 0,
            head_kept: true,
        }
    }

    fn judged(facts: &Facts) -> (AgentWorktree, Option<&'static str>) {
        judge(
            Path::new(PATH),
            Path::new(PATH),
            Path::new(MAIN),
            Some(facts),
        )
    }

    fn removable(size: u64) -> Item {
        let (worktree, blocked) = judged(&facts());
        item(Path::new(PATH), &project(PATH), worktree, blocked, size)
    }

    #[test]
    fn only_linked_worktrees_under_an_agent_folder_are_listed() {
        let is =
            |path: &str, p: &ProjectContext| is_agent_worktree(Path::new(path), p, Path::new(HOME));
        for path in [
            PATH,
            "/home/ana/app/.claude/worktrees/feat/x",
            "/home/ana/.codex/worktrees/1a2b/app",
            "/home/ana/.codex/worktrees/app",
        ] {
            assert!(is(path, &project(path)), "{path}");
        }
        for path in [
            "/home/ana/app-hotfix",
            "/home/ana/.codex/worktrees",
            "/srv/.codex/worktrees/app",
            "/home/ana/app/.claude/other/fix",
        ] {
            assert!(!is(path, &project(path)), "{path}");
        }
        // A folder inside the worktree, a main repository, and a configured root.
        assert!(!is(&format!("{PATH}/src"), &project(PATH)));
        let main = ProjectContext {
            worktree_of: None,
            ..project(PATH)
        };
        assert!(!is(PATH, &main));
        let configured = ProjectContext {
            under_agent_checkout: true,
            ..project("/srv/agents/a")
        };
        assert!(is("/srv/agents/a", &configured));
    }

    #[test]
    fn a_clean_worktree_is_an_amber_item_removed_without_force() {
        let item = removable(7);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(item.unavailable, None);
        assert_eq!(item.staleness, Staleness::Explicit { at: 9 });
        assert_eq!(
            item.clean.display(),
            format!("git -C {MAIN} worktree remove -- {PATH}")
        );
    }

    #[test]
    fn anything_git_would_refuse_or_lose_blocks_it() {
        let blocked = |change: fn(&mut Facts)| {
            let mut f = facts();
            change(&mut f);
            judged(&f).1
        };
        assert_eq!(blocked(|_| {}), None);
        assert_eq!(blocked(|f| f.status.dirty = true), Some(DIRTY));
        assert_eq!(blocked(|f| f.head_kept = false), Some(UNREFERENCED));
        assert_eq!(blocked(|f| f.worktrees[1].locked = true), Some(LOCKED));
        assert_eq!(blocked(|f| f.worktrees.truncate(1)), Some(NOT_LISTED));
        assert_eq!(
            blocked(|f| f.worktrees[0].path = PathBuf::from(PATH)),
            None,
            "listed twice, but still as a linked worktree"
        );
        assert_eq!(
            blocked(|f| f.worktrees.push(ListedWorktree {
                path: PathBuf::from(PATH).join("nested"),
                locked: false,
            })),
            Some(HOLDS_ANOTHER)
        );
        let (_, unread) = judge(Path::new(PATH), Path::new(PATH), Path::new(MAIN), None);
        assert_eq!(unread, Some(UNREADABLE));
    }

    #[test]
    fn ignored_files_are_shown_unless_they_are_build_output() {
        let mut f = facts();
        f.status.ignored = [
            "target/",
            "web/node_modules/",
            "node_modules",
            "apps/app/.env.local",
            "signing_keys.json",
            "secrets/",
            // A file with a build folder's name is not one.
            "target",
            "a\u{202e}b",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            judged(&f).0.ignored,
            [
                "apps/app/.env.local",
                "a\u{fffd}b",
                "secrets/",
                "signing_keys.json",
                "target"
            ]
        );
    }

    #[test]
    fn an_ignored_file_that_appeared_since_the_review_blocks_the_removal() {
        let reviewed = judged(&facts()).0;
        assert_eq!(changed_since_review(&reviewed, &reviewed, None), None);
        let now = AgentWorktree {
            ignored: vec![".env".into()],
            ..reviewed.clone()
        };
        let reason = changed_since_review(&reviewed, &now, None).unwrap();
        assert!(reason.ends_with(": .env"), "{reason}");
        assert_eq!(changed_since_review(&now, &reviewed, None), None);
        assert_eq!(
            changed_since_review(&reviewed, &reviewed, Some(DIRTY)).as_deref(),
            Some(DIRTY)
        );
    }

    fn plan(
        items: Vec<Item>,
        selected: &[usize],
        moves: &[MoveRequest],
    ) -> Result<Plan, PlanError> {
        let paths: Vec<PathBuf> = selected.iter().map(|&n| items[n].path.clone()).collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let ids: Vec<ItemId> = scan.ids_of(&paths).unwrap();
        Plan::from_selection(&scan, &ids, moves)
    }

    fn inside(detector: &'static str, name: &str) -> Item {
        let path = PathBuf::from(PATH).join(name);
        Item {
            clean: CleanMethod::RemoveTree { path: path.clone() },
            path,
            detector,
            agent_worktree: None,
            ..removable(3)
        }
    }

    #[test]
    fn a_plan_removes_the_worktree_and_refuses_what_overlaps_it() {
        let alone = plan(vec![removable(7)], &[0], &[]).unwrap();
        assert_eq!(alone.steps()[0].removed_operands(), [PathBuf::from(PATH)]);

        let both = vec![removable(7), inside("cargo-target", "target")];
        assert!(matches!(
            plan(both, &[0, 1], &[]),
            Err(PlanError::OverlappingRemoval { .. })
        ));

        let items = vec![removable(7), inside("large-file", "disk.img")];
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items.clone());
        let moved = scan.ids_of(&[items[1].path.clone()]).unwrap()[0];
        let request = MoveRequest {
            item: moved,
            target_dir: PathBuf::from("/mnt/big"),
        };
        assert!(matches!(
            plan(items, &[0], &[request]),
            Err(PlanError::OverlappingRemoval { .. })
        ));
    }

    #[test]
    fn a_plan_refuses_any_other_git_command() {
        for args in [
            vec!["-C", MAIN, "worktree", "remove", "--force", PATH],
            vec!["-C", MAIN, "worktree", "remove", "-f", "--", PATH],
            vec!["-C", MAIN, "worktree", "remove", PATH],
            vec!["-C", MAIN, "worktree", "prune", "--", PATH],
            vec!["-C", "app", "worktree", "remove", "--", PATH],
            vec!["-C", MAIN, "worktree", "remove", "--", "fix"],
            vec!["-C", MAIN, "worktree", "remove", "--", MAIN],
            vec!["-C", MAIN, "clean", "-fdx"],
            vec!["clean", "-fdx"],
        ] {
            let mut bad = removable(1);
            bad.clean = CleanMethod::ToolCommand {
                argv: std::iter::once("git")
                    .chain(args.iter().copied())
                    .map(String::from)
                    .collect(),
            };
            assert!(
                matches!(
                    plan(vec![bad], &[0], &[]),
                    Err(PlanError::UnlistedProgram { .. })
                ),
                "{args:?}"
            );
        }
        // The listed command, for another path than the Item shown.
        let mut other = removable(1);
        other.path = PathBuf::from("/home/ana/app/.claude/worktrees/other");
        assert!(matches!(
            plan(vec![other], &[0], &[]),
            Err(PlanError::ItemOutsideStep { .. })
        ));
    }
}
