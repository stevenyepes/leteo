//! Asks git about an agent worktree: what its removal would lose, and whether
//! git would refuse it. Read-only; what the answers mean is
//! [`leteo_core::detectors::agent_worktree`]'s to decide (D315).

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use leteo_core::adapters::git;
use leteo_core::detectors::agent_worktree::{changed_since_review, judge, Facts};
use leteo_core::domain::{AgentWorktree, PreflightResult};

use super::process::{self, ToolError};

/// The git a Step runs, since `/usr/bin` is the only `PATH` it has.
pub const GIT: &str = "/usr/bin/git";

/// How long each git command may run before a removal.
const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(30);

/// Runs git in `path`, taking no lock and starting no filesystem monitor.
fn run_git(
    path: &str,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String, ToolError> {
    let mut argv = vec![
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "-C",
        path,
    ];
    argv.extend(args);
    process::run("git", GIT, &argv, timeout, cancel)
}

/// What git says about the worktree at `path`, or `None` when any answer is
/// missing or not understood.
///
/// Untracked files are asked for by flag, so a `status.showUntrackedFiles=no`
/// in the user's config, which git's own check before a removal follows,
/// cannot hide one.
///
/// # Errors
///
/// [`ToolError::Cancelled`] when `cancel` is set; no other error.
fn facts(
    path: &Path,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<Option<Facts>, ToolError> {
    let Some(path) = path.to_str() else {
        return Ok(None);
    };
    let ask = |args: &[&str]| match run_git(path, args, timeout, cancel) {
        Ok(text) => Ok(Some(text)),
        Err(e @ ToolError::Cancelled { .. }) => Err(e),
        Err(_) => Ok(None),
    };
    let status = ask(&[
        "status",
        "--porcelain=v2",
        "--branch",
        "--ignored",
        "--untracked-files=normal",
        "--ignore-submodules=none",
        "-z",
    ])?;
    let Some(status) = status.as_deref().and_then(git::status) else {
        return Ok(None);
    };
    let Some(listed) = ask(&["worktree", "list", "--porcelain", "-z"])? else {
        return Ok(None);
    };
    let (mut unpushed, mut head_kept) = (0, true);
    if let Some(head) = &status.head {
        let count = ask(&["rev-list", "--count", head, "--not", "--remotes"])?;
        let Some(count) = count.and_then(|text| text.trim().parse().ok()) else {
            return Ok(None);
        };
        unpushed = count;
        if status.branch.is_none() {
            let holders = ask(&[
                "for-each-ref",
                "--count=1",
                "--contains",
                head,
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ])?;
            let Some(holders) = holders else {
                return Ok(None);
            };
            head_kept = !holders.trim().is_empty();
        }
    }
    Ok(Some(Facts {
        worktrees: git::worktree_list(&listed),
        status,
        unpushed,
        head_kept,
    }))
}

/// What to show of the worktree at `path`, a worktree of `main`, and why it
/// cannot be removed, if it cannot; see [`judge`].
///
/// # Errors
///
/// [`ToolError::Cancelled`] when `cancel` is set; no other error.
pub fn inspect(
    path: &Path,
    main: &Path,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<(AgentWorktree, Option<&'static str>), ToolError> {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let facts = facts(path, timeout, cancel)?;
    Ok(judge(path, &resolved, main, facts.as_ref()))
}

/// Whether the worktree at `path` may still be removed as the user
/// `reviewed` it, asked of git now.
pub fn preflight(path: &Path, reviewed: &AgentWorktree) -> PreflightResult {
    let blocked = match inspect(path, &reviewed.main, PREFLIGHT_TIMEOUT, None) {
        Ok((now, blocked)) => changed_since_review(reviewed, &now, blocked),
        Err(e) => Some(e.to_string()),
    };
    match blocked {
        Some(reason) => PreflightResult::WorktreeBlocked {
            path: path.to_path_buf(),
            reason,
        },
        None => PreflightResult::Ok,
    }
}
