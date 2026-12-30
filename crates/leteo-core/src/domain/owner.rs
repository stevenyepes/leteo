use std::path::{Path, PathBuf};

use super::{Item, ProjectContext, Settings, Staleness};

const SECS_PER_DAY: u64 = 86_400;

/// Who a Build artifacts Item belongs to, for grouping (D22, D23).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    /// What kind of checkout or build the Item belongs to.
    pub kind: OwnerKind,
    /// The path Items are grouped under: the PKGBUILD dir for a Build leftover,
    /// else the main repository of a worktree, else the repository root.
    pub group: Option<PathBuf>,
    /// Set when the Item lies in a linked git worktree.
    pub worktree: Option<WorktreeActivity>,
}

/// The kind of [`Owner`] an Item has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OwnerKind {
    /// A plain git repository.
    Repo,
    /// A linked git worktree.
    Worktree,
    /// A checkout under an agent checkout root.
    AgentCheckout,
    /// Build output below the `src/` of a PKGBUILD directory.
    BuildLeftover,
}

/// What the Scan knows about a linked worktree's recent use.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeActivity {
    /// Copied from [`ProjectContext::gitdir_missing`].
    pub gitdir_missing: bool,
    /// Copied from [`ProjectContext::last_commit_at`].
    pub last_commit_at: Option<i64>,
}

impl Owner {
    /// The owner of the Item at `path` in `project`, or `None` when the project
    /// tells nothing (no repo, not under an agent root, no PKGBUILD ancestor).
    pub fn of(project: &ProjectContext, path: &Path) -> Option<Owner> {
        let in_worktree = project.worktree_of.is_some() || project.gitdir_missing;
        let build_leftover = project.pkgbuild_dir.as_deref().filter(|dir| {
            let src = dir.join("src");
            path.starts_with(&src) && path != src
        });

        let kind = if build_leftover.is_some() {
            OwnerKind::BuildLeftover
        } else if project.under_agent_checkout {
            OwnerKind::AgentCheckout
        } else if in_worktree {
            OwnerKind::Worktree
        } else if project.repo_root.is_some() {
            OwnerKind::Repo
        } else {
            return None;
        };

        let group = match build_leftover {
            Some(dir) => Some(dir.to_path_buf()),
            None => project
                .worktree_of
                .clone()
                .or_else(|| project.repo_root.clone()),
        };

        let worktree = in_worktree.then_some(WorktreeActivity {
            gitdir_missing: project.gitdir_missing,
            last_commit_at: project.last_commit_at,
        });

        Some(Owner {
            kind,
            group,
            worktree,
        })
    }
}

/// Whether `item` lies in a stale linked worktree (D23), as of `now`, in Unix
/// seconds.
///
/// A worktree whose gitdir is missing is always stale. Otherwise its last use
/// is the later of its last commit and the Item's own
/// [`staleness`](Item::staleness) time, and it is stale when that is strictly
/// more than [`stale_after_days`](Settings::stale_after_days) old. When
/// neither is known it is not stale, as [`Staleness::Unknown`] never is (D16).
/// An Item outside a linked worktree is never stale here.
///
/// This only labels the Item; it does not change [`preselected`](super::preselected).
pub fn stale_worktree(item: &Item, now: i64, settings: &Settings) -> bool {
    let Some(activity) = item.owner.as_ref().and_then(|o| o.worktree.as_ref()) else {
        return false;
    };
    if activity.gitdir_missing {
        return true;
    }
    let built_at = match item.staleness {
        Staleness::EvidenceMtime { at, .. } | Staleness::Explicit { at } => Some(at),
        Staleness::Unknown => None,
    };
    let Some(last) = activity.last_commit_at.max(built_at) else {
        return false;
    };
    let threshold = u64::from(settings.stale_after_days) * SECS_PER_DAY;
    Staleness::Explicit { at: last }
        .age_secs(now)
        .is_some_and(|age| age > threshold)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Category, CleanMethod, Safety};

    fn path(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    fn activity(gitdir_missing: bool, last_commit_at: Option<i64>) -> WorktreeActivity {
        WorktreeActivity {
            gitdir_missing,
            last_commit_at,
        }
    }

    #[test]
    fn a_pkgbuild_src_leftover_beats_an_agent_checkout() {
        let project = ProjectContext {
            repo_root: Some(path("/a/pkg")),
            under_agent_checkout: true,
            pkgbuild_dir: Some(path("/a/pkg")),
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/a/pkg/src/build")).unwrap();
        assert_eq!(owner.kind, OwnerKind::BuildLeftover);
        assert_eq!(owner.group, Some(path("/a/pkg")));
        assert_eq!(owner.worktree, None);
    }

    #[test]
    fn an_agent_checkout_beats_a_worktree() {
        let project = ProjectContext {
            repo_root: Some(path("/a/wt")),
            worktree_of: Some(path("/r")),
            under_agent_checkout: true,
            last_commit_at: Some(7),
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/a/wt/target")).unwrap();
        assert_eq!(owner.kind, OwnerKind::AgentCheckout);
        assert_eq!(owner.group, Some(path("/r")));
    }

    #[test]
    fn a_worktree_beats_a_repo() {
        let project = ProjectContext {
            repo_root: Some(path("/wt")),
            worktree_of: Some(path("/r")),
            last_commit_at: Some(9),
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/wt/target")).unwrap();
        assert_eq!(owner.kind, OwnerKind::Worktree);
        assert_eq!(owner.group, Some(path("/r")));
        assert_eq!(owner.worktree, Some(activity(false, Some(9))));
    }

    #[test]
    fn a_plain_repo_groups_under_its_root_without_activity() {
        let project = ProjectContext {
            repo_root: Some(path("/r")),
            last_commit_at: Some(3),
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/r/target")).unwrap();
        assert_eq!(
            owner,
            Owner {
                kind: OwnerKind::Repo,
                group: Some(path("/r")),
                worktree: None,
            }
        );
    }

    #[test]
    fn a_path_at_pkgbuild_src_itself_is_not_a_leftover() {
        let project = ProjectContext {
            repo_root: Some(path("/pkg")),
            pkgbuild_dir: Some(path("/pkg")),
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/pkg/src")).unwrap();
        assert_eq!(owner.kind, OwnerKind::Repo);
        assert_eq!(owner.group, Some(path("/pkg")));
    }

    #[test]
    fn a_path_beside_the_pkgbuild_is_not_a_leftover() {
        let project = ProjectContext {
            pkgbuild_dir: Some(path("/pkg")),
            ..ProjectContext::default()
        };
        assert_eq!(Owner::of(&project, Path::new("/pkg/pkg")), None);
        assert_eq!(Owner::of(&project, Path::new("/pkg/srcdir/x")), None);
    }

    #[test]
    fn an_empty_context_gives_none() {
        assert_eq!(
            Owner::of(&ProjectContext::default(), Path::new("/x/target")),
            None
        );
    }

    #[test]
    fn a_missing_gitdir_without_worktree_of_groups_under_repo_root() {
        let project = ProjectContext {
            repo_root: Some(path("/wt")),
            gitdir_missing: true,
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/wt/target")).unwrap();
        assert_eq!(owner.kind, OwnerKind::Worktree);
        assert_eq!(owner.group, Some(path("/wt")));
        assert_eq!(owner.worktree, Some(activity(true, None)));
    }

    #[test]
    fn an_agent_checkout_that_is_a_worktree_still_carries_activity() {
        let project = ProjectContext {
            repo_root: Some(path("/a/wt")),
            worktree_of: Some(path("/r")),
            under_agent_checkout: true,
            last_commit_at: Some(5),
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/a/wt/target")).unwrap();
        assert_eq!(owner.kind, OwnerKind::AgentCheckout);
        assert_eq!(owner.worktree, Some(activity(false, Some(5))));
    }

    #[test]
    fn an_agent_checkout_outside_any_repo_has_no_group() {
        let project = ProjectContext {
            under_agent_checkout: true,
            ..ProjectContext::default()
        };
        let owner = Owner::of(&project, Path::new("/a/x/target")).unwrap();
        assert_eq!(owner.kind, OwnerKind::AgentCheckout);
        assert_eq!(owner.group, None);
        assert_eq!(owner.worktree, None);
    }

    #[test]
    fn serialises_with_camel_case_fields_and_kebab_case_kind() {
        let owner = Owner {
            kind: OwnerKind::AgentCheckout,
            group: Some(path("/r")),
            worktree: Some(activity(false, Some(5))),
        };
        assert_eq!(
            serde_json::to_string(&owner).unwrap(),
            r#"{"kind":"agent-checkout","group":"/r","worktree":{"gitdirMissing":false,"lastCommitAt":5}}"#
        );
    }

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn build_item(owner: Option<Owner>, staleness: Staleness) -> Item {
        let path = path("/wt/target");
        Item {
            path: path.clone(),
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            clean: CleanMethod::RemoveTree { path },
            size_bytes: 1024,
            staleness,
            orphaned: false,
            project: None,
            detector: "test",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        }
    }

    fn worktree_owner(gitdir_missing: bool, last_commit_at: Option<i64>) -> Option<Owner> {
        Some(Owner {
            kind: OwnerKind::Worktree,
            group: Some(path("/r")),
            worktree: Some(activity(gitdir_missing, last_commit_at)),
        })
    }

    fn days_ago(days: i64) -> i64 {
        NOW - days * DAY
    }

    fn built_days_ago(days: i64) -> Staleness {
        Staleness::EvidenceMtime {
            file: "target".into(),
            at: days_ago(days),
        }
    }

    fn stale(item: &Item) -> bool {
        stale_worktree(item, NOW, &Settings::default())
    }

    #[test]
    fn a_worktree_whose_gitdir_is_missing_is_stale() {
        let item = build_item(worktree_owner(true, Some(days_ago(1))), built_days_ago(1));
        assert!(stale(&item));
    }

    #[test]
    fn a_commit_3_days_old_and_a_build_1_day_old_is_not_stale() {
        let item = build_item(worktree_owner(false, Some(days_ago(3))), built_days_ago(1));
        assert!(!stale(&item));
    }

    #[test]
    fn a_commit_and_a_build_both_20_days_old_is_stale() {
        let item = build_item(
            worktree_owner(false, Some(days_ago(20))),
            built_days_ago(20),
        );
        assert!(stale(&item));
    }

    #[test]
    fn a_recent_commit_keeps_an_old_build_fresh() {
        let item = build_item(worktree_owner(false, Some(days_ago(3))), built_days_ago(20));
        assert!(!stale(&item));
    }

    #[test]
    fn an_unknown_commit_and_a_build_20_days_old_is_stale() {
        let item = build_item(worktree_owner(false, None), built_days_ago(20));
        assert!(stale(&item));
    }

    #[test]
    fn an_unknown_commit_and_unknown_staleness_is_not_stale() {
        let item = build_item(worktree_owner(false, None), Staleness::Unknown);
        assert!(!stale(&item));
    }

    #[test]
    fn exactly_14_days_is_not_stale() {
        let item = build_item(
            worktree_owner(false, Some(days_ago(14))),
            Staleness::Explicit { at: days_ago(14) },
        );
        assert!(!stale(&item));
    }

    #[test]
    fn a_plain_repo_is_never_a_stale_worktree() {
        let owner = Some(Owner {
            kind: OwnerKind::Repo,
            group: Some(path("/r")),
            worktree: None,
        });
        assert!(!stale(&build_item(owner, built_days_ago(100))));
        assert!(!stale(&build_item(None, built_days_ago(100))));
    }

    #[test]
    fn the_threshold_is_read_from_settings() {
        let item = build_item(worktree_owner(false, Some(days_ago(3))), Staleness::Unknown);
        assert!(!stale(&item));
        let settings = Settings {
            stale_after_days: 2,
            ..Settings::default()
        };
        assert!(stale_worktree(&item, NOW, &settings));
    }

    #[test]
    fn a_commit_ahead_of_now_counts_as_zero_age() {
        let item = build_item(worktree_owner(false, Some(NOW + DAY)), Staleness::Unknown);
        assert!(!stale(&item));
    }
}
