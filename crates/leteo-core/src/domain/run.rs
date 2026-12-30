use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{
    protecting_entry, unsafe_remove_path, GateSkipReason, Reconciliation, StepId, UnsafePath,
};

/// The directories under home a Run never removes, holds or reaches into,
/// relative to home: the user's keys and keyrings.
pub const FLOOR_DIRS: [&str; 3] = [".ssh", ".gnupg", ".local/share/keyrings"];

/// Serialises `path` as a string, lossily when it is not UTF-8: each invalid
/// sequence becomes U+FFFD. A Run holds paths it did not choose — a process's
/// working directory — and every Run must still reach the UI and the
/// history; such a path reads back as its lossy form.
fn lossy_path<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}

/// Why a path may not be removed: one of the Plan's refusals, re-run on the
/// path the Run is about to act on, a [`FLOOR_DIRS`] entry, or a
/// user-protected path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Protected {
    /// [`unsafe_remove_path`] refuses the path.
    Unsafe {
        /// Its refusal.
        reason: UnsafePath,
    },
    /// The path is, is under or holds a floor directory.
    Floor {
        /// The floor directory, joined to home.
        #[serde(serialize_with = "lossy_path")]
        floor: PathBuf,
    },
    /// The path is, is under, or holds a user-protected path.
    User {
        /// The protected entry, as listed in the Settings.
        #[serde(serialize_with = "lossy_path")]
        protected_path: PathBuf,
    },
}

/// Why removing `path` is protected, if it is: [`unsafe_remove_path`]
/// first, then [`Protected::Floor`] when `path` equals, is under, or holds
/// one of `home` joined to each [`FLOOR_DIRS`] entry, then
/// [`Protected::User`] when it equals, is under, or holds an entry of
/// `user`, the user's protected paths (see [`protecting_entry`]). First
/// match wins.
///
/// Every check is lexical, like [`unsafe_remove_path`]: the Run's preflight
/// calls this on both the path as shown and the path with symlinks
/// resolved.
pub fn protected_reason(
    path: &Path,
    home: &Path,
    mount_points: &[PathBuf],
    user: &[PathBuf],
) -> Option<Protected> {
    if let Some(reason) = unsafe_remove_path(path, home, mount_points) {
        return Some(Protected::Unsafe { reason });
    }
    if let Some(floor) = FLOOR_DIRS
        .iter()
        .map(|dir| home.join(dir))
        .find(|floor| path.starts_with(floor) || floor.starts_with(path))
    {
        return Some(Protected::Floor { floor });
    }
    protecting_entry(path, user).map(|entry| Protected::User {
        protected_path: entry.clone(),
    })
}

/// What one Step's preflight found. [`PreflightResult::Ok`] is the only
/// result that lets the Step start.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum PreflightResult {
    /// Nothing stops the Step.
    Ok,
    /// The path is gone.
    Missing {
        /// The path.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// The path is now a symlink; the Run never follows one.
    Symlink {
        /// The path.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// The path is on another filesystem than when it was scanned.
    DeviceChanged {
        /// The path.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// Its device id at Scan time.
        recorded: u64,
        /// Its device id now.
        now: u64,
    },
    /// No device id was recorded for the path at Scan time, so it cannot be
    /// shown to be the same filesystem; the Step does not run.
    DeviceUnknown {
        /// The path.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// The path could not be read.
    Unreadable {
        /// The path.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// What went wrong.
        error: String,
    },
    /// The path, or what it resolves to, is protected.
    Protected {
        /// The path as the Step names it.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// The path with symlinks resolved.
        #[serde(serialize_with = "lossy_path")]
        resolved: PathBuf,
        /// Why it is protected.
        protected: Protected,
    },
    /// An ancestor of the path is now a symlink, so the path resolves
    /// somewhere the user was not shown; the Run never follows one.
    ResolvesElsewhere {
        /// The path as the Step names it.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// Where it resolves to now.
        #[serde(serialize_with = "lossy_path")]
        resolved: PathBuf,
    },
    /// The Step's command names no path, and the tool, asked again now, would
    /// clean another directory than the one the user was shown.
    ToolCleansElsewhere {
        /// The path as the Step names it.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// The directory the tool would clean now.
        #[serde(serialize_with = "lossy_path")]
        cleans: PathBuf,
    },
    /// The agent worktree at the path holds something its removal would lose
    /// that the user was not shown, or git would refuse it.
    WorktreeBlocked {
        /// The worktree.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// What stops it, in words for the user.
        reason: String,
    },
    /// A process is working inside the path.
    InUse {
        /// The process id.
        pid: u32,
        /// The process name.
        comm: String,
        /// Its working directory.
        #[serde(serialize_with = "lossy_path")]
        cwd: PathBuf,
    },
    /// No longer produced; kept so older Runs still read (D172).
    GateNotAvailableYet,
    /// The Step is a Gate and the helper is installed: when the Run reaches
    /// it, the user chooses Skip or Authenticate, and polkit asks (D11).
    /// A Gate's Items are checked against the user's protected paths
    /// only; the helper re-checks as root.
    GateAsksPolkit,
    /// The Step is a Gate and the helper is not installed: it can only be
    /// skipped, as [`GateSkipReason::HelperMissing`].
    GateNeedsPackage,
    /// A Move Step's source is not a regular file; only a file is moved.
    NotAFile {
        /// The source.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// A process holds a Move Step's source, or a single file the Step
    /// removes, open, so the Step does not run.
    OpenBy {
        /// The file.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// The process id.
        pid: u32,
        /// The process name.
        comm: String,
    },
    /// A Move Step's destination already exists; it is never overwritten.
    DestinationExists {
        /// The destination.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// A Move Step's target folder is gone; the Run never creates it (D265).
    DestinationParentMissing {
        /// The target folder.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// A Move Step's target folder is not a directory.
    DestinationNotDirectory {
        /// The target folder.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// A Move Step's target folder is on the source's filesystem, so moving
    /// there frees nothing.
    DestinationSameDevice {
        /// The target folder.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
    },
    /// A Move Step's target folder is on a pseudo filesystem, such as
    /// `tmpfs` or a `fuse.*` mount, that the move target picker leaves out:
    /// not a disk Volume the file would survive on (D270).
    DestinationPseudoFs {
        /// The target folder.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// The target filesystem's type, as `/proc/self/mounts` names it.
        fs_type: String,
    },
    /// A Move Step's source is larger than the target folder's filesystem
    /// can hold in one file (D266).
    DestinationTooLarge {
        /// The target folder.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// The source's size in bytes.
        needed: u64,
        /// The target filesystem's type, as `/proc/self/mounts` names it.
        fs_type: String,
    },
    /// A Move Step's source does not fit on the target folder's filesystem
    /// with the headroom left over (D266).
    NoSpace {
        /// The target folder.
        #[serde(serialize_with = "lossy_path")]
        path: PathBuf,
        /// The source's size in bytes; the move also needs the headroom on
        /// top of it (D266).
        needed: u64,
        /// The bytes available there now.
        avail: u64,
    },
}

/// Why a Step did not run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum NotRunReason {
    /// A Step it depends on, directly or transitively, did not end
    /// [`StepOutcome::Done`]; see [`blocking_dependency`].
    DependsOn {
        /// That Step.
        step: StepId,
    },
    /// The user stopped the Run before the Step started.
    Stopped,
    /// No longer produced; kept so older Runs still read (D172).
    GateNotAvailableYet,
}

/// How one Step of a Run ended.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "outcome",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum StepOutcome {
    /// The Step's command exited 0.
    Done,
    /// The Step's command ran and did not exit 0, or could not start.
    Failed {
        /// Its exit code, if it exited.
        exit_code: Option<i32>,
        /// The signal that ended it, if one did.
        signal: Option<i32>,
        /// The last lines it wrote to stderr.
        stderr_tail: Vec<String>,
    },
    /// The preflight just before the Step found a reason not to start it.
    Skipped {
        /// What the preflight found.
        preflight: PreflightResult,
    },
    /// A process is working inside the Step's path, so it was held. Not a
    /// failure: the Step can be tried again.
    InUse {
        /// The process id.
        pid: u32,
        /// The process name.
        comm: String,
        /// Its working directory.
        #[serde(serialize_with = "lossy_path")]
        cwd: PathBuf,
    },
    /// The Step never started.
    NotRun {
        /// Why.
        reason: NotRunReason,
    },
    /// The user stopped the Run while the Step was running.
    Stopped,
    /// The Step is a Gate that did not run: the user skipped it, or polkit
    /// was dismissed or refused (D11). Not a failure; see
    /// [`gate_outcome`](super::gate_outcome).
    GateSkipped {
        /// Why.
        reason: GateSkipReason,
    },
    /// A Move Step's command at `stage` did not exit 0, or could not start.
    /// The source is kept. The destination is reported, never deleted
    /// (D267): it is left for the user to inspect or remove.
    MoveFailed {
        /// The stage that failed.
        stage: MoveStage,
        /// Its exit code, if it exited.
        exit_code: Option<i32>,
        /// The signal that ended it, if one did.
        signal: Option<i32>,
        /// The last lines it wrote to stderr.
        stderr_tail: Vec<String>,
        /// The destination, which may hold a partial copy.
        #[serde(serialize_with = "lossy_path")]
        destination: PathBuf,
    },
    /// The user stopped the Run during a Move Step's `stage`. The source is
    /// kept. The destination is reported, never deleted (D267).
    MoveStopped {
        /// The stage that was running.
        stage: MoveStage,
        /// The destination, which may hold a partial copy.
        #[serde(serialize_with = "lossy_path")]
        destination: PathBuf,
    },
}

/// One stage of a Move Step, in the order they run (D264).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MoveStage {
    /// Copying the source to the destination.
    Copy,
    /// Flushing the destination to its disk.
    Sync,
    /// Comparing the destination with the source, byte for byte.
    Verify,
    /// Removing the source, once copy, sync and verify succeeded.
    Remove,
}

/// One Step's preflight result.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepPreflight {
    /// The Step.
    pub step: StepId,
    /// What its preflight found.
    pub result: PreflightResult,
}

/// How one Step of a Run ended, and what it deleted.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    /// The Step.
    pub step: StepId,
    /// How it ended.
    pub outcome: StepOutcome,
    /// The scanned size of its Items when [`StepOutcome::Done`]. An ungated
    /// removal that ended [`StepOutcome::Failed`] or [`StepOutcome::Stopped`]
    /// counts that size less what it was measured to have left, or `0` when
    /// that could not be measured (D307). Any other outcome is `0`.
    pub deleted_bytes: u64,
}

/// What one Run did: each Step's outcome and its [`Reconciliation`], the
/// space deleted against the space the Volume actually gained.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    /// One result per Plan Step, in Plan order.
    pub steps: Vec<StepResult>,
    /// Space deleted against space freed, measured around the Run.
    pub reconciliation: Reconciliation,
}

/// What a Run reports while it runs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum RunEvent {
    /// A Step started.
    StepStarted {
        /// The Step.
        step: StepId,
    },
    /// A running Step wrote a line.
    Line {
        /// The Step.
        step: StepId,
        /// Where it wrote it.
        stream: OutputStream,
        /// The line, without its newline.
        line: String,
    },
    /// Lines a Step wrote past the per-Step limit, counted but not sent.
    LinesOmitted {
        /// The Step.
        step: StepId,
        /// How many lines were not sent.
        count: u64,
    },
    /// A Step ended, or was passed over.
    StepFinished {
        /// The Step.
        step: StepId,
        /// How it ended.
        outcome: StepOutcome,
        /// What it deleted; see [`StepResult::deleted_bytes`].
        deleted_bytes: u64,
    },
    /// The Run reached a Gate whose helper is installed and waits for the
    /// user's [`GateDecision`](super::GateDecision). Root will run `launch`,
    /// which runs `commands`; one launch per gated Step (D11). A Gate whose
    /// helper is not installed never waits: it ends
    /// [`GateSkipReason::HelperMissing`](super::GateSkipReason::HelperMissing)
    /// at once (D187).
    GateWaiting {
        /// The Step.
        step: StepId,
        /// The launch argv: [`PKEXEC`](super::PKEXEC) then
        /// [`HELPER`](super::HELPER).
        launch: Vec<String>,
        /// Each argv the helper runs for the Step's op.
        commands: Vec<Vec<String>>,
        /// How long, in seconds, the Run waits for the answer before the
        /// Gate ends
        /// [`GateSkipReason::TimedOut`](super::GateSkipReason::TimedOut)
        /// with nothing launched.
        timeout_secs: u64,
    },
    /// The Run's steps are over and the Volume (btrfs) is settling: interim
    /// numbers, and when the final df reading will be taken (D275).
    Settling {
        /// The interim Reconciliation from the latest good reading;
        /// `may_still_be_settling` is true.
        reconciliation: Reconciliation,
        /// Unix seconds by which the final reading is taken (the deadline).
        settle_by: i64,
        /// The commit interval in force.
        commit_secs: u64,
        /// The commit interval plus the 10 s margin; the progress bar's
        /// maximum.
        deadline_secs: u64,
    },
}

/// Which output stream of a Step a [`RunEvent::Line`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// The Step that keeps a Step with these `depends_on` from running, if one
/// does: the first of them, in order, whose outcome in `outcomes` is not
/// [`StepOutcome::Done`]. A dependency with no outcome yet blocks too.
///
/// When that dependency was itself [`NotRunReason::DependsOn`] another
/// Step, the chain is followed to the Step that started it, so a Step
/// after `C → B → A` names `A` when `A` failed.
pub fn blocking_dependency(
    depends_on: &[StepId],
    outcomes: &BTreeMap<StepId, StepOutcome>,
) -> Option<StepId> {
    let mut blocker = depends_on
        .iter()
        .copied()
        .find(|dep| outcomes.get(dep) != Some(&StepOutcome::Done))?;
    // Each hop names another Step, so a chain longer than the map is a
    // cycle; stop there rather than loop.
    for _ in 0..outcomes.len() {
        match outcomes.get(&blocker) {
            Some(StepOutcome::NotRun {
                reason: NotRunReason::DependsOn { step },
            }) => blocker = *step,
            _ => break,
        }
    }
    Some(blocker)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/ana")
    }

    fn mounts() -> Vec<PathBuf> {
        vec![PathBuf::from("/"), PathBuf::from("/mnt/data/disk")]
    }

    fn reason(path: &str) -> Option<Protected> {
        protected_reason(Path::new(path), &home(), &mounts(), &[])
    }

    fn user_reason(path: &str, user: &[&str]) -> Option<Protected> {
        let user: Vec<PathBuf> = user.iter().map(PathBuf::from).collect();
        protected_reason(Path::new(path), &home(), &mounts(), &user)
    }

    fn user(entry: &str) -> Option<Protected> {
        Some(Protected::User {
            protected_path: PathBuf::from(entry),
        })
    }

    fn floor(dir: &str) -> Option<Protected> {
        Some(Protected::Floor {
            floor: home().join(dir),
        })
    }

    fn not_safe(reason: UnsafePath) -> Option<Protected> {
        Some(Protected::Unsafe { reason })
    }

    #[test]
    fn root_is_protected() {
        assert_eq!(reason("/"), not_safe(UnsafePath::Root));
    }

    #[test]
    fn home_is_protected() {
        assert_eq!(reason("/home/ana"), not_safe(UnsafePath::Home));
    }

    #[test]
    fn an_ancestor_of_home_is_protected() {
        assert_eq!(reason("/home"), not_safe(UnsafePath::HomeAncestor));
    }

    #[test]
    fn a_mount_root_is_protected() {
        assert_eq!(reason("/mnt/data/disk"), not_safe(UnsafePath::MountRoot));
    }

    #[test]
    fn a_path_holding_a_mount_point_is_protected() {
        assert_eq!(reason("/mnt/data"), not_safe(UnsafePath::HoldsMountPoint));
    }

    #[test]
    fn dot_ssh_itself_is_a_floor() {
        assert_eq!(reason("/home/ana/.ssh"), floor(".ssh"));
    }

    #[test]
    fn a_key_under_dot_ssh_is_a_floor() {
        assert_eq!(reason("/home/ana/.ssh/id_ed25519"), floor(".ssh"));
    }

    #[test]
    fn dot_gnupg_itself_is_a_floor() {
        assert_eq!(reason("/home/ana/.gnupg"), floor(".gnupg"));
    }

    #[test]
    fn a_path_under_dot_gnupg_is_a_floor() {
        assert_eq!(reason("/home/ana/.gnupg/x"), floor(".gnupg"));
    }

    #[test]
    fn the_keyrings_dir_itself_is_a_floor() {
        assert_eq!(
            reason("/home/ana/.local/share/keyrings"),
            floor(".local/share/keyrings")
        );
    }

    #[test]
    fn a_keyring_under_the_keyrings_dir_is_a_floor() {
        assert_eq!(
            reason("/home/ana/.local/share/keyrings/login.keyring"),
            floor(".local/share/keyrings")
        );
    }

    #[test]
    fn a_path_holding_the_keyrings_dir_is_a_floor() {
        assert_eq!(reason("/home/ana/.local"), floor(".local/share/keyrings"));
        assert_eq!(
            reason("/home/ana/.local/share"),
            floor(".local/share/keyrings")
        );
    }

    #[test]
    fn a_floor_compares_by_component_not_by_prefix() {
        assert_eq!(reason("/home/ana/.sshd"), None);
        assert_eq!(reason("/home/ana/.local/share/keyrings-old"), None);
    }

    #[test]
    fn a_cache_dir_is_not_protected() {
        assert_eq!(reason("/home/ana/.cache/foo"), None);
    }

    #[test]
    fn a_user_protected_path_itself_is_user_protected() {
        assert_eq!(
            user_reason("/home/ana/work", &["/srv/x", "/home/ana/work"]),
            user("/home/ana/work")
        );
    }

    #[test]
    fn a_path_under_a_user_protected_path_is_user_protected() {
        assert_eq!(
            user_reason("/home/ana/work/app/target", &["/home/ana/work"]),
            user("/home/ana/work")
        );
    }

    #[test]
    fn a_path_holding_a_user_protected_path_is_user_protected() {
        assert_eq!(
            user_reason("/home/ana/src", &["/home/ana/src/app/target"]),
            user("/home/ana/src/app/target")
        );
    }

    #[test]
    fn a_floor_wins_over_a_user_protected_path() {
        assert_eq!(
            user_reason("/home/ana/.ssh/id_ed25519", &["/home/ana/.ssh"]),
            floor(".ssh")
        );
    }

    #[test]
    fn an_unsafe_path_wins_over_a_user_protected_path() {
        assert_eq!(
            user_reason("/home/ana", &["/home/ana/work"]),
            not_safe(UnsafePath::Home)
        );
    }

    #[test]
    fn a_user_protected_path_compares_by_component_not_by_prefix() {
        let user: Vec<PathBuf> = vec![PathBuf::from("/home/u/work")];
        assert_eq!(
            protected_reason(
                Path::new("/home/u/workbench"),
                Path::new("/home/u"),
                &mounts(),
                &user
            ),
            None
        );
    }

    fn failed() -> StepOutcome {
        StepOutcome::Failed {
            exit_code: Some(1),
            signal: None,
            stderr_tail: vec![],
        }
    }

    fn outcomes(entries: Vec<(u32, StepOutcome)>) -> BTreeMap<StepId, StepOutcome> {
        entries
            .into_iter()
            .map(|(id, outcome)| (StepId(id), outcome))
            .collect()
    }

    #[test]
    fn a_failed_dependency_blocks() {
        let outcomes = outcomes(vec![(1, StepOutcome::Done), (2, failed())]);
        assert_eq!(
            blocking_dependency(&[StepId(1), StepId(2)], &outcomes),
            Some(StepId(2))
        );
    }

    #[test]
    fn a_dependency_blocked_by_a_failed_step_names_that_step() {
        let outcomes = outcomes(vec![
            (1, failed()),
            (
                2,
                StepOutcome::NotRun {
                    reason: NotRunReason::DependsOn { step: StepId(1) },
                },
            ),
        ]);
        assert_eq!(
            blocking_dependency(&[StepId(2)], &outcomes),
            Some(StepId(1))
        );
    }

    #[test]
    fn done_dependencies_do_not_block() {
        let outcomes = outcomes(vec![(1, StepOutcome::Done), (2, StepOutcome::Done)]);
        assert_eq!(
            blocking_dependency(&[StepId(1), StepId(2)], &outcomes),
            None
        );
        assert_eq!(blocking_dependency(&[], &outcomes), None);
    }

    #[test]
    fn a_dependency_that_was_held_skipped_or_stopped_blocks() {
        let held = StepOutcome::InUse {
            pid: 42,
            comm: "cargo".to_string(),
            cwd: PathBuf::from("/home/ana/src/app"),
        };
        let skipped = StepOutcome::Skipped {
            preflight: PreflightResult::Missing {
                path: PathBuf::from("/home/ana/src/app/target"),
            },
        };
        for outcome in [held, skipped, StepOutcome::Stopped] {
            let outcomes = outcomes(vec![(1, outcome)]);
            assert_eq!(
                blocking_dependency(&[StepId(1)], &outcomes),
                Some(StepId(1))
            );
        }
    }

    #[test]
    fn a_dependency_with_no_outcome_yet_blocks() {
        assert_eq!(
            blocking_dependency(&[StepId(3)], &BTreeMap::new()),
            Some(StepId(3))
        );
    }

    #[test]
    fn a_dependency_cycle_in_outcomes_still_ends() {
        let not_run = |step| StepOutcome::NotRun {
            reason: NotRunReason::DependsOn { step: StepId(step) },
        };
        let outcomes = outcomes(vec![(1, not_run(2)), (2, not_run(1))]);
        assert!(blocking_dependency(&[StepId(1)], &outcomes).is_some());
    }

    #[test]
    fn a_failed_outcome_serializes_with_camel_case_fields() {
        let outcome = StepOutcome::Failed {
            exit_code: Some(1),
            signal: None,
            stderr_tail: vec!["rm: cannot remove 'x'".to_string()],
        };
        assert_eq!(
            serde_json::to_value(&outcome).unwrap(),
            serde_json::json!({
                "outcome": "failed",
                "exitCode": 1,
                "signal": null,
                "stderrTail": ["rm: cannot remove 'x'"],
            })
        );
    }

    #[test]
    fn a_not_run_outcome_serializes_its_reason() {
        let outcome = StepOutcome::NotRun {
            reason: NotRunReason::DependsOn { step: StepId(1) },
        };
        assert_eq!(
            serde_json::to_value(&outcome).unwrap(),
            serde_json::json!({
                "outcome": "not-run",
                "reason": { "kind": "depends-on", "step": 1 },
            })
        );
    }

    #[test]
    fn a_run_report_nests_its_reconciliation_with_camel_case_fields() {
        let report = RunReport {
            steps: vec![StepResult {
                step: StepId(1),
                outcome: StepOutcome::Done,
                deleted_bytes: 30,
            }],
            reconciliation: Reconciliation {
                deleted_bytes: 30,
                moved_bytes: 0,
                avail_before_bytes: Some(1000),
                avail_after_bytes: Some(1030),
                used_before_bytes: Some(5000),
                used_after_bytes: Some(4970),
                gained_bytes: Some(30),
                not_yet_returned_bytes: Some(0),
                other_writes_bytes: 0,
                measured_at: 1_791_470_430,
                may_still_be_settling: true,
                may_be_compressed: true,
                gap_causes: Vec::new(),
            },
        };
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "steps": [{ "step": 1, "outcome": { "outcome": "done" }, "deletedBytes": 30 }],
                "reconciliation": {
                    "deletedBytes": 30,
                    "movedBytes": 0,
                    "availBeforeBytes": 1000,
                    "availAfterBytes": 1030,
                    "usedBeforeBytes": 5000,
                    "usedAfterBytes": 4970,
                    "gainedBytes": 30,
                    "notYetReturnedBytes": 0,
                    "otherWritesBytes": 0,
                    "measuredAt": 1_791_470_430,
                    "mayStillBeSettling": true,
                    "mayBeCompressed": true,
                    "gapCauses": [],
                },
            })
        );
    }

    #[test]
    fn a_line_event_serializes_its_stream() {
        let event = RunEvent::Line {
            step: StepId(2),
            stream: OutputStream::Stderr,
            line: "removed 'x'".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({
                "kind": "line",
                "step": 2,
                "stream": "stderr",
                "line": "removed 'x'",
            })
        );
    }

    #[test]
    fn a_lines_omitted_event_serializes_its_step_and_count() {
        let event = RunEvent::LinesOmitted {
            step: StepId(2),
            count: 99_000,
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({ "kind": "lines-omitted", "step": 2, "count": 99_000 })
        );
    }

    #[test]
    fn a_settling_event_serializes_its_deadline_with_camel_case_fields() {
        let event = RunEvent::Settling {
            reconciliation: Reconciliation {
                deleted_bytes: 30,
                moved_bytes: 0,
                avail_before_bytes: Some(1000),
                avail_after_bytes: Some(1010),
                used_before_bytes: Some(5000),
                used_after_bytes: Some(4990),
                gained_bytes: Some(10),
                not_yet_returned_bytes: Some(20),
                other_writes_bytes: 0,
                measured_at: 1_791_470_430,
                may_still_be_settling: true,
                may_be_compressed: false,
                gap_causes: Vec::new(),
            },
            settle_by: 1_791_470_470,
            commit_secs: 30,
            deadline_secs: 40,
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({
                "kind": "settling",
                "reconciliation": {
                    "deletedBytes": 30,
                    "movedBytes": 0,
                    "availBeforeBytes": 1000,
                    "availAfterBytes": 1010,
                    "usedBeforeBytes": 5000,
                    "usedAfterBytes": 4990,
                    "gainedBytes": 10,
                    "notYetReturnedBytes": 20,
                    "otherWritesBytes": 0,
                    "measuredAt": 1_791_470_430,
                    "mayStillBeSettling": true,
                    "mayBeCompressed": false,
                    "gapCauses": [],
                },
                "settleBy": 1_791_470_470,
                "commitSecs": 30,
                "deadlineSecs": 40,
            })
        );
    }

    #[test]
    fn a_gate_waiting_event_serializes_its_launch_and_commands() {
        let event = RunEvent::GateWaiting {
            step: StepId(3),
            launch: vec![
                "/usr/bin/pkexec".to_string(),
                "--disable-internal-agent".to_string(),
                "/usr/lib/leteo/leteo-helper".to_string(),
            ],
            commands: vec![vec!["/usr/bin/paccache".to_string(), "-rk2".to_string()]],
            timeout_secs: 600,
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({
                "kind": "gate-waiting",
                "step": 3,
                "launch": [
                    "/usr/bin/pkexec",
                    "--disable-internal-agent",
                    "/usr/lib/leteo/leteo-helper"
                ],
                "commands": [["/usr/bin/paccache", "-rk2"]],
                "timeoutSecs": 600,
            })
        );
    }

    #[test]
    fn the_gate_preflights_serialize_as_bare_kinds() {
        let cases = [
            (PreflightResult::GateAsksPolkit, "gate-asks-polkit"),
            (PreflightResult::GateNeedsPackage, "gate-needs-package"),
        ];
        for case in cases {
            let (result, kind) = case.clone();
            let json = serde_json::json!({ "kind": kind });
            assert_eq!(serde_json::to_value(&result).unwrap(), json, "{case:?}");
            assert_eq!(
                serde_json::from_value::<PreflightResult>(json).unwrap(),
                result,
                "{case:?}"
            );
        }
    }

    #[test]
    fn a_protected_preflight_serializes_its_reason() {
        let result = PreflightResult::Protected {
            path: PathBuf::from("/home/ana/link"),
            resolved: PathBuf::from("/home/ana"),
            protected: Protected::Unsafe {
                reason: UnsafePath::Home,
            },
        };
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            serde_json::json!({
                "kind": "protected",
                "path": "/home/ana/link",
                "resolved": "/home/ana",
                "protected": { "kind": "unsafe", "reason": "home" },
            })
        );
    }

    #[test]
    fn a_user_protected_reason_serializes_its_entry() {
        let protected = Protected::User {
            protected_path: PathBuf::from("/home/ana/work"),
        };
        assert_eq!(
            serde_json::to_value(&protected).unwrap(),
            serde_json::json!({ "kind": "user", "protectedPath": "/home/ana/work" })
        );
    }

    #[test]
    fn a_resolves_elsewhere_preflight_serializes_both_paths() {
        let result = PreflightResult::ResolvesElsewhere {
            path: PathBuf::from("/home/ana/proj/target"),
            resolved: PathBuf::from("/home/ana/other/target"),
        };
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            serde_json::json!({
                "kind": "resolves-elsewhere",
                "path": "/home/ana/proj/target",
                "resolved": "/home/ana/other/target",
            })
        );
    }

    #[test]
    fn a_tool_cleans_elsewhere_preflight_serializes_both_paths() {
        let result = PreflightResult::ToolCleansElsewhere {
            path: PathBuf::from("/home/ana/.cache/go-build"),
            cleans: PathBuf::from("/data/go-build"),
        };
        let json = serde_json::json!({
            "kind": "tool-cleans-elsewhere",
            "path": "/home/ana/.cache/go-build",
            "cleans": "/data/go-build",
        });
        assert_eq!(serde_json::to_value(&result).unwrap(), json);
        assert_eq!(
            serde_json::from_value::<PreflightResult>(json).unwrap(),
            result
        );
    }

    #[test]
    fn the_move_preflights_serialize_with_kebab_kinds_and_camel_case_fields() {
        let path = || PathBuf::from("/mnt/data/vm.qcow2");
        let cases = [
            (
                PreflightResult::NotAFile { path: path() },
                serde_json::json!({ "kind": "not-a-file", "path": "/mnt/data/vm.qcow2" }),
            ),
            (
                PreflightResult::OpenBy {
                    path: path(),
                    pid: 42,
                    comm: "qemu-system-x86".to_string(),
                },
                serde_json::json!({
                    "kind": "open-by",
                    "path": "/mnt/data/vm.qcow2",
                    "pid": 42,
                    "comm": "qemu-system-x86",
                }),
            ),
            (
                PreflightResult::DestinationExists { path: path() },
                serde_json::json!({ "kind": "destination-exists", "path": "/mnt/data/vm.qcow2" }),
            ),
            (
                PreflightResult::DestinationParentMissing { path: path() },
                serde_json::json!({
                    "kind": "destination-parent-missing",
                    "path": "/mnt/data/vm.qcow2",
                }),
            ),
            (
                PreflightResult::DestinationNotDirectory { path: path() },
                serde_json::json!({
                    "kind": "destination-not-directory",
                    "path": "/mnt/data/vm.qcow2",
                }),
            ),
            (
                PreflightResult::DestinationSameDevice { path: path() },
                serde_json::json!({
                    "kind": "destination-same-device",
                    "path": "/mnt/data/vm.qcow2",
                }),
            ),
            (
                PreflightResult::DestinationPseudoFs {
                    path: path(),
                    fs_type: "tmpfs".to_string(),
                },
                serde_json::json!({
                    "kind": "destination-pseudo-fs",
                    "path": "/mnt/data/vm.qcow2",
                    "fsType": "tmpfs",
                }),
            ),
            (
                PreflightResult::DestinationTooLarge {
                    path: path(),
                    needed: 4_294_967_296,
                    fs_type: "vfat".to_string(),
                },
                serde_json::json!({
                    "kind": "destination-too-large",
                    "path": "/mnt/data/vm.qcow2",
                    "needed": 4_294_967_296_u64,
                    "fsType": "vfat",
                }),
            ),
            (
                PreflightResult::NoSpace {
                    path: path(),
                    needed: 2_000,
                    avail: 1_000,
                },
                serde_json::json!({
                    "kind": "no-space",
                    "path": "/mnt/data/vm.qcow2",
                    "needed": 2_000,
                    "avail": 1_000,
                }),
            ),
        ];
        for (result, json) in cases {
            assert_eq!(serde_json::to_value(&result).unwrap(), json, "{result:?}");
            assert_eq!(
                serde_json::from_value::<PreflightResult>(json).unwrap(),
                result
            );
        }
    }

    #[test]
    fn a_move_failed_outcome_serializes_its_stage_and_destination() {
        let outcome = StepOutcome::MoveFailed {
            stage: MoveStage::Verify,
            exit_code: Some(1),
            signal: None,
            stderr_tail: vec!["cmp: EOF on /mnt/data/vm.qcow2".to_string()],
            destination: PathBuf::from("/mnt/data/vm.qcow2"),
        };
        let json = serde_json::json!({
            "outcome": "move-failed",
            "stage": "verify",
            "exitCode": 1,
            "signal": null,
            "stderrTail": ["cmp: EOF on /mnt/data/vm.qcow2"],
            "destination": "/mnt/data/vm.qcow2",
        });
        assert_eq!(serde_json::to_value(&outcome).unwrap(), json);
        assert_eq!(
            serde_json::from_value::<StepOutcome>(json).unwrap(),
            outcome
        );
    }

    #[test]
    fn a_move_stopped_outcome_serializes_its_stage_and_destination() {
        let outcome = StepOutcome::MoveStopped {
            stage: MoveStage::Copy,
            destination: PathBuf::from("/mnt/data/vm.qcow2"),
        };
        let json = serde_json::json!({
            "outcome": "move-stopped",
            "stage": "copy",
            "destination": "/mnt/data/vm.qcow2",
        });
        assert_eq!(serde_json::to_value(&outcome).unwrap(), json);
        assert_eq!(
            serde_json::from_value::<StepOutcome>(json).unwrap(),
            outcome
        );
    }

    #[test]
    fn the_move_stages_serialize_as_kebab_case_words() {
        let cases = [
            (MoveStage::Copy, "copy"),
            (MoveStage::Sync, "sync"),
            (MoveStage::Verify, "verify"),
            (MoveStage::Remove, "remove"),
        ];
        for (stage, word) in cases {
            assert_eq!(
                serde_json::to_value(stage).unwrap(),
                serde_json::json!(word)
            );
            assert_eq!(
                serde_json::from_value::<MoveStage>(serde_json::json!(word)).unwrap(),
                stage
            );
        }
    }

    #[test]
    fn an_older_step_result_without_move_variants_still_deserializes() {
        let json = r#"{
            "step": 4,
            "outcome": {
                "outcome": "skipped",
                "preflight": { "kind": "in-use", "pid": 7, "comm": "cargo", "cwd": "/home/ana/src" }
            },
            "deletedBytes": 0
        }"#;
        assert_eq!(
            serde_json::from_str::<StepResult>(json).unwrap(),
            StepResult {
                step: StepId(4),
                outcome: StepOutcome::Skipped {
                    preflight: PreflightResult::InUse {
                        pid: 7,
                        comm: "cargo".to_string(),
                        cwd: PathBuf::from("/home/ana/src"),
                    },
                },
                deleted_bytes: 0,
            }
        );
    }
}
