use std::path::{Path, PathBuf};

use super::{is_unsafe_display_char, ProjectContext};

/// Which kind of checkout an Item sits in: what the owner badges show.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ProjectGroup {
    /// Under an agent checkout root.
    AgentCheckout {
        /// The repository root, when the directory is inside one.
        repo_root: Option<PathBuf>,
    },
    /// A linked git worktree.
    Worktree {
        /// The root of the worktree itself.
        repo_root: PathBuf,
        /// The main repository it is a worktree of.
        worktree_of: PathBuf,
    },
    /// A main repository checkout.
    Repo {
        /// The root of the repository.
        repo_root: PathBuf,
    },
}

impl ProjectGroup {
    /// The group a ProjectContext puts its directories in, in this order:
    /// agent checkout, then worktree, then repository; `None` outside all three.
    ///
    /// A worktree whose main repository is not valid UTF-8, or holds a control
    /// or bidi formatting character, is grouped as a repository: the main path
    /// comes from the worktree's `.git` file, not from the walk, and it would
    /// fail to serialise or be shown raw in the owner badge.
    pub fn of(project: &ProjectContext) -> Option<Self> {
        if project.under_agent_checkout {
            return Some(Self::AgentCheckout {
                repo_root: project.repo_root.clone(),
            });
        }
        let repo_root = project.repo_root.clone()?;
        let main = project
            .worktree_of
            .as_deref()
            .filter(|main| displayable(main));
        Some(match main {
            Some(main) => Self::Worktree {
                repo_root,
                worktree_of: main.to_path_buf(),
            },
            None => Self::Repo { repo_root },
        })
    }
}

/// Whether `path` is valid UTF-8 with no character that would show differently.
fn displayable(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|p| !p.chars().any(is_unsafe_display_char))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(repo_root: Option<&str>, worktree_of: Option<&str>, agent: bool) -> ProjectContext {
        ProjectContext {
            repo_root: repo_root.map(PathBuf::from),
            worktree_of: worktree_of.map(PathBuf::from),
            under_agent_checkout: agent,
            ..ProjectContext::default()
        }
    }

    #[test]
    fn an_agent_checkout_wins_over_worktree_and_repo() {
        assert_eq!(
            ProjectGroup::of(&context(Some("/p/wt"), Some("/p/main"), true)),
            Some(ProjectGroup::AgentCheckout {
                repo_root: Some(PathBuf::from("/p/wt"))
            })
        );
        assert_eq!(
            ProjectGroup::of(&context(None, None, true)),
            Some(ProjectGroup::AgentCheckout { repo_root: None })
        );
    }

    #[test]
    fn a_linked_worktree_is_grouped_as_a_worktree() {
        assert_eq!(
            ProjectGroup::of(&context(Some("/p/wt"), Some("/p/main"), false)),
            Some(ProjectGroup::Worktree {
                repo_root: PathBuf::from("/p/wt"),
                worktree_of: PathBuf::from("/p/main"),
            })
        );
    }

    #[test]
    fn a_worktree_of_an_undisplayable_main_is_grouped_as_a_repo() {
        let mut project = context(Some("/p/wt"), None, false);
        let repo = Some(ProjectGroup::Repo {
            repo_root: PathBuf::from("/p/wt"),
        });
        // A non-UTF-8 main needs `std::os`, which this crate may not use;
        // src-tauri's scan evidence tests cover it.
        for main in [PathBuf::from("/p/m\u{202e}ain"), PathBuf::from("/p/m\nain")] {
            project.worktree_of = Some(main);
            assert_eq!(ProjectGroup::of(&project), repo, "{project:?}");
        }
    }

    #[test]
    fn a_main_checkout_is_grouped_as_a_repo() {
        assert_eq!(
            ProjectGroup::of(&context(Some("/p/main"), None, false)),
            Some(ProjectGroup::Repo {
                repo_root: PathBuf::from("/p/main")
            })
        );
    }

    #[test]
    fn outside_any_checkout_there_is_no_group() {
        assert_eq!(ProjectGroup::of(&ProjectContext::default()), None);
        // A worktree link without a repository root is not a checkout.
        assert_eq!(
            ProjectGroup::of(&context(None, Some("/p/main"), false)),
            None
        );
    }

    #[test]
    fn serialises_a_worktree_with_both_roots() {
        let group = ProjectGroup::Worktree {
            repo_root: PathBuf::from("/p/wt"),
            worktree_of: PathBuf::from("/p/main"),
        };
        assert_eq!(
            serde_json::to_string(&group).unwrap(),
            r#"{"kind":"worktree","repoRoot":"/p/wt","worktreeOf":"/p/main"}"#
        );
    }

    #[test]
    fn serialises_a_repo_with_its_root() {
        let group = ProjectGroup::Repo {
            repo_root: PathBuf::from("/p/main"),
        };
        assert_eq!(
            serde_json::to_string(&group).unwrap(),
            r#"{"kind":"repo","repoRoot":"/p/main"}"#
        );
    }

    #[test]
    fn serialises_an_agent_checkout_with_or_without_a_root() {
        let inside = ProjectGroup::AgentCheckout {
            repo_root: Some(PathBuf::from("/p/agent")),
        };
        assert_eq!(
            serde_json::to_string(&inside).unwrap(),
            r#"{"kind":"agent-checkout","repoRoot":"/p/agent"}"#
        );
        let outside = ProjectGroup::AgentCheckout { repo_root: None };
        assert_eq!(
            serde_json::to_string(&outside).unwrap(),
            r#"{"kind":"agent-checkout","repoRoot":null}"#
        );
    }
}
