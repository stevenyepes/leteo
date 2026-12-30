use super::{
    Fingerprint, Plan, Reconciliation, RunReport, StepId, StepKind, StepOutcome, StepResult, Volume,
};

/// The version of one line of the Run history; a line with any other
/// version is skipped on read.
pub const RUN_HISTORY_SCHEMA_VERSION: u32 = 1;

/// One finished Run as the history records it: one JSON line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    /// [`RUN_HISTORY_SCHEMA_VERSION`] when written.
    pub schema_version: u32,
    /// Unique per process: `{startedAt}-{pid}-{n}`.
    pub id: String,
    /// When the Run started, in Unix seconds.
    pub started_at: i64,
    /// When the Run ended, in Unix seconds: the
    /// [`Reconciliation::measured_at`] of its after reading.
    pub ended_at: i64,
    /// The Volume the Run ran on.
    pub volume: RunVolume,
    /// The [`Plan::fingerprint`] of the Plan the user reviewed.
    pub fingerprint: Fingerprint,
    /// Every Step of the Plan, in Plan order.
    pub planned_steps: Vec<PlannedStep>,
    /// One result per Plan Step, as in [`RunReport::steps`].
    pub steps: Vec<StepResult>,
    /// Space deleted against space freed, as in
    /// [`RunReport::reconciliation`].
    pub reconciliation: Reconciliation,
    /// Whether the Scan the Run was planned from reported snapper
    /// configured, which a later pin check needs. Absent from records
    /// written before History could offer that check, which read as `None`.
    #[serde(default)]
    pub snapper_configured: Option<bool>,
}

/// The Volume a Run ran on, as it was at Run time.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunVolume {
    /// Filesystem UUID; see [`Volume::uuid`].
    pub uuid: String,
    /// Filesystem type; see [`Volume::fs_type`].
    pub fs_type: String,
    /// The Volume's first mount target, if it had one; the UI shows it with `fsType`.
    pub mount_point: Option<String>,
    /// Every mount of the Volume, in findmnt order, with its btrfs
    /// subvolume: which mount owns a deleted path, for a later pin check.
    /// Absent from records written before that check, which read as `None`.
    #[serde(default)]
    pub mounts: Option<Vec<RunMount>>,
}

/// One place the Run's Volume was mounted, as it was at Run time.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMount {
    /// The mount point; see [`VolumeMount::target`](super::VolumeMount::target).
    pub target: String,
    /// Its btrfs subvolume; see
    /// [`VolumeMount::subvolume`](super::VolumeMount::subvolume).
    pub subvolume: Option<String>,
}

/// One Step of the Plan, as shown to the user before the Run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStep {
    /// The Step.
    pub step: StepId,
    /// Its title; see [`Step::title`](super::Step::title).
    pub title: String,
    /// Its exact command or path, verbatim from
    /// [`Step::display`](super::Step::display).
    pub display: String,
    /// The scanned size of its Items; see
    /// [`Step::expected_bytes`](super::Step::expected_bytes).
    pub expected_bytes: u64,
    /// True when the Step is a Gate; see
    /// [`Step::needs_root`](super::Step::needs_root).
    pub gated: bool,
    /// Where a Move Step copies its file to; `None` for any other Step.
    /// Absent from records written before Moves, which read as `None`.
    #[serde(default)]
    pub destination: Option<String>,
    /// The Step's Item paths when its result is [`StepOutcome::Done`], as
    /// [`Step::item_paths`](super::Step::item_paths) holds them, `snapper:`
    /// identifiers included; empty for any other outcome. Absent from records
    /// written before History could offer the pin check, which read as
    /// `None`.
    #[serde(default)]
    pub deleted_paths: Option<Vec<String>>,
}

impl RunRecord {
    /// The record of the Run of `plan` on `volume` that ended with `report`:
    /// every Plan Step in Plan order, each with the paths it deleted when it
    /// ended done, the report's Step results and Reconciliation unchanged,
    /// the Volume's mounts and whether its Scan had `snapper_configured`.
    pub fn new(
        id: String,
        started_at: i64,
        ended_at: i64,
        volume: &Volume,
        plan: &Plan,
        report: &RunReport,
        snapper_configured: bool,
    ) -> Self {
        let done = |id: StepId| {
            report
                .steps
                .iter()
                .any(|result| result.step == id && matches!(result.outcome, StepOutcome::Done))
        };
        Self {
            schema_version: RUN_HISTORY_SCHEMA_VERSION,
            id,
            started_at,
            ended_at,
            volume: RunVolume {
                uuid: volume.uuid.clone(),
                fs_type: volume.fs_type.clone(),
                mount_point: volume.mounts.first().map(|mount| mount.target.clone()),
                mounts: Some(
                    volume
                        .mounts
                        .iter()
                        .map(|mount| RunMount {
                            target: mount.target.clone(),
                            subvolume: mount.subvolume.clone(),
                        })
                        .collect(),
                ),
            },
            fingerprint: plan.fingerprint(),
            planned_steps: plan
                .steps()
                .iter()
                .map(|step| PlannedStep {
                    step: step.id(),
                    title: step.title().to_owned(),
                    display: step.display().to_owned(),
                    expected_bytes: step.expected_bytes(),
                    gated: step.needs_root(),
                    destination: match step.kind() {
                        StepKind::Move { destination, .. } => {
                            Some(destination.to_string_lossy().into_owned())
                        }
                        StepKind::UserCommand { .. }
                        | StepKind::UserCommands { .. }
                        | StepKind::Privileged { .. } => None,
                    },
                    deleted_paths: Some(if done(step.id()) {
                        step.item_paths()
                            .iter()
                            .map(|path| path.to_string_lossy().into_owned())
                            .collect()
                    } else {
                        Vec::new()
                    }),
                })
                .collect(),
            steps: report.steps.clone(),
            reconciliation: report.reconciliation.clone(),
            snapper_configured: Some(snapper_configured),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::domain::{
        Category, CleanMethod, GateSkipReason, Item, ItemId, MoveRequest, MoveStage, NotRunReason,
        PreflightResult, PrivilegedOp, Protected, Safety, ScanResult, Staleness, StepOutcome,
        UnsafePath, VolumeMount,
    };

    const UV_CLEAN: &[&str] = &["uv", "cache", "clean", "--cache-dir", "/home/ana/.cache/uv"];
    const COREDUMP_CLEAN: &str = "/usr/bin/find /var/lib/systemd/coredump -xdev -mindepth 1 \
                                  -maxdepth 1 -type f -name 'core.*' -delete";

    fn item(path: &str, category: Category, size: u64, clean: CleanMethod) -> Item {
        Item {
            path: PathBuf::from(path),
            category,
            safety: Safety::Regenerates,
            clean,
            size_bytes: size,
            staleness: Staleness::Unknown,
            orphaned: false,
            project: None,
            detector: "test",
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
            agent_worktree: None,
        }
    }

    /// A Plan of a user-level uv Step then a gated coredump Step.
    fn plan() -> Plan {
        let scan = ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/"), PathBuf::from("/home")],
            vec![
                item(
                    "/var/lib/systemd/coredump",
                    Category::SystemApps,
                    300,
                    CleanMethod::Privileged {
                        op: PrivilegedOp::CoredumpClean,
                    },
                ),
                item(
                    "/home/ana/.cache/uv",
                    Category::PackageCaches,
                    3072,
                    CleanMethod::ToolCommand {
                        argv: UV_CLEAN.iter().map(|a| a.to_string()).collect(),
                    },
                ),
            ],
        );
        let all: Vec<ItemId> = scan.items().map(|(id, _)| id).collect();
        Plan::from_selection(&scan, &all, &[]).unwrap()
    }

    fn volume(targets: &[&str]) -> Volume {
        Volume {
            uuid: "3f1c".into(),
            fs_type: "btrfs".into(),
            encrypted: false,
            size_bytes: 0,
            used_bytes: 0,
            avail_bytes: 0,
            mounts: targets
                .iter()
                .map(|t| VolumeMount {
                    target: (*t).into(),
                    fsroot: "/".into(),
                    subvolume: None,
                    options: vec!["rw".into()],
                })
                .collect(),
            contains_home: false,
        }
    }

    fn reconciliation() -> Reconciliation {
        Reconciliation {
            deleted_bytes: 100,
            moved_bytes: 40,
            avail_before_bytes: Some(1000),
            avail_after_bytes: Some(990),
            used_before_bytes: None,
            used_after_bytes: None,
            gained_bytes: Some(-10),
            not_yet_returned_bytes: Some(110),
            other_writes_bytes: 0,
            measured_at: 1_791_470_430,
            may_still_be_settling: true,
            may_be_compressed: true,
            gap_causes: Vec::new(),
        }
    }

    fn result(step: &StepId, outcome: StepOutcome, deleted_bytes: u64) -> StepResult {
        StepResult {
            step: *step,
            outcome,
            deleted_bytes,
        }
    }

    fn report(plan: &Plan) -> RunReport {
        let ids: Vec<StepId> = plan.steps().iter().map(|step| step.id()).collect();
        RunReport {
            steps: vec![
                result(&ids[0], StepOutcome::Done, 3072),
                result(
                    &ids[1],
                    StepOutcome::GateSkipped {
                        reason: GateSkipReason::PolkitDismissed,
                    },
                    0,
                ),
            ],
            reconciliation: reconciliation(),
        }
    }

    #[test]
    fn new_copies_the_reports_steps_and_reconciliation() {
        let plan = plan();
        let report = report(&plan);
        let record = RunRecord::new("1-2-0".into(), 1, 2, &volume(&["/"]), &plan, &report, true);
        assert_eq!(record.schema_version, RUN_HISTORY_SCHEMA_VERSION);
        assert_eq!(record.id, "1-2-0");
        assert_eq!((record.started_at, record.ended_at), (1, 2));
        assert_eq!(record.fingerprint, plan.fingerprint());
        assert_eq!(record.steps, report.steps);
        assert_eq!(record.reconciliation, report.reconciliation);
    }

    #[test]
    fn new_lists_every_planned_step_in_plan_order() {
        let plan = plan();
        let record = RunRecord::new(
            "r".into(),
            1,
            2,
            &volume(&["/"]),
            &plan,
            &report(&plan),
            true,
        );
        let ids: Vec<StepId> = plan.steps().iter().map(|step| step.id()).collect();
        assert_eq!(
            record.planned_steps,
            vec![
                PlannedStep {
                    step: ids[0],
                    title: "Test".into(),
                    display: UV_CLEAN.join(" "),
                    expected_bytes: 3072,
                    gated: false,
                    destination: None,
                    deleted_paths: Some(vec!["/home/ana/.cache/uv".into()]),
                },
                PlannedStep {
                    step: ids[1],
                    title: "Test".into(),
                    display: COREDUMP_CLEAN.into(),
                    expected_bytes: 300,
                    gated: true,
                    destination: None,
                    deleted_paths: Some(Vec::new()),
                },
            ]
        );
        assert_eq!(
            ids.iter().map(StepId::get).collect::<Vec<_>>(),
            vec![1, 2],
            "Plan order"
        );
    }

    #[test]
    fn a_move_steps_planned_step_records_its_destination() {
        let mut vm = item(
            "/home/ana/vm/win11.qcow2",
            Category::LargeFilesGames,
            4096,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/vm/win11.qcow2"),
            },
        );
        vm.detector = "vm-image";
        let scan = ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/"), PathBuf::from("/mnt/data")],
            vec![
                item(
                    "/home/ana/.cache/uv",
                    Category::PackageCaches,
                    3072,
                    CleanMethod::ToolCommand {
                        argv: UV_CLEAN.iter().map(|a| a.to_string()).collect(),
                    },
                ),
                vm,
            ],
        );
        let moves = [MoveRequest {
            item: ItemId(1),
            target_dir: PathBuf::from("/mnt/data/VMs"),
        }];
        let plan = Plan::from_selection(&scan, &[ItemId(0)], &moves).unwrap();
        let ids: Vec<StepId> = plan.steps().iter().map(|step| step.id()).collect();
        let report = RunReport {
            steps: vec![
                result(&ids[0], StepOutcome::Done, 3072),
                result(&ids[1], StepOutcome::Done, 4096),
            ],
            reconciliation: reconciliation(),
        };
        let record = RunRecord::new("r".into(), 1, 2, &volume(&["/"]), &plan, &report, true);
        let destinations: Vec<Option<&str>> = record
            .planned_steps
            .iter()
            .map(|planned| planned.destination.as_deref())
            .collect();
        assert_eq!(destinations, [None, Some("/mnt/data/VMs/win11.qcow2")]);
        assert_eq!(record.planned_steps[1].expected_bytes, 4096);
        assert!(!record.planned_steps[1].gated);

        let value = serde_json::to_value(&record).unwrap();
        assert_eq!(
            value["plannedSteps"][0]["destination"],
            serde_json::Value::Null
        );
        assert_eq!(
            value["plannedSteps"][1]["destination"],
            "/mnt/data/VMs/win11.qcow2"
        );
        let line = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<RunRecord>(&line).unwrap(), record);
    }

    #[test]
    fn new_takes_the_mount_point_from_the_first_mount() {
        let plan = plan();
        let report = report(&plan);
        let record = RunRecord::new(
            "r".into(),
            1,
            2,
            &volume(&["/home", "/"]),
            &plan,
            &report,
            true,
        );
        assert_eq!(
            record.volume,
            RunVolume {
                uuid: "3f1c".into(),
                fs_type: "btrfs".into(),
                mount_point: Some("/home".into()),
                mounts: Some(vec![
                    RunMount {
                        target: "/home".into(),
                        subvolume: None,
                    },
                    RunMount {
                        target: "/".into(),
                        subvolume: None,
                    },
                ]),
            }
        );
        let unmounted = RunRecord::new("r".into(), 1, 2, &volume(&[]), &plan, &report, true);
        assert_eq!(unmounted.volume.mount_point, None);
        assert_eq!(unmounted.volume.mounts, Some(Vec::new()));
    }

    #[test]
    fn new_records_the_mounts_subvolumes_and_snapper_configured() {
        let plan = plan();
        let report = report(&plan);
        let mut on = volume(&["/", "/home"]);
        on.mounts[0].subvolume = Some("/@".into());
        on.mounts[1].subvolume = Some("/@home".into());
        let record = RunRecord::new("r".into(), 1, 2, &on, &plan, &report, true);
        assert_eq!(
            record.volume.mounts,
            Some(vec![
                RunMount {
                    target: "/".into(),
                    subvolume: Some("/@".into()),
                },
                RunMount {
                    target: "/home".into(),
                    subvolume: Some("/@home".into()),
                },
            ])
        );
        assert_eq!(record.snapper_configured, Some(true));
        let without = RunRecord::new("r".into(), 1, 2, &on, &plan, &report, false);
        assert_eq!(without.snapper_configured, Some(false));
    }

    #[test]
    fn only_a_done_step_records_its_deleted_paths() {
        let plan = plan();
        let ids: Vec<StepId> = plan.steps().iter().map(|step| step.id()).collect();
        // The uv Step failed and the coredump Gate ran: only the Gate's path counts.
        let report = RunReport {
            steps: vec![
                result(
                    &ids[0],
                    StepOutcome::Failed {
                        exit_code: Some(1),
                        signal: None,
                        stderr_tail: vec![],
                    },
                    0,
                ),
                result(&ids[1], StepOutcome::Done, 300),
            ],
            reconciliation: reconciliation(),
        };
        let record = RunRecord::new("r".into(), 1, 2, &volume(&["/"]), &plan, &report, true);
        let deleted: Vec<Option<Vec<String>>> = record
            .planned_steps
            .iter()
            .map(|planned| planned.deleted_paths.clone())
            .collect();
        assert_eq!(
            deleted,
            [Some(vec![]), Some(vec!["/var/lib/systemd/coredump".into()])]
        );
        let value = serde_json::to_value(&record).unwrap();
        assert_eq!(
            value["plannedSteps"][1]["deletedPaths"],
            serde_json::json!(["/var/lib/systemd/coredump"])
        );
        assert_eq!(value["snapperConfigured"], true);
        assert_eq!(value["volume"]["mounts"][0]["target"], "/");
    }

    #[test]
    fn a_record_with_every_outcome_round_trips_through_json() {
        let plan = plan();
        let mut record = RunRecord::new(
            "r".into(),
            1,
            2,
            &volume(&["/"]),
            &plan,
            &report(&plan),
            true,
        );
        let step = record.planned_steps[0].step;
        record.steps = vec![
            result(&step, StepOutcome::Done, 10),
            result(
                &step,
                StepOutcome::Failed {
                    exit_code: Some(2),
                    signal: None,
                    stderr_tail: vec!["no such file".into()],
                },
                0,
            ),
            result(
                &step,
                StepOutcome::Failed {
                    exit_code: None,
                    signal: Some(9),
                    stderr_tail: vec![],
                },
                0,
            ),
            result(
                &step,
                StepOutcome::Skipped {
                    preflight: PreflightResult::Protected {
                        path: PathBuf::from("/home/ana/p/target"),
                        resolved: PathBuf::from("/home/ana"),
                        protected: Protected::Unsafe {
                            reason: UnsafePath::Home,
                        },
                    },
                },
                0,
            ),
            result(
                &step,
                StepOutcome::InUse {
                    pid: 4242,
                    comm: "cargo".into(),
                    cwd: PathBuf::from("/home/ana/p"),
                },
                0,
            ),
            result(
                &step,
                StepOutcome::NotRun {
                    reason: NotRunReason::DependsOn { step },
                },
                0,
            ),
            result(
                &step,
                StepOutcome::NotRun {
                    reason: NotRunReason::Stopped,
                },
                0,
            ),
            result(
                &step,
                StepOutcome::NotRun {
                    reason: NotRunReason::GateNotAvailableYet,
                },
                0,
            ),
            result(&step, StepOutcome::Stopped, 0),
            result(
                &step,
                StepOutcome::Skipped {
                    preflight: PreflightResult::GateNeedsPackage,
                },
                0,
            ),
            result(
                &step,
                StepOutcome::Skipped {
                    preflight: PreflightResult::NoSpace {
                        path: "/mnt/data".into(),
                        needed: 2048,
                        avail: 1024,
                    },
                },
                0,
            ),
            result(
                &step,
                StepOutcome::MoveFailed {
                    stage: MoveStage::Verify,
                    exit_code: Some(1),
                    signal: None,
                    stderr_tail: vec!["differ".into()],
                    destination: "/mnt/data/vm.qcow2".into(),
                },
                0,
            ),
            result(
                &step,
                StepOutcome::MoveStopped {
                    stage: MoveStage::Copy,
                    destination: "/mnt/data/vm.qcow2".into(),
                },
                0,
            ),
        ];
        record.steps.extend(
            [
                GateSkipReason::ByYou,
                GateSkipReason::PolkitDismissed,
                GateSkipReason::PolkitDenied,
                GateSkipReason::HelperMissing,
                GateSkipReason::TimedOut,
                GateSkipReason::Stopped,
            ]
            .map(|reason| result(&step, StepOutcome::GateSkipped { reason }, 0)),
        );
        record.reconciliation = Reconciliation {
            avail_before_bytes: None,
            avail_after_bytes: None,
            gained_bytes: None,
            not_yet_returned_bytes: None,
            ..reconciliation()
        };
        let line = serde_json::to_string(&record).unwrap();
        assert!(!line.contains('\n'), "one line: {line}");
        assert_eq!(serde_json::from_str::<RunRecord>(&line).unwrap(), record);

        let negative = RunRecord {
            reconciliation: reconciliation(),
            ..record
        };
        let line = serde_json::to_string(&negative).unwrap();
        assert!(line.contains(r#""gainedBytes":-10"#), "{line}");
        assert_eq!(serde_json::from_str::<RunRecord>(&line).unwrap(), negative);
    }

    #[test]
    fn a_v1_line_with_an_unavailable_gate_still_reads() {
        assert_eq!(RUN_HISTORY_SCHEMA_VERSION, 1);
        // As a v1 app wrote it before Gates could run.
        let line = concat!(
            r#"{"schemaVersion":1,"id":"1-2-0","startedAt":1,"endedAt":2,"#,
            r#""volume":{"uuid":"3f1c","fsType":"btrfs","mountPoint":"/"},"#,
            r#""fingerprint":"00000000000000ff","plannedSteps":["#,
            r#"{"step":1,"title":"Test","display":"rm -- /x","expectedBytes":5,"#,
            r#""gated":false}],"steps":["#,
            r#"{"step":1,"outcome":{"outcome":"not-run","#,
            r#""reason":{"kind":"gate-not-available-yet"}},"deletedBytes":0},"#,
            r#"{"step":2,"outcome":{"outcome":"skipped","#,
            r#""preflight":{"kind":"gate-not-available-yet"}},"deletedBytes":0}],"#,
            r#""reconciliation":{"deletedBytes":0,"availBeforeBytes":null,"#,
            r#""availAfterBytes":null,"gainedBytes":null,"notYetReturnedBytes":null,"#,
            r#""measuredAt":2,"mayStillBeSettling":false}}"#,
        );
        let record = serde_json::from_str::<RunRecord>(line).unwrap();
        assert_eq!(record.schema_version, RUN_HISTORY_SCHEMA_VERSION);
        // Written before D219: no `mayBeCompressed`, which reads as false.
        assert!(!record.reconciliation.may_be_compressed);
        // Written before Moves: no `movedBytes` or `destination`, which read
        // as 0 and None, under the same schema version.
        assert_eq!(record.reconciliation.moved_bytes, 0);
        assert_eq!(record.planned_steps[0].destination, None);
        assert_eq!(record.planned_steps[0].expected_bytes, 5);
        // Written before History's pin check: no `deletedPaths`, `mounts` or
        // `snapperConfigured`, which read as None, so it offers no check.
        assert_eq!(record.planned_steps[0].deleted_paths, None);
        assert_eq!(record.volume.mounts, None);
        assert_eq!(record.snapper_configured, None);
        assert_eq!(
            record.steps[0].outcome,
            StepOutcome::NotRun {
                reason: NotRunReason::GateNotAvailableYet,
            }
        );
        assert_eq!(
            record.steps[1].outcome,
            StepOutcome::Skipped {
                preflight: PreflightResult::GateNotAvailableYet,
            }
        );
    }

    #[test]
    fn a_record_serialises_to_the_camel_case_shape() {
        let plan = plan();
        let record = RunRecord::new(
            "r".into(),
            1,
            2,
            &volume(&["/"]),
            &plan,
            &report(&plan),
            true,
        );
        let value = serde_json::to_value(&record).unwrap();
        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["startedAt"], 1);
        assert_eq!(value["endedAt"], 2);
        assert_eq!(value["volume"]["fsType"], "btrfs");
        assert_eq!(value["volume"]["mountPoint"], "/");
        assert_eq!(value["fingerprint"], plan.fingerprint().to_string());
        assert_eq!(value["plannedSteps"][0]["step"], 1);
        assert_eq!(value["plannedSteps"][0]["expectedBytes"], 3072);
        assert_eq!(value["plannedSteps"][1]["gated"], true);
        assert_eq!(value["steps"][0]["outcome"]["outcome"], "done");
        assert_eq!(
            value["steps"][1]["outcome"],
            serde_json::json!({ "outcome": "gate-skipped", "reason": "polkit-dismissed" })
        );
        assert_eq!(value["reconciliation"]["notYetReturnedBytes"], 110);
    }
}
