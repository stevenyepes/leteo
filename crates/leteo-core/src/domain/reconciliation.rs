use std::path::Path;

use super::{Plan, StepKind, StepOutcome, StepResult, Volume};

/// One `df` reading of a mount point: the bytes available to an
/// unprivileged user and the bytes in use, read together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DfReading {
    /// `df --output=avail`: free blocks less the reserved ones, clamped at 0.
    pub avail_bytes: u64,
    /// `df --output=used`: total blocks less free blocks, never clamped.
    pub used_bytes: u64,
}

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
    /// The Volume's available bytes before the first Step, if read. Shown,
    /// never used for gained: on a full ext4 it is clamped at 0 by the
    /// reserved blocks.
    pub avail_before_bytes: Option<u64>,
    /// The Volume's available bytes after the last Step, if read.
    pub avail_after_bytes: Option<u64>,
    /// The Volume's used bytes before the first Step, read with the same
    /// `df` as `avail_before_bytes`. Absent from records written before
    /// gained was measured from used, which read as `None`.
    #[serde(default)]
    pub used_before_bytes: Option<u64>,
    /// The Volume's used bytes after the last Step, as `used_before_bytes`.
    #[serde(default)]
    pub used_after_bytes: Option<u64>,
    /// `used_before − used_after`, clamped to the `i64` range; negative when
    /// something else wrote more to the Volume during the Run than it freed.
    /// `None` when either used reading is `None`. Records written before
    /// used was read hold `avail_after − avail_before` here.
    pub gained_bytes: Option<i64>,
    /// `deleted − gained`, clamped to `0..=deleted_bytes`: never more than
    /// the Run deleted, so a negative gained does not inflate it. `None` when
    /// gained is `None`. Records written before the clamp may exceed
    /// `deleted_bytes` (deleted 100, gained −10 → 110).
    pub not_yet_returned_bytes: Option<u64>,
    /// What other writers added to the Volume during the Run beyond what it
    /// freed: `−gained` when gained is negative, else 0. It is the part of
    /// `deleted − gained` past `deleted_bytes` that the clamp leaves out of
    /// `not_yet_returned_bytes`. Absent from older records, which read as 0.
    #[serde(default)]
    pub other_writes_bytes: u64,
    /// When the after reading was taken, in Unix seconds.
    pub measured_at: i64,
    /// True when the numbers were published before btrfs settled: on a btrfs
    /// Volume with something deleted, a Stop cut the settle wait short or
    /// skipped it, so free space may still change at the next transaction
    /// commit (`commit=`). Records written before D275 are also true for every
    /// btrfs Run, because those Runs never waited. False when the Volume does
    /// not settle, nothing was deleted, or the wait completed (D275). Interim
    /// [`super::RunEvent::Settling`] events always carry true.
    pub may_still_be_settling: bool,
    /// True on btrfs when a touched mount compresses what it writes
    /// (`compress` or `compress-force`): `deleted_bytes` is the uncompressed
    /// size, so part of not-yet-returned may never have been on disk (D219).
    /// Absent from records written before it, which read as `false`.
    #[serde(default)]
    pub may_be_compressed: bool,
    /// Why `not_yet_returned_bytes` has not come back, cause by cause, from
    /// [`super::attribute_gap`]. Empty when nothing is missing, in interim
    /// [`super::RunEvent::Settling`] events, and in records written before
    /// the attribution.
    #[serde(default)]
    pub gap_causes: Vec<super::GapCause>,
}

/// Reconciles `deleted_bytes` against the `df` readings taken before and
/// after a Run, one per touched mount point in the same order (D146, D147).
/// A Volume is one filesystem, so every mount point reports the same space and
/// the readings are never summed: the before reading is the first `Some` in
/// `before`, the after reading the first `Some` in `after`, whatever their
/// index. Gained is measured from their used bytes, which ext4's reserved
/// blocks never clamp, and their available bytes are copied through for
/// display. Gained and not-yet are `None` only when either side has no
/// reading. `moved_bytes`, from [`moved_bytes`], is copied through and leaves
/// the arithmetic alone. [`Reconciliation::gap_causes`] is left empty.
pub fn reconcile(
    deleted_bytes: u64,
    moved_bytes: u64,
    before: &[Option<DfReading>],
    after: &[Option<DfReading>],
    measured_at: i64,
    may_still_be_settling: bool,
    may_be_compressed: bool,
) -> Reconciliation {
    let first_before = before.iter().find_map(|reading| *reading);
    let first_after = after.iter().find_map(|reading| *reading);
    let (gained_bytes, not_yet_returned_bytes, other_writes_bytes) =
        match first_before.zip(first_after) {
            Some((before, after)) => {
                let gained = i128::from(before.used_bytes) - i128::from(after.used_bytes);
                let missing = i128::from(deleted_bytes) - gained;
                let not_yet = missing.clamp(0, i128::from(deleted_bytes));
                let other = (-gained).max(0);
                let gained_clamped =
                    i64::try_from(gained).unwrap_or(if gained < 0 { i64::MIN } else { i64::MAX });
                (
                    Some(gained_clamped),
                    Some(u64::try_from(not_yet).unwrap_or(u64::MAX)),
                    u64::try_from(other).unwrap_or(u64::MAX),
                )
            }
            None => (None, None, 0),
        };
    Reconciliation {
        deleted_bytes,
        moved_bytes,
        avail_before_bytes: first_before.map(|r| r.avail_bytes),
        avail_after_bytes: first_after.map(|r| r.avail_bytes),
        used_before_bytes: first_before.map(|r| r.used_bytes),
        used_after_bytes: first_after.map(|r| r.used_bytes),
        gained_bytes,
        not_yet_returned_bytes,
        other_writes_bytes,
        measured_at,
        may_still_be_settling,
        may_be_compressed,
        gap_causes: Vec::new(),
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

/// btrfs's transaction commit interval when `commit=` is absent or 0 (D275).
pub const DEFAULT_COMMIT_SECS: u64 = 30;
/// Seconds waited past one commit interval before the final reading (D275).
pub const SETTLE_MARGIN_SECS: u64 = 10;
/// Seconds between re-readings while a Run settles (D275).
pub const SETTLE_POLL_SECS: u64 = 5;

/// The btrfs transaction commit interval that mount `options` set, in
/// seconds (D275). The last `commit=<n>` option decides; when it is absent,
/// `0` (btrfs's own "use the default") or not a decimal `u64`, the interval is
/// [`DEFAULT_COMMIT_SECS`]. A bare `commit` and any other key, `nocommit=`
/// included, are ignored.
pub fn commit_interval_secs(options: &[String]) -> u64 {
    options.iter().fold(DEFAULT_COMMIT_SECS, |secs, option| {
        match option.split_once('=') {
            Some(("commit", value)) => match value.parse::<u64>() {
                Ok(0) | Err(_) => DEFAULT_COMMIT_SECS,
                Ok(n) => n,
            },
            _ => secs,
        }
    })
}

/// How long a Run waits at most for btrfs to settle on a mount with
/// `options`: one commit interval plus [`SETTLE_MARGIN_SECS`] (D275) — 130
/// for `commit=120`, 40 when `commit=` is absent.
pub fn settle_deadline_secs(options: &[String]) -> u64 {
    commit_interval_secs(options).saturating_add(SETTLE_MARGIN_SECS)
}

/// How long a Run on a btrfs Volume settles (D275): readings agree only once
/// `commit_secs` have passed, and the wait ends at `deadline_secs` regardless.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleWindow {
    /// The largest commit interval across the touched mounts.
    pub commit_secs: u64,
    /// `commit_secs + SETTLE_MARGIN_SECS`.
    pub deadline_secs: u64,
}

/// The settle window of a Run on `volume`, or `None` when the Volume does not
/// settle because it is not btrfs (D275). On btrfs it is the window of the
/// mount at one of `targets` (the mount points the Run read) with the largest
/// [`commit_interval_secs`]; when no mount of `volume` is in `targets`, the
/// default [`DEFAULT_COMMIT_SECS`] plus [`SETTLE_MARGIN_SECS`].
pub fn settle_window(volume: &Volume, targets: &[String]) -> Option<SettleWindow> {
    if volume.fs_type != "btrfs" {
        return None;
    }
    let commit_secs = volume
        .mounts
        .iter()
        .filter(|mount| targets.contains(&mount.target))
        .map(|mount| commit_interval_secs(&mount.options))
        .max()
        .unwrap_or(DEFAULT_COMMIT_SECS);
    Some(SettleWindow {
        commit_secs,
        deadline_secs: commit_secs.saturating_add(SETTLE_MARGIN_SECS),
    })
}

/// One re-reading while a Run settles (D275).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleReading {
    /// Seconds since the first after reading, from a monotonic clock.
    pub elapsed_secs: u64,
    /// The used bytes of the first `Some` reading of that re-reading, if
    /// any: what gained is measured from.
    pub used: Option<u64>,
}

/// Whether the settle wait ends with `current` (D275): its deadline has
/// passed, or `previous` and `current` were both taken at least one commit
/// interval in and read the same `Some` used bytes. A `None` reading
/// never agrees, so without readings the wait runs to the deadline.
pub fn settled(
    window: SettleWindow,
    previous: Option<SettleReading>,
    current: SettleReading,
) -> bool {
    if current.elapsed_secs >= window.deadline_secs {
        return true;
    }
    previous.is_some_and(|previous| {
        previous.elapsed_secs >= window.commit_secs
            && current.elapsed_secs >= window.commit_secs
            && previous.used.is_some()
            && previous.used == current.used
    })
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

    /// A reading of `avail` available and `used` used bytes.
    fn df(avail_bytes: u64, used_bytes: u64) -> Option<DfReading> {
        Some(DfReading {
            avail_bytes,
            used_bytes,
        })
    }

    #[test]
    fn gained_less_than_deleted_leaves_the_rest_not_yet_returned() {
        let r = reconcile(
            100,
            0,
            &[df(1000, 5000)],
            &[df(1060, 4940)],
            0,
            false,
            false,
        );
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.avail_after_bytes, Some(1060));
        assert_eq!(r.used_before_bytes, Some(5000));
        assert_eq!(r.used_after_bytes, Some(4940));
        assert_eq!(r.gained_bytes, Some(60));
        assert_eq!(r.not_yet_returned_bytes, Some(40));
        assert_eq!(r.other_writes_bytes, 0);
        assert!(r.gap_causes.is_empty());
    }

    #[test]
    fn gained_more_than_deleted_leaves_nothing_not_yet_returned() {
        let r = reconcile(
            100,
            0,
            &[df(1000, 5000)],
            &[df(1250, 4750)],
            0,
            false,
            false,
        );
        assert_eq!(r.gained_bytes, Some(250));
        assert_eq!(r.not_yet_returned_bytes, Some(0));
        assert_eq!(r.other_writes_bytes, 0);
    }

    #[test]
    fn negative_gained_clamps_not_yet_returned_to_deleted_and_counts_other_writes() {
        let r = reconcile(100, 0, &[df(1000, 5000)], &[df(990, 5010)], 0, false, false);
        assert_eq!(r.gained_bytes, Some(-10));
        assert_eq!(r.not_yet_returned_bytes, Some(100));
        assert_eq!(r.other_writes_bytes, 10);
    }

    #[test]
    fn zero_gained_leaves_all_of_deleted_not_yet_returned_and_no_other_writes() {
        let r = reconcile(
            100,
            0,
            &[df(1000, 5000)],
            &[df(1000, 5000)],
            0,
            false,
            false,
        );
        assert_eq!(r.gained_bytes, Some(0));
        assert_eq!(r.not_yet_returned_bytes, Some(100));
        assert_eq!(r.other_writes_bytes, 0);
    }

    /// On a full ext4, avail is clamped at 0 by the reserved blocks before and
    /// after; used still moves by what was freed.
    #[test]
    fn gained_comes_from_used_so_a_full_ext4_does_not_hide_what_was_freed() {
        let r = reconcile(100, 0, &[df(0, 5000)], &[df(0, 4900)], 0, false, false);
        assert_eq!(r.avail_before_bytes, Some(0));
        assert_eq!(r.avail_after_bytes, Some(0));
        assert_eq!(r.gained_bytes, Some(100));
        assert_eq!(r.not_yet_returned_bytes, Some(0));
    }

    #[test]
    fn a_missing_after_reading_reports_the_before_reading_and_no_gained() {
        let r = reconcile(
            100,
            0,
            &[df(1000, 5000), df(2000, 4000)],
            &[None, None],
            0,
            false,
            false,
        );
        assert_eq!(r.avail_before_bytes, Some(1000));
        assert_eq!(r.used_before_bytes, Some(5000));
        assert_eq!(r.avail_after_bytes, None);
        assert_eq!(r.used_after_bytes, None);
        assert_eq!(r.gained_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, None);
        assert_eq!(r.other_writes_bytes, 0);
    }

    #[test]
    fn a_missing_before_reading_reports_the_after_reading_and_no_gained() {
        let r = reconcile(100, 0, &[None], &[df(1060, 4940)], 0, false, false);
        assert_eq!(r.avail_before_bytes, None);
        assert_eq!(r.avail_after_bytes, Some(1060));
        assert_eq!(r.used_after_bytes, Some(4940));
        assert_eq!(r.gained_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, None);
    }

    #[test]
    fn no_readings_at_all_report_nothing() {
        let r = reconcile(100, 0, &[], &[], 0, false, false);
        assert_eq!(r.avail_before_bytes, None);
        assert_eq!(r.avail_after_bytes, None);
        assert_eq!(r.used_before_bytes, None);
        assert_eq!(r.used_after_bytes, None);
        assert_eq!(r.gained_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, None);
    }

    #[test]
    fn readings_of_two_mounts_are_never_summed() {
        let r = reconcile(
            100,
            0,
            &[df(1000, 5000), df(1000, 5000)],
            &[df(1060, 4940), df(1060, 4940)],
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
            &[df(1000, 5000), None],
            &[None, df(1060, 4940)],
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
            &[None, df(1000, 5000)],
            &[df(1090, 4910), df(1060, 4940)],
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
        let r = reconcile(
            100,
            0,
            &[df(0, u64::MAX)],
            &[df(u64::MAX, 0)],
            0,
            false,
            false,
        );
        assert_eq!(r.gained_bytes, Some(i64::MAX));
        assert_eq!(r.not_yet_returned_bytes, Some(0));
        assert_eq!(r.other_writes_bytes, 0);
    }

    #[test]
    fn a_loss_beyond_i64_clamps_to_i64_min_and_not_yet_to_deleted() {
        let r = reconcile(
            u64::MAX,
            0,
            &[df(u64::MAX, 0)],
            &[df(0, u64::MAX)],
            0,
            false,
            false,
        );
        assert_eq!(r.gained_bytes, Some(i64::MIN));
        assert_eq!(r.not_yet_returned_bytes, Some(u64::MAX));
        assert_eq!(r.other_writes_bytes, u64::MAX);
    }

    #[test]
    fn deleted_measured_at_and_both_flags_are_copied_through() {
        let r = reconcile(7, 0, &[None], &[None], 1_760_000_000, true, false);
        assert_eq!(r.deleted_bytes, 7);
        assert_eq!(r.measured_at, 1_760_000_000);
        assert!(r.may_still_be_settling);
        assert!(!r.may_be_compressed);
        let r = reconcile(7, 0, &[df(1, 2)], &[df(2, 1)], -1, false, true);
        assert_eq!(r.measured_at, -1);
        assert!(!r.may_still_be_settling);
        assert!(r.may_be_compressed);
    }

    #[test]
    fn the_compression_flag_leaves_the_arithmetic_alone() {
        let plain = reconcile(162, 0, &[df(1000, 5000)], &[df(1046, 4954)], 0, true, false);
        let compressed = reconcile(162, 0, &[df(1000, 5000)], &[df(1046, 4954)], 0, true, true);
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
    fn the_settle_deadline_is_one_commit_interval_plus_the_margin() {
        for (opts, expected) in [
            (&["rw", "commit=120"][..], 130),
            (&["rw", "noatime"][..], 40),
            (&[][..], 40),
            (&["commit=0"][..], 40),
            (&["commit=abc"][..], 40),
            (&["commit=60", "commit=15"][..], 25),
        ] {
            assert_eq!(settle_deadline_secs(&options(opts)), expected, "{opts:?}");
        }
    }

    #[test]
    fn only_a_commit_key_with_a_value_sets_the_interval() {
        assert_eq!(commit_interval_secs(&options(&["commit"])), 30);
        assert_eq!(commit_interval_secs(&options(&["nocommit=5"])), 30);
        assert_eq!(
            commit_interval_secs(&options(&["commit=45", "commit", "nocommit=5"])),
            45
        );
        assert_eq!(commit_interval_secs(&options(&["commit=-5"])), 30);
        assert_eq!(
            commit_interval_secs(&options(&["commit=120", "commit=0"])),
            30
        );
    }

    fn window(commit_secs: u64, deadline_secs: u64) -> Option<SettleWindow> {
        Some(SettleWindow {
            commit_secs,
            deadline_secs,
        })
    }

    #[test]
    fn a_volume_that_is_not_btrfs_has_no_settle_window() {
        let v = with_options(volume("ext4", &["/"]), 0, &["commit=120"]);
        assert_eq!(settle_window(&v, &targets(&["/"])), None);
        assert_eq!(
            settle_window(&volume("ext4", &["/"]), &targets(&["/"])),
            None
        );
    }

    #[test]
    fn btrfs_without_commit_settles_in_the_default_window() {
        let v = volume("btrfs", &["/"]);
        assert_eq!(settle_window(&v, &targets(&["/"])), window(30, 40));
    }

    #[test]
    fn btrfs_with_commit_settles_in_that_window() {
        let v = with_options(volume("btrfs", &["/"]), 0, &["rw", "commit=120"]);
        assert_eq!(settle_window(&v, &targets(&["/"])), window(120, 130));
    }

    #[test]
    fn the_largest_commit_across_touched_mounts_sets_the_window() {
        let v = with_options(volume("btrfs", &["/", "/home"]), 0, &["commit=15"]);
        let v = with_options(v, 1, &["commit=120"]);
        assert_eq!(
            settle_window(&v, &targets(&["/", "/home"])),
            window(120, 130)
        );
    }

    #[test]
    fn an_untouched_mount_does_not_widen_the_window() {
        let v = with_options(volume("btrfs", &["/", "/var"]), 0, &["commit=15"]);
        let v = with_options(v, 1, &["commit=300"]);
        assert_eq!(settle_window(&v, &targets(&["/"])), window(15, 25));
    }

    #[test]
    fn no_touched_mount_gives_the_default_window() {
        let v = with_options(volume("btrfs", &["/"]), 0, &["commit=120"]);
        assert_eq!(settle_window(&v, &[]), window(30, 40));
        assert_eq!(settle_window(&v, &targets(&["/home"])), window(30, 40));
    }

    fn reading(elapsed_secs: u64, used: Option<u64>) -> SettleReading {
        SettleReading { elapsed_secs, used }
    }

    #[test]
    fn the_settle_wait_ends_at_the_deadline_or_on_stable_readings() {
        let w = SettleWindow {
            commit_secs: 30,
            deadline_secs: 40,
        };
        for (previous, current, expected) in [
            (None, reading(40, Some(9)), true),
            (None, reading(45, None), true),
            (Some(reading(25, Some(5))), reading(30, Some(5)), false),
            (Some(reading(30, Some(5))), reading(35, Some(5)), true),
            (Some(reading(30, Some(5))), reading(35, Some(6)), false),
            (Some(reading(30, None)), reading(35, None), false),
            (None, reading(35, Some(5)), false),
        ] {
            assert_eq!(
                settled(w, previous, current),
                expected,
                "{previous:?} → {current:?}"
            );
        }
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
        // Written before gained was measured from used: no used readings,
        // the stored unclamped not-yet kept as written, nothing attributed.
        assert_eq!(r.used_before_bytes, None);
        assert_eq!(r.used_after_bytes, None);
        assert_eq!(r.not_yet_returned_bytes, Some(110));
        assert_eq!(r.other_writes_bytes, 0);
        assert!(r.gap_causes.is_empty());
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
            agent_worktree: None,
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
        let plain = reconcile(
            100,
            0,
            &[df(1000, 5000)],
            &[df(1060, 4940)],
            0,
            false,
            false,
        );
        let moved = reconcile(
            100,
            40,
            &[df(1000, 5000)],
            &[df(1060, 4940)],
            0,
            false,
            false,
        );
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
            &[df(1000, 5000)],
            &[df(990, 5010)],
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
                "usedBeforeBytes": 5000,
                "usedAfterBytes": 5010,
                "gainedBytes": -10,
                "notYetReturnedBytes": 100,
                "otherWritesBytes": 10,
                "measuredAt": 1_760_000_000,
                "mayStillBeSettling": true,
                "mayBeCompressed": true,
                "gapCauses": [],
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
                "usedBeforeBytes": null,
                "usedAfterBytes": null,
                "gainedBytes": null,
                "notYetReturnedBytes": null,
                "otherWritesBytes": 0,
                "measuredAt": 0,
                "mayStillBeSettling": false,
                "mayBeCompressed": false,
                "gapCauses": [],
            })
        );
    }
}
