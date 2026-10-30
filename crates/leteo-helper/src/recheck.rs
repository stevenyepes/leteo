//! The root-side re-check of an op, run step 5. What the app saw when it built
//! the op may no longer hold, and an op sent by anyone else was never checked.
//!
//! `remove-orphans` may name only packages that `pacman -Qdtq` lists now.
//! `snapper-delete` must name an existing snapper config, and may not touch
//! snapshot 0, the snapshot mounted as `/` or the snapshot that is the btrfs
//! default subvolume. Those two are refused in every config, not only in the
//! one whose subvolume is `/` (OQ4), and the config file is never read. A
//! snapshot is compared by its snapper number, never by its btrfs subvolume
//! ID.
//!
//! Every lookup goes through [`System`]. One that fails, or prints output that
//! does not parse, refuses the op: the re-check fails closed. The other seven
//! ops need no lookup.

use leteo_core::adapters::pacman;
use leteo_core::adapters::snapshots::{self, SnapshotOutputError};
use leteo_core::domain::PrivilegedOp;

use crate::system::{ProbeError, System};
use crate::{Protected, Refusal};

/// Re-checks `op` against the live system, as root, before any of its
/// commands is built.
///
/// - **`remove-orphans`:** every package must be an orphan, as
///   `pacman -Qdtq` lists them now. With no orphan, every package is refused.
/// - **`snapper-delete`,** in this order:
///   1. snapshot 0 is refused, before any lookup;
///   2. the config must exist;
///   3. the snapshot mounted as `/`, from `findmnt -no FSROOT /`, is refused;
///   4. the default subvolume's snapshot, from
///      `btrfs subvolume get-default /`, is refused.
/// - **Every other op** passes with no lookup.
///
/// # Errors
///
/// [`Refusal::NotAnOrphan`], [`Refusal::UnknownConfig`] or
/// [`Refusal::ProtectedSnapshot`], each naming the first package, config or
/// snapshot refused. [`Refusal::Probe`] when a lookup fails or its output does
/// not parse.
pub fn recheck(op: &PrivilegedOp, system: &dyn System) -> Result<(), Refusal> {
    match op {
        PrivilegedOp::RemoveOrphans { packages } => only_orphans(packages, system),
        PrivilegedOp::SnapperDelete { config, ids } => unprotected(config, ids, system),
        PrivilegedOp::PaccacheTrim { .. }
        | PrivilegedOp::JournalVacuum { .. }
        | PrivilegedOp::FlatpakUninstallUnused
        | PrivilegedOp::CoredumpClean
        | PrivilegedOp::DockerPrune { .. }
        | PrivilegedOp::SnapshotList
        | PrivilegedOp::QgroupShow => Ok(()),
    }
}

/// Refuses the first of `packages` that `pacman -Qdtq` does not list.
fn only_orphans(packages: &[String], system: &dyn System) -> Result<(), Refusal> {
    let orphans = pacman::orphans(&system.orphans().map_err(Refusal::Probe)?);
    match packages.iter().find(|package| !orphans.contains(*package)) {
        Some(package) => Err(Refusal::NotAnOrphan(package.clone())),
        None => Ok(()),
    }
}

/// Refuses a protected snapshot among `ids`, or a `config` that does not exist,
/// in the order [`recheck`] gives.
fn unprotected(config: &str, ids: &[u32], system: &dyn System) -> Result<(), Refusal> {
    refuse_any(ids, &[0], Protected::Zero)?;
    if !system
        .snapper_config_exists(config)
        .map_err(Refusal::Probe)?
    {
        return Err(Refusal::UnknownConfig(config.to_string()));
    }
    let fsroot = system.root_fsroot().map_err(Refusal::Probe)?;
    let running = snapshots::running_snapshots(&fsroot).map_err(|e| unparseable("findmnt", &e))?;
    refuse_any(ids, &running, Protected::Running)?;
    let get_default = system.default_subvolume().map_err(Refusal::Probe)?;
    let default =
        snapshots::default_snapshot(&get_default).map_err(|e| unparseable("btrfs", &e))?;
    refuse_any(ids, default.as_slice(), Protected::Default)
}

/// Refuses the first of `ids` that is in `protected`, because of `why`.
fn refuse_any(ids: &[u32], protected: &[u32], why: Protected) -> Result<(), Refusal> {
    match ids.iter().find(|id| protected.contains(id)) {
        Some(&id) => Err(Refusal::ProtectedSnapshot { id, why }),
        None => Ok(()),
    }
}

/// The refusal for output of `tool` that does not parse.
fn unparseable(tool: &str, e: &SnapshotOutputError) -> Refusal {
    Refusal::Probe(ProbeError::Unparseable(format!("{tool}: {e}")))
}

#[cfg(test)]
mod tests {
    use std::io;

    use leteo_core::domain::{OpError, MIN_JOURNAL_SIZE_BYTES};
    use serde_json::{json, Value};

    use super::*;
    use crate::exit::Exit;
    use crate::test_support::{audit_location, run_with, FakeRunner, FakeSystem, Ran};

    /// The probe calls of a `snapper-delete` re-check that gets to its end.
    const SNAPPER_PROBES: [&str; 3] = ["snapper_config_exists", "root_fsroot", "default_subvolume"];

    /// `snapper-delete` built as a value, so it skips `validate()`.
    fn snapper_delete(config: &str, ids: &[u32]) -> PrivilegedOp {
        PrivilegedOp::SnapperDelete {
            config: config.to_string(),
            ids: ids.to_vec(),
        }
    }

    fn remove_orphans(packages: &[&str]) -> PrivilegedOp {
        PrivilegedOp::RemoveOrphans {
            packages: packages.iter().map(|p| p.to_string()).collect(),
        }
    }

    /// A safe system booted from snapshot 42.
    fn running_42() -> FakeSystem {
        let mut system = FakeSystem::safe();
        system.fsroot = Ok("/@/.snapshots/42/snapshot\n");
        system
    }

    /// A safe system whose default subvolume is snapshot 7, btrfs ID 270.
    fn default_7() -> FakeSystem {
        let mut system = FakeSystem::safe();
        system.default_subvolume =
            Ok("ID 270 gen 1234 top level 258 path @/.snapshots/7/snapshot\n");
        system
    }

    /// A system whose every lookup fails.
    fn failing() -> FakeSystem {
        let denied = io::ErrorKind::PermissionDenied;
        let mut system = FakeSystem::safe();
        system.orphans = Err(denied);
        system.fsroot = Err(denied);
        system.default_subvolume = Err(denied);
        system.configs = Err(denied);
        system
    }

    #[test]
    fn snapshot_zero_is_refused_before_any_probe() {
        for system in [FakeSystem::safe(), failing()] {
            for ids in [&[5, 0][..], &[0], &[0, 5]] {
                let refusal = recheck(&snapper_delete("root", ids), &system).unwrap_err();
                assert!(
                    matches!(
                        refusal,
                        Refusal::ProtectedSnapshot {
                            id: 0,
                            why: Protected::Zero
                        }
                    ),
                    "{ids:?}: {refusal:?}"
                );
                assert_eq!(refusal.exit(), Exit::Rejected, "{ids:?}");
            }
            assert_eq!(system.calls(), Vec::<&str>::new());
        }
    }

    #[test]
    fn the_running_snapshot_is_refused_wherever_it_is_in_the_list() {
        for ids in [&[41, 42][..], &[3, 42, 9], &[42]] {
            let refusal = recheck(&snapper_delete("root", ids), &running_42()).unwrap_err();
            assert!(
                matches!(
                    refusal,
                    Refusal::ProtectedSnapshot {
                        id: 42,
                        why: Protected::Running
                    }
                ),
                "{ids:?}: {refusal:?}"
            );
            assert_eq!(refusal.exit(), Exit::Rejected, "{ids:?}");
        }
    }

    #[test]
    fn the_default_subvolume_snapshot_is_refused_by_its_snapper_number() {
        let refusal = recheck(&snapper_delete("root", &[7]), &default_7()).unwrap_err();
        assert!(
            matches!(
                refusal,
                Refusal::ProtectedSnapshot {
                    id: 7,
                    why: Protected::Default
                }
            ),
            "{refusal:?}"
        );
        assert_eq!(refusal.exit(), Exit::Rejected);
    }

    #[test]
    fn the_default_subvolume_s_btrfs_id_is_not_its_snapshot() {
        let system = default_7();
        let result = recheck(&snapper_delete("root", &[270]), &system);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(system.calls(), SNAPPER_PROBES);
    }

    #[test]
    fn an_unknown_config_is_refused_before_the_snapshot_probes() {
        let system = running_42();
        let refusal = recheck(&snapper_delete("nope", &[12]), &system).unwrap_err();
        assert!(
            matches!(&refusal, Refusal::UnknownConfig(config) if config == "nope"),
            "{refusal:?}"
        );
        assert_eq!(refusal.exit(), Exit::Rejected);
        assert_eq!(system.calls(), ["snapper_config_exists"]);
    }

    #[test]
    fn a_failed_probe_refuses_as_probe_failed() {
        let denied = io::ErrorKind::PermissionDenied;
        let mut orphans = FakeSystem::safe();
        orphans.orphans = Err(denied);
        let mut configs = FakeSystem::safe();
        configs.configs = Err(denied);
        let mut fsroot = FakeSystem::safe();
        fsroot.fsroot = Err(denied);
        let mut default_subvolume = FakeSystem::safe();
        default_subvolume.default_subvolume = Err(denied);
        let cases = [
            (orphans, remove_orphans(&["libfoo"])),
            (configs, snapper_delete("root", &[12])),
            (fsroot, snapper_delete("root", &[12])),
            (default_subvolume, snapper_delete("root", &[12])),
        ];
        for (system, op) in cases {
            let refusal = recheck(&op, &system).unwrap_err();
            assert!(
                matches!(refusal, Refusal::Probe(ProbeError::Spawn { .. })),
                "{op:?}: {refusal:?}"
            );
            assert_eq!(refusal.exit(), Exit::ProbeFailed, "{op:?}");
        }
    }

    #[test]
    fn unparseable_probe_output_refuses_as_probe_failed() {
        let mut empty_fsroot = FakeSystem::safe();
        empty_fsroot.fsroot = Ok("\n");
        let mut empty_default = FakeSystem::safe();
        empty_default.default_subvolume = Ok("");
        let mut not_btrfs = FakeSystem::safe();
        not_btrfs.default_subvolume = Ok("ERROR: not a btrfs filesystem: /\n");
        let cases = [
            (empty_fsroot, "findmnt: the output is empty"),
            (empty_default, "btrfs: the output is empty"),
            (
                not_btrfs,
                r#"btrfs: unrecognised output "ERROR: not a btrfs filesystem: /""#,
            ),
        ];
        for (system, expected) in cases {
            let refusal = recheck(&snapper_delete("root", &[12]), &system).unwrap_err();
            assert!(
                matches!(&refusal, Refusal::Probe(ProbeError::Unparseable(message)) if message == expected),
                "{expected:?}: {refusal:?}"
            );
            assert_eq!(refusal.exit(), Exit::ProbeFailed, "{expected:?}");
        }
    }

    #[test]
    fn a_non_root_config_gets_the_same_protection() {
        let cases = [
            (FakeSystem::safe(), 0, Protected::Zero),
            (running_42(), 42, Protected::Running),
            (default_7(), 7, Protected::Default),
        ];
        for (system, protected, expected) in cases {
            let refusal = recheck(&snapper_delete("home", &[12, protected]), &system).unwrap_err();
            assert!(
                matches!(
                    refusal,
                    Refusal::ProtectedSnapshot { id, why } if id == protected && why == expected
                ),
                "{protected}: {refusal:?}"
            );
            assert_eq!(refusal.exit(), Exit::Rejected, "{protected}");
        }
    }

    #[test]
    fn unprotected_snapshots_pass_on_a_safe_system() {
        for config in ["root", "home"] {
            let system = FakeSystem::safe();
            let result = recheck(&snapper_delete(config, &[12, 13]), &system);
            assert!(result.is_ok(), "{config}: {result:?}");
            assert_eq!(system.calls(), SNAPPER_PROBES, "{config}");
        }
    }

    #[test]
    fn a_package_that_is_not_an_orphan_is_refused() {
        let mut system = FakeSystem::safe();
        system.orphans = Ok("libfoo\npython-bar\n");
        let refusal = recheck(&remove_orphans(&["libfoo", "firefox"]), &system).unwrap_err();
        assert!(
            matches!(&refusal, Refusal::NotAnOrphan(package) if package == "firefox"),
            "{refusal:?}"
        );
        assert_eq!(refusal.exit(), Exit::Rejected);
        assert_eq!(system.calls(), ["orphans"]);
    }

    #[test]
    fn with_no_orphan_every_package_is_refused() {
        let system = FakeSystem::safe();
        let refusal = recheck(&remove_orphans(&["libfoo"]), &system).unwrap_err();
        assert!(
            matches!(&refusal, Refusal::NotAnOrphan(package) if package == "libfoo"),
            "{refusal:?}"
        );
        assert_eq!(refusal.exit(), Exit::Rejected);
    }

    #[test]
    fn orphans_pass() {
        let mut system = FakeSystem::safe();
        system.orphans = Ok("libfoo\npython-bar\n");
        for packages in [&["libfoo", "python-bar"][..], &["python-bar"]] {
            let result = recheck(&remove_orphans(packages), &system);
            assert!(result.is_ok(), "{packages:?}: {result:?}");
        }
    }

    #[test]
    fn the_other_ops_make_no_lookup() {
        let ops = [
            PrivilegedOp::PaccacheTrim {
                keep: 3,
                keep_uninstalled: 0,
            },
            PrivilegedOp::JournalVacuum {
                max_size_bytes: MIN_JOURNAL_SIZE_BYTES,
            },
            PrivilegedOp::FlatpakUninstallUnused,
            PrivilegedOp::CoredumpClean,
            PrivilegedOp::DockerPrune { all: true },
            PrivilegedOp::SnapshotList,
            PrivilegedOp::QgroupShow,
        ];
        // Every lookup would fail, so an op that made one would be refused.
        let system = failing();
        for op in ops {
            let result = recheck(&op, &system);
            assert!(result.is_ok(), "{op:?}: {result:?}");
        }
        assert_eq!(system.calls(), Vec::<&str>::new());
    }

    // The re-check through `run`, as root asked by uid 1000 (AC3).

    /// Runs the helper with no arguments over `json` as stdin, on `system`,
    /// with a runner that runs nothing and a new fixture audit directory.
    fn run_json(json: &str, system: &FakeSystem) -> Ran {
        let (_, audit) = audit_location();
        run_with(json, system, FakeRunner::default(), &audit)
    }

    /// Runs `op` as the app sends it: as `leteo-core` serialises it.
    fn run_op(op: &PrivilegedOp, system: &FakeSystem) -> Ran {
        run_json(&serde_json::to_string(op).unwrap(), system)
    }

    /// Asserts that `ran` ended as `expected` before any command was built:
    /// nothing ran, and one audit line was appended, a refusal with no argv.
    /// Returns the line's reason, which stderr also gives.
    fn refused(ran: &Ran, expected: Exit) -> String {
        assert_eq!(ran.exit, expected, "{}", ran.stderr);
        assert_eq!(ran.argvs, Vec::<Vec<String>>::new());
        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert_eq!(line["result"], "refused", "{line}");
        assert_eq!(line["argv"], Value::Null, "{line}");
        assert_eq!(line["statuses"], json!([]), "{line}");
        assert_eq!(line["exit"], expected.code(), "{line}");
        let reason = line["reason"].as_str().unwrap().to_owned();
        assert_eq!(ran.stderr, format!("leteo-helper: {reason}\n"));
        reason
    }

    /// Asserts that a run of `op` on `system` was refused by the re-check as
    /// `expected`, with its exit and reason, and that the audit line names the
    /// op.
    fn assert_recheck_refuses(op: &PrivilegedOp, system: &FakeSystem, expected: &Refusal) {
        let ran = run_op(op, system);
        assert_eq!(
            refused(&ran, expected.exit()),
            expected.to_string(),
            "{op:?}"
        );
        assert_eq!(ran.lines()[0]["op"], json!(op)["op"], "{op:?}");
    }

    /// Asserts that a run of `op` on `system` passed the re-check and ran
    /// exactly `op.commands()`, audited as `ok`.
    fn assert_runs(op: &PrivilegedOp, system: &FakeSystem) {
        let ran = run_op(op, system);
        assert_eq!(ran.exit, Exit::Ok, "{op:?}: {}", ran.stderr);
        assert_eq!(ran.argvs, op.commands(), "{op:?}");
        let lines = ran.lines();
        assert_eq!(lines.len(), 1, "{op:?}: {lines:?}");
        assert_eq!(lines[0]["result"], "ok", "{op:?}");
        assert_eq!(lines[0]["argv"], json!(op.commands()), "{op:?}");
    }

    #[test]
    fn snapper_delete_rejects_snapshot_id_zero() {
        // Built as a value, the op skips `validate()`: the re-check refuses it.
        let system = FakeSystem::safe();
        let refusal = recheck(&snapper_delete("root", &[5, 0]), &system).unwrap_err();
        assert_eq!(refusal.exit(), Exit::Rejected, "{refusal:?}");
        assert_eq!(system.calls(), Vec::<&str>::new());

        // Sent on stdin, `validate()` refuses it first.
        let system = FakeSystem::safe();
        let ran = run_json(
            r#"{"op":"snapper-delete","config":"root","ids":[0]}"#,
            &system,
        );
        let expected = Refusal::Invalid(OpError::SnapshotIdZero.to_string());
        assert_eq!(refused(&ran, Exit::BadInput), expected.to_string());
        assert_eq!(ran.lines()[0]["op"], Value::Null);
        assert_eq!(system.calls(), Vec::<&str>::new());
    }

    #[test]
    fn snapper_delete_rejects_the_running_snapshot() {
        let expected = Refusal::ProtectedSnapshot {
            id: 42,
            why: Protected::Running,
        };
        assert_recheck_refuses(&snapper_delete("root", &[41, 42]), &running_42(), &expected);
    }

    #[test]
    fn snapper_delete_rejects_the_default_subvolume_snapshot() {
        let expected = Refusal::ProtectedSnapshot {
            id: 7,
            why: Protected::Default,
        };
        assert_recheck_refuses(&snapper_delete("root", &[7]), &default_7(), &expected);
        // 270 is the default subvolume's btrfs ID, not its snapper number.
        assert_runs(&snapper_delete("root", &[270]), &default_7());
    }

    #[test]
    fn snapper_delete_rejects_an_unknown_config() {
        let mut system = FakeSystem::safe();
        system.configs = Ok(vec!["home"]);
        let expected = Refusal::UnknownConfig("root".to_owned());
        assert_recheck_refuses(&snapper_delete("root", &[12]), &system, &expected);
        assert_eq!(system.calls(), ["snapper_config_exists"]);
    }

    #[test]
    fn snapper_delete_fails_closed_when_a_probe_fails() {
        let denied = io::ErrorKind::PermissionDenied;
        let spawn = |tool| {
            Refusal::Probe(ProbeError::Spawn {
                tool,
                source: denied.into(),
            })
        };
        let unparseable = |message: &str| Refusal::Probe(ProbeError::Unparseable(message.into()));

        let mut configs = FakeSystem::safe();
        configs.configs = Err(denied);
        let mut fsroot = FakeSystem::safe();
        fsroot.fsroot = Err(denied);
        let mut default_subvolume = FakeSystem::safe();
        default_subvolume.default_subvolume = Err(denied);
        let mut empty_fsroot = FakeSystem::safe();
        empty_fsroot.fsroot = Ok("\n");
        let mut not_btrfs = FakeSystem::safe();
        not_btrfs.default_subvolume = Ok("ERROR: not a btrfs filesystem: /\n");
        let cases = [
            (configs, spawn("the snapper config check")),
            (fsroot, spawn("findmnt")),
            (default_subvolume, spawn("btrfs")),
            (empty_fsroot, unparseable("findmnt: the output is empty")),
            (
                not_btrfs,
                unparseable(r#"btrfs: unrecognised output "ERROR: not a btrfs filesystem: /""#),
            ),
        ];
        for (system, expected) in cases {
            assert_eq!(expected.exit(), Exit::ProbeFailed, "{expected:?}");
            assert_recheck_refuses(&snapper_delete("root", &[12]), &system, &expected);
        }
    }

    #[test]
    fn snapper_delete_runs_when_no_id_is_protected() {
        let system = FakeSystem::safe();
        assert_eq!(system.fsroot, Ok("/@\n"));
        assert_eq!(system.default_subvolume, Ok("ID 5 (FS_TREE)\n"));
        assert_runs(&snapper_delete("root", &[12, 13]), &system);
        assert_eq!(system.calls(), SNAPPER_PROBES);
    }

    #[test]
    fn remove_orphans_rejects_a_package_that_is_not_an_orphan() {
        let mut system = FakeSystem::safe();
        system.orphans = Ok("libfoo\npython-bar\n");
        let expected = Refusal::NotAnOrphan("firefox".to_owned());
        assert_recheck_refuses(&remove_orphans(&["libfoo", "firefox"]), &system, &expected);
    }

    #[test]
    fn remove_orphans_rejects_every_package_when_there_are_no_orphans() {
        let system = FakeSystem::safe();
        assert_eq!(system.orphans, Ok(""));
        let expected = Refusal::NotAnOrphan("libfoo".to_owned());
        assert_recheck_refuses(&remove_orphans(&["libfoo"]), &system, &expected);
    }

    #[test]
    fn remove_orphans_runs_when_every_package_is_an_orphan() {
        let mut system = FakeSystem::safe();
        system.orphans = Ok("libfoo\npython-bar\n");
        assert_runs(&remove_orphans(&["libfoo", "python-bar"]), &system);
        assert_eq!(system.calls(), ["orphans"]);
    }
}
