use std::path::Path;

use super::{Plan, StepKind, StepOutcome, StepResult, Volume};

/// The Reconciliation of one Run: the space it deleted against the space the
/// Volume actually gained, measured with df around the Run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reconciliation {
    /// The scanned size of the Items in done Steps, saturating.
    pub deleted_bytes: u64,
    /// The expected bytes of the Move Steps that ended
    /// [`StepOutcome::Done`], saturating; already counted in
    /// `deleted_bytes`. The Reconciliation measures only the source Volume:
    /// a destination's mount is never read (D267). Absent from records
    /// written before Moves, which read as `0`.
    #[serde(default)]
    pub moved_bytes: u64,
    /// The Volume's available bytes before the first Step, if read.
    pub avail_before_bytes: Option<u64>,
    /// The Volume's available bytes after the last Step, if read.
    pub avail_after_bytes: Option<u64>,
    /// `avail_after − avail_before`, clamped to the `i64` range; negative when
    /// something else wrote to the Volume during the Run. Computed from the
    /// two reported readings; `None` when either is `None`.
    pub gained_bytes: Option<i64>,
    /// `max(0, deleted − gained)`, from the unclamped gained and clamped to the
    /// `u64` range. Exceeds `deleted_bytes` when gained is negative (deleted
    /// 100, gained −10 → 110). `None` when gained is `None`.
    pub not_yet_returned_bytes: Option<u64>,
    /// When the after reading was taken, in Unix seconds.
    pub measured_at: i64,
    /// True on btrfs, which returns freed space only at its next transaction
    /// commit (`commit=`); the numbers may still change.
    pub may_still_be_settling: bool,
    /// True on btrfs when a touched mount compresses what it writes
    /// (`compress` or `compress-force`): `deleted_bytes` is the uncompressed
    /// size, so part of not-yet-returned may never have been on disk (D219).
    /// Absent from records written before it, which read as `false`.
    #[serde(default)]
    pub may_be_compressed: bool,
}

/// Reconciles `deleted_bytes` against the availability readings taken before
/// and after a Run, one per touched mount point in the same order (D137).
/// A Volume is one filesystem, so every mount point reports the same space and
/// the readings are never summed: the before reading is the first `Some` in
/// `before`, the after reading the first `Some` in `after`, whatever their
/// index, and gained and not-yet come from exactly those two. They are `None`
/// only when either side has no reading. `moved_bytes`, from [`moved_bytes`],
/// is copied through and leaves the arithmetic alone.
pub fn reconcile(
    deleted_bytes: u64,
    moved_bytes: u64,
    before: &[Option<u64>],
    after: &[Option<u64>],
    measured_at: i64,
    may_still_be_settling: bool,
    may_be_compressed: bool,
) -> Reconciliation {
    let avail_before_bytes = before.iter().find_map(|reading| *reading);
    let avail_after_bytes = after.iter().find_map(|reading| *reading);
    let (gained_bytes, not_yet_returned_bytes) = match avail_before_bytes.zip(avail_after_bytes) {
        Some((before, after)) => {
            let gained = i128::from(after) - i128::from(before);
            let not_yet = (i128::from(deleted_bytes) - gained).max(0);
            let gained_clamped =
                i64::try_from(gained).unwrap_or(if gained < 0 { i64::MIN } else { i64::MAX });
            let not_yet_clamped = u64::try_from(not_yet).unwrap_or(u64::MAX);
            (Some(gained_clamped), Some(not_yet_clamped))
        }
        None => (None, None),
    };
    Reconciliation {
        deleted_bytes,
        moved_bytes,
        avail_before_bytes,
        avail_after_bytes,
        gained_bytes,
        not_yet_returned_bytes,
        measured_at,
        may_still_be_settling,
        may_be_compressed,
    }
}

/// The expected bytes of `plan`'s Move Steps whose result in `results`
/// ended [`StepOutcome::Done`], saturating. A Move that failed or was
/// stopped, at any stage, moved nothing and counts `0`, as does a Step with
/// no result.
pub fn moved_bytes(plan: &Plan, results: &[StepResult]) -> u64 {
    plan.steps()
        .iter()
        .filter(|step| matches!(step.kind(), StepKind::Move { .. }))
        .filter(|step| {
            results
                .iter()
                .any(|result| result.step == step.id() && result.outcome == StepOutcome::Done)
        })
        .fold(0u64, |sum, step| sum.saturating_add(step.expected_bytes()))
}

/// The mount targets of `volume` that own at least one of `paths`, in
/// `volume.mounts` order and without duplicates. A path is owned by the mount
/// whose target is its deepest ancestor-or-equal, compared component by
/// component; on a tie the later mount wins, as in [`super::mark_home`].
/// Paths that no mount of `volume` owns are ignored.
pub fn touched_mounts<'a>(
    volume: &Volume,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Vec<String> {
    let mut owned = vec![false; volume.mounts.len()];
    for path in paths {
        let mut best: Option<(usize, usize)> = None;
        for (index, mount) in volume.mounts.iter().enumerate() {
            let target = Path::new(&mount.target);
            if !path.starts_with(target) {
                continue;
            }
            let depth = target.components().count();
            if best.is_none_or(|(_, best_depth)| depth >= best_depth) {
                best = Some((index, depth));
            }
        }
        if let Some((index, _)) = best {
            owned[index] = true;
        }
    }
    volume
        .mounts
        .iter()
        .zip(owned)
        .filter(|&(_, owned)| owned)
        .map(|(mount, _)| mount.target.clone())
        .collect()
}

/// Whether a Run's Reconciliation on `volume` may still be settling: btrfs
/// returns freed space only at its next transaction commit (D137). The Run
/// flags this; it does not wait.
pub fn may_still_be_settling(volume: &Volume) -> bool {
    volume.fs_type == "btrfs"
}

/// Whether btrfs mount `options` compress what is written. The last
/// `compress` or `compress-force` option decides, bare or with a value
/// (`compress=zstd:3`), and a value starting `no` turns compression off, as
/// btrfs reads it. Any other option, `compression=` included, is ignored.
pub fn compresses(options: &[String]) -> bool {
    options.iter().fold(false, |on, option| {
        let (key, value) = match option.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (option.as_str(), None),
        };
        match key {
            "compress" | "compress-force" => !value.is_some_and(|v| v.starts_with("no")),
            _ => on,
        }
    })
}

/// Whether a Run's Deleted on `volume` may count bytes that were never on
/// disk: on btrfs, a mount at one of `targets` (the mount points the Run
/// read) [`compresses`], so Deleted, measured from `st_blocks`, is the
/// uncompressed size while Free space gained is what the disk got back (D219).
/// The Run flags this; it does not measure the compressed size.
pub fn may_be_compressed(volume: &Volume, targets: &[String]) -> bool {
    volume.fs_type == "btrfs"
        && volume
            .mounts
            .iter()
            .any(|mount| targets.contains(&mount.target) && compresses(&mount.options))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::domain::{
        Category, CleanMethod, GateSkipReason, Item, ItemId, MoveRequest, MoveStage, Safety,
        ScanResult, Staleness, Step, StepId, VolumeMount,
    };

    fn volume(fs_type: &str, targets: &[&str]) -> Volume {
        Volume {
            uuid: "u".into(),
            fs_type: fs_type.into(),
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

    fn touched(volume: &Volume, paths: &[&str]) -> Vec<String> {
        touched_mounts(volume, paths.iter().map(Path::new))
    }

    #[test]
    fn gained_less_than_deleted_leaves_the_rest_not_yet_returned() {
        let r = reconcile(100, 0, &[Some(1000)], &[Some(1060)], 0, false, false);
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.avail_after_bytes, Some(1060));
        assert_eq!(r.gained_bytes, Some(60));
        assert_eq!(r.not_yet_returned_bytes, Some(40));
    }

    #[test]
    fn gained_more_than_deleted_leaves_nothing_not_yet_returned() {
        let r = reconcile(100, 0, &[Some(1000)], &[Some(1250)], 0, false, false);
        assert_eq!(r.gained_bytes, Some(250));
        assert_eq!(r.not_yet_returned_bytes, Some(0));
    }

    #[test]
    fn negative_gained_makes_not_yet_returned_exceed_deleted() {
        let r = reconcile(100, 0, &[Some(1000)], &[Some(990)], 0, false, false);
        assert_eq!(r.gained_bytes, Some(-10));
        assert_eq!(r.not_yet_returned_bytes, Some(110));
    }

    #[test]
    fn a_missing_after_reading_reports_the_before_reading_and_no_gained() {
        let r = reconcile(
            100,
            0,
            &[Some(1000), Some(2000)],
            &[None, None],
            0,
            false,
            false,
        );
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.avail_after_bytes, None);
        assert_eq!(r.gained_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, None);
    }

    #[test]
    fn a_missing_before_reading_reports_the_after_reading_and_no_gained() {
        let r = reconcile(100, 0, &[None], &[Some(1060)], 0, false, false);
        assert_eq!(r.avail_before_bytes, None);
        assert_eq!(r.avail_after_bytes, Some(1060));
        assert_eq!(r.gained_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, None);
    }

    #[test]
    fn no_readings_at_all_report_nothing() {
        let r = reconcile(100, 0, &[], &[], 0, false, false);
        assert_eq!(r.avail_before_bytes, None);
        assert_eq!(r.avail_after_bytes, None);
        assert_eq!(r.gained_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, None);
    }

    #[test]
    fn readings_of_two_mounts_are_never_summed() {
        let r = reconcile(
            100,
            0,
            &[Some(1000), Some(1000)],
            &[Some(1060), Some(1060)],
            0,
            false,
            false,
        );
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.avail_after_bytes, Some(1060));
        assert_eq!(r.gained_bytes, Some(60));
        assert_eq!(r.not_yet_returned_bytes, Some(40));
    }

    #[test]
    fn readings_at_different_indices_still_give_gained() {
        let r = reconcile(
            100,
            0,
            &[Some(1000), None],
            &[None, Some(1060)],
            0,
            false,
            false,
        );
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.avail_after_bytes, Some(1060));
        assert_eq!(r.gained_bytes, Some(60));
        assert_eq!(r.not_yet_returned_bytes, Some(40));
    }

    #[test]
    fn gained_comes_from_the_first_reading_of_each_side() {
        let r = reconcile(
            100,
            0,
            &[None, Some(1000)],
            &[Some(1090), Some(1060)],
            0,
            false,
            false,
        );
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.avail_after_bytes, Some(1090));
        assert_eq!(r.gained_bytes, Some(90));
        assert_eq!(r.not_yet_returned_bytes, Some(10));
    }

    #[test]
    fn a_gain_beyond_i64_clamps_to_i64_max_without_panicking() {
        let r = reconcile(100, 0, &[Some(0)], &[Some(u64::MAX)], 0, false, false);
        assert_eq!(r.gained_bytes, Some(i64::MAX));
        assert_eq!(r.not_yet_returned_bytes, Some(0));
    }

    #[test]
    fn a_loss_beyond_i64_clamps_to_i64_min_and_not_yet_to_u64_max() {
        let r = reconcile(u64::MAX, 0, &[Some(u64::MAX)], &[Some(0)], 0, false, false);
        assert_eq!(r.gained_bytes, Some(i64::MIN));
        assert_eq!(r.not_yet_returned_bytes, Some(u64::MAX));
    }

    #[test]
    fn deleted_measured_at_and_both_flags_are_copied_through() {
        let r = reconcile(7, 0, &[None], &[None], 1_760_000_000, true, false);
        assert_eq!(r.deleted_bytes, 7);
        assert_eq!(r.measured_at, 1_760_000_000);
        assert!(r.may_still_be_settling);
        assert!(!r.may_be_compressed);
        let r = reconcile(7, 0, &[Some(1)], &[Some(2)], -1, false, true);
        assert_eq!(r.measured_at, -1);
        assert!(!r.may_still_be_settling);
        assert!(r.may_be_compressed);
    }

    #[test]
    fn the_compression_flag_leaves_the_arithmetic_alone() {
        let plain = reconcile(162, 0, &[Some(1000)], &[Some(1046)], 0, true, false);
        let compressed = reconcile(162, 0, &[Some(1000)], &[Some(1046)], 0, true, true);
        assert_eq!(compressed.gained_bytes, plain.gained_bytes);
        assert_eq!(compressed.not_yet_returned_bytes, Some(116));
    }

    #[test]
    fn the_deepest_mount_owns_a_path() {
        let v = volume("ext4", &["/", "/home"]);
        assert_eq!(touched(&v, &["/home/ana/.cache"]), ["/home"]);
    }

    #[test]
    fn a_mount_owns_a_path_equal_to_its_target() {
        let v = volume("ext4", &["/", "/home"]);
        assert_eq!(touched(&v, &["/home"]), ["/home"]);
    }

    #[test]
    fn a_path_under_home2_is_not_owned_by_a_home_mount() {
        let v = volume("ext4", &["/home"]);
        assert!(touched(&v, &["/home2/ana"]).is_empty());
        let v = volume("ext4", &["/", "/home"]);
        assert_eq!(touched(&v, &["/home2/ana"]), ["/"]);
    }

    #[test]
    fn two_paths_under_one_mount_give_one_target() {
        let v = volume("ext4", &["/", "/home"]);
        assert_eq!(touched(&v, &["/home/ana/a", "/home/ana/b"]), ["/home"]);
    }

    #[test]
    fn an_untouched_mount_is_not_returned() {
        let v = volume("ext4", &["/", "/home", "/var"]);
        assert_eq!(touched(&v, &["/var/cache/pacman/pkg"]), ["/var"]);
    }

    #[test]
    fn touched_targets_follow_the_volume_mount_order() {
        let v = volume("ext4", &["/var", "/", "/home"]);
        assert_eq!(
            touched(&v, &["/home/ana/a", "/usr/share/x", "/var/log/y"]),
            ["/var", "/", "/home"]
        );
    }

    #[test]
    fn a_path_under_no_mount_is_ignored() {
        let v = volume("ext4", &["/home"]);
        assert_eq!(touched(&v, &["/opt/x", "/home/ana"]), ["/home"]);
        assert!(touched(&v, &["relative/home"]).is_empty());
    }

    #[test]
    fn two_mounts_on_one_target_give_that_target_once() {
        let mut v = volume("ext4", &["/home", "/home"]);
        v.mounts[1].fsroot = "/other".into();
        assert_eq!(touched(&v, &["/home/ana"]), ["/home"]);
    }

    #[test]
    fn btrfs_may_still_be_settling() {
        assert!(may_still_be_settling(&volume("btrfs", &["/"])));
    }

    #[test]
    fn ext4_is_not_settling() {
        assert!(!may_still_be_settling(&volume("ext4", &["/"])));
    }

    fn options(options: &[&str]) -> Vec<String> {
        options.iter().map(|o| (*o).to_owned()).collect()
    }

    fn with_options(mut volume: Volume, index: usize, opts: &[&str]) -> Volume {
        volume.mounts[index].options = options(opts);
        volume
    }

    fn targets(targets: &[&str]) -> Vec<String> {
        options(targets)
    }

    #[test]
    fn every_btrfs_compression_option_compresses() {
        for option in [
            "compress",
            "compress=zstd",
            "compress=zstd:3",
            "compress=lzo",
            "compress=zlib:9",
            "compress-force",
            "compress-force=zstd:1",
        ] {
            assert!(
                compresses(&options(&["rw", "noatime", option, "ssd"])),
                "{option}"
            );
        }
    }

    #[test]
    fn options_without_compression_do_not_compress() {
        assert!(!compresses(&[]));
        assert!(!compresses(&options(&[
            "rw",
            "noatime",
            "ssd",
            "space_cache=v2",
            "subvol=/@home",
        ])));
        assert!(!compresses(&options(&[
            "compression=zstd",
            "compressed",
            "nocompress"
        ])));
        assert!(!compresses(&options(&["subvol=/compress=zstd"])));
    }

    #[test]
    fn a_value_starting_no_turns_compression_off() {
        assert!(!compresses(&options(&["compress=no"])));
        assert!(!compresses(&options(&["compress-force=no"])));
        assert!(!compresses(&options(&["compress=none"])));
    }

    #[test]
    fn the_last_compression_option_decides() {
        assert!(!compresses(&options(&["compress=zstd", "compress=no"])));
        assert!(compresses(&options(&[
            "compress=no",
            "compress-force=zstd"
        ])));
        assert!(compresses(&options(&["compress=zstd", "noatime"])));
    }

    #[test]
    fn a_compressed_btrfs_mount_the_run_read_may_be_compressed() {
        let v = with_options(
            volume("btrfs", &["/", "/home"]),
            1,
            &["rw", "compress=zstd:3"],
        );
        assert!(may_be_compressed(&v, &targets(&["/home"])));
        assert!(may_be_compressed(&v, &targets(&["/", "/home"])));
    }

    #[test]
    fn a_compressed_mount_the_run_did_not_read_does_not_count() {
        let v = with_options(
            volume("btrfs", &["/", "/home"]),
            1,
            &["rw", "compress=zstd:3"],
        );
        assert!(!may_be_compressed(&v, &targets(&["/"])));
        assert!(!may_be_compressed(&v, &[]));
    }

    #[test]
    fn either_mount_on_a_shared_target_may_compress() {
        let mut v = with_options(volume("btrfs", &["/home", "/home"]), 1, &["compress"]);
        v.mounts[1].fsroot = "/other".into();
        assert!(may_be_compressed(&v, &targets(&["/home"])));
    }

    #[test]
    fn only_btrfs_may_be_compressed() {
        let v = with_options(volume("ext4", &["/"]), 0, &["rw", "compress=zstd"]);
        assert!(!may_be_compressed(&v, &targets(&["/"])));
        let v = volume("btrfs", &["/"]);
        assert!(!may_be_compressed(&v, &targets(&["/"])));
    }

    #[test]
    fn a_record_without_the_compression_flag_reads_as_false() {
        let json = serde_json::json!({
            "deletedBytes": 100,
            "availBeforeBytes": 1000,
            "availAfterBytes": 990,
            "gainedBytes": -10,
            "notYetReturnedBytes": 110,
            "measuredAt": 1_760_000_000,
            "mayStillBeSettling": true,
        });
        let r: Reconciliation = serde_json::from_value(json).unwrap();
        assert!(!r.may_be_compressed);
        assert!(r.may_still_be_settling);
        // Written before Moves: no `movedBytes`, which reads as 0.
        assert_eq!(r.moved_bytes, 0);
        assert_eq!(r.deleted_bytes, 100);
    }

    fn file(path: &str, detector: &'static str, size: u64) -> Item {
        Item {
            path: PathBuf::from(path),
            category: Category::LargeFilesGames,
            safety: Safety::Regenerates,
            clean: CleanMethod::RemoveTree {
                path: PathBuf::from(path),
            },
            size_bytes: size,
            staleness: Staleness::Unknown,
            orphaned: false,
            project: None,
            detector,
            label: "Test",
            recurrence_tip: None,
            note: None,
            owner: None,
            unavailable: None,
            toolchain: None,
            snapshot: None,
            game: None,
        }
    }

    /// A Plan moving a 7000-byte, a 300-byte and a 40-byte file to
    /// `/mnt/data` (Steps 1 to 3, largest first) and removing a 5-byte file
    /// (Step 4).
    fn move_plan() -> Plan {
        let scan = ScanResult::new(
            PathBuf::from("/home/ana"),
            vec![PathBuf::from("/"), PathBuf::from("/mnt/data")],
            vec![
                file("/home/ana/old/a.iso", "large-file", 5),
                file("/home/ana/vm/b.qcow2", "vm-image", 40),
                file("/home/ana/vm/c.qcow2", "vm-image", 300),
                file("/home/ana/old/d.mkv", "large-file", 7000),
            ],
        );
        let moves: Vec<MoveRequest> = (1..4)
            .map(|n| MoveRequest {
                item: ItemId(n),
                target_dir: PathBuf::from("/mnt/data"),
            })
            .collect();
        let plan = Plan::from_selection(&scan, &[ItemId(0)], &moves).unwrap();
        let kinds: Vec<bool> = plan
            .steps()
            .iter()
            .map(|step| matches!(step.kind(), StepKind::Move { .. }))
            .collect();
        assert_eq!(kinds, [true, true, true, false]);
        let bytes: Vec<u64> = plan.steps().iter().map(Step::expected_bytes).collect();
        assert_eq!(bytes, [7000, 300, 40, 5]);
        plan
    }

    fn result(step: u32, outcome: StepOutcome, deleted_bytes: u64) -> StepResult {
        StepResult {
            step: StepId(step),
            outcome,
            deleted_bytes,
        }
    }

    #[test]
    fn moved_bytes_counts_only_move_steps_that_ended_done() {
        let plan = move_plan();
        let results = [
            result(4, StepOutcome::Done, 5),
            result(1, StepOutcome::Done, 7000),
            result(
                2,
                StepOutcome::MoveFailed {
                    stage: MoveStage::Verify,
                    exit_code: Some(1),
                    signal: None,
                    stderr_tail: vec![],
                    destination: "/mnt/data/c.qcow2".into(),
                },
                0,
            ),
            result(
                3,
                StepOutcome::MoveStopped {
                    stage: MoveStage::Copy,
                    destination: "/mnt/data/b.qcow2".into(),
                },
                0,
            ),
        ];
        assert_eq!(moved_bytes(&plan, &results), 7000);
    }

    #[test]
    fn moved_bytes_is_zero_when_no_move_ended_done() {
        let plan = move_plan();
        assert_eq!(moved_bytes(&plan, &[]), 0);
        let results = [
            result(4, StepOutcome::Done, 5),
            result(
                1,
                StepOutcome::MoveFailed {
                    stage: MoveStage::Copy,
                    exit_code: Some(1),
                    signal: None,
                    stderr_tail: vec![],
                    destination: "/mnt/data/d.mkv".into(),
                },
                0,
            ),
            result(
                2,
                StepOutcome::MoveStopped {
                    stage: MoveStage::Remove,
                    destination: "/mnt/data/c.qcow2".into(),
                },
                0,
            ),
            result(3, StepOutcome::Stopped, 0),
        ];
        assert_eq!(moved_bytes(&plan, &results), 0);
        let skipped = [result(
            1,
            StepOutcome::GateSkipped {
                reason: GateSkipReason::ByYou,
            },
            0,
        )];
        assert_eq!(moved_bytes(&plan, &skipped), 0);
    }

    #[test]
    fn moved_bytes_sums_every_done_move() {
        let plan = move_plan();
        let results: Vec<StepResult> = (1..=4).map(|n| result(n, StepOutcome::Done, 0)).collect();
        assert_eq!(moved_bytes(&plan, &results), 7340);
    }

    #[test]
    fn moved_bytes_is_copied_through_and_leaves_the_arithmetic_alone() {
        let plain = reconcile(100, 0, &[Some(1000)], &[Some(1060)], 0, false, false);
        let moved = reconcile(100, 40, &[Some(1000)], &[Some(1060)], 0, false, false);
        assert_eq!(moved.moved_bytes, 40);
        assert_eq!(moved.deleted_bytes, 100);
        assert_eq!(moved.gained_bytes, plain.gained_bytes);
        assert_eq!(moved.not_yet_returned_bytes, plain.not_yet_returned_bytes);
    }

    #[test]
    fn serialises_to_camel_case_json() {
        let r = reconcile(
            100,
            40,
            &[Some(1000)],
            &[Some(990)],
            1_760_000_000,
            true,
            true,
        );
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({
                "deletedBytes": 100,
                "movedBytes": 40,
                "availBeforeBytes": 1000,
                "availAfterBytes": 990,
                "gainedBytes": -10,
                "notYetReturnedBytes": 110,
                "measuredAt": 1_760_000_000,
                "mayStillBeSettling": true,
                "mayBeCompressed": true,
            })
        );
        let r = reconcile(0, 0, &[None], &[None], 0, false, false);
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({
                "deletedBytes": 0,
                "movedBytes": 0,
                "availBeforeBytes": null,
                "availAfterBytes": null,
                "gainedBytes": null,
                "notYetReturnedBytes": null,
                "measuredAt": 0,
                "mayStillBeSettling": false,
                "mayBeCompressed": false,
            })
        );
    }
}
