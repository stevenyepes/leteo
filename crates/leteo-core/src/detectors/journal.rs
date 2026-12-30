//! The systemd journal, `/var/log/journal`, as `journalctl --disk-usage`
//! measures it.
//!
//! A vacuum keeps the newest logs up to a target size and removes the oldest,
//! so in that sense the journal regenerates. It is still the user's call, not
//! emerald: logs are evidence, and the ones a vacuum removes are the ones a
//! user looks back through after something went wrong. A YourCall Item is
//! never pre-selected (D16, D239).
//!
//! The Item is the space over the target, [`DEFAULT_TARGET_BYTES`] (500 MiB),
//! removed by the gated [`JournalVacuum`](PrivilegedOp::JournalVacuum) run
//! as root through polkit. A journal at or under its target lists nothing.
//! [`retarget`] recomputes the Item for another target; a target under
//! [`MIN_JOURNAL_SIZE_BYTES`] (16 MiB) is clamped up to it, the smallest the
//! helper accepts.
//!
//! The detector claims `/var/log/journal`, so the probe runs only when the
//! persistent journal is on the scanned Volume (D105). When the probe
//! succeeds, its Item replaces the walk's. When the user may not read the
//! journal files, the Category is denied for permission, not in error; the
//! vacuum runs as root, so it is still listed, sized as the walk measured
//! the directory.
//!
//! A user outside `systemd-journal`, `adm` and `wheel` may see `journalctl`
//! exit 0 and count only their own files: its hint goes to stderr, which a
//! [`ProbeRun::Printed`] does not carry. The size is then under-reported,
//! and under the target nothing is listed (D239).
//!
//! `journalctl --disk-usage` rounds to one decimal of an IEC unit, so the
//! size is approximate, by up to about 100 MiB at the G scale. The
//! Reconciliation reports what the vacuum really freed.

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::journalctl::{is_permission_denied, parse_disk_usage};
use crate::domain::{
    Category, CleanMethod, DeniedReason, HostContext, Item, PrivilegedOp, Safety, Staleness,
    MIN_JOURNAL_SIZE_BYTES,
};
use std::path::PathBuf;

/// The size a vacuum shrinks the journal to unless the user picks another.
pub const DEFAULT_TARGET_BYTES: u64 = 500 * 1024 * 1024;

/// The probe: how much the journal files take up. Read-only.
const ARGV: &[&str] = &["/usr/bin/journalctl", "--disk-usage"];

/// Where the persistent journal lives.
const DATA_DIR: &str = "/var/log/journal";

/// The caution on the vacuum.
const NOTE: &str = "Logs are evidence: vacuuming keeps the newest up to the target size.";

/// Claims `/var/log/journal` and reads `journalctl --disk-usage` into one
/// gated System & apps Item for the space over the target.
pub const DETECTOR: Detector = Detector {
    id: "journal",
    label: "Journal logs",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some(DATA_DIR),
        read,
    },
    category: Category::SystemApps,
    safety: Safety::YourCall,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: vacuum,
    orphaned: never_orphaned,
    note: Some(NOTE),
};

fn vacuum(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::Privileged {
        op: PrivilegedOp::JournalVacuum {
            max_size_bytes: DEFAULT_TARGET_BYTES,
        },
    }
}

/// The vacuum of a journal of `current_bytes` down to `target_bytes`, clamped
/// up to [`MIN_JOURNAL_SIZE_BYTES`], sized as the difference. `None` when the
/// journal is already at or under the target.
pub fn vacuum_item(current_bytes: u64, target_bytes: u64) -> Option<Item> {
    let target = target_bytes.max(MIN_JOURNAL_SIZE_BYTES);
    let size_bytes = current_bytes.checked_sub(target).filter(|&n| n > 0)?;
    Some(Item {
        path: PathBuf::from(DATA_DIR),
        category: DETECTOR.category,
        safety: DETECTOR.safety,
        clean: CleanMethod::Privileged {
            op: PrivilegedOp::JournalVacuum {
                max_size_bytes: target,
            },
        },
        size_bytes,
        staleness: Staleness::Unknown,
        orphaned: false,
        project: None,
        detector: DETECTOR.id,
        label: DETECTOR.label,
        recurrence_tip: None,
        note: DETECTOR.note,
        owner: None,
        unavailable: None,
        toolchain: None,
        snapshot: None,
        game: None,
        agent_worktree: None,
    })
}

/// `item`, a journal vacuum, recomputed for `target_bytes`: the journal's
/// size is the Item's size plus its old target. `None` when the journal is at
/// or under the new target, or when `item` is not a journal vacuum.
pub fn retarget(item: &Item, target_bytes: u64) -> Option<Item> {
    let CleanMethod::Privileged {
        op: PrivilegedOp::JournalVacuum { max_size_bytes },
    } = item.clean
    else {
        return None;
    };
    let current = item.size_bytes.checked_add(max_size_bytes)?;
    vacuum_item(current, target_bytes)
}

/// What the probe found. On success, the vacuum to the default target; the
/// walk's Item is dropped, since the probe's replaces it. A permission denial
/// lists the vacuum sized as the walk measured `/var/log/journal`, if it did,
/// and marks the Category denied. Output that does not parse or any other
/// failure is the Category's error; a missing `journalctl` is no error.
fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    match run {
        ProbeRun::Printed { stdout } => match parse_disk_usage(stdout) {
            Ok(current) => Findings {
                items: vacuum_item(current, DEFAULT_TARGET_BYTES)
                    .map(|item| (item, true))
                    .into_iter()
                    .collect(),
                ..Findings::default()
            },
            Err(err) => Findings {
                error: Some(format!("could not read journalctl --disk-usage: {err}")),
                ..Findings::default()
            },
        },
        ProbeRun::Exited { stderr, .. } if is_permission_denied(stderr) => Findings {
            items: walked
                .iter()
                .find(|(item, _)| item.path.as_os_str() == DATA_DIR)
                .and_then(|(item, complete)| {
                    vacuum_item(item.size_bytes, DEFAULT_TARGET_BYTES).map(|i| (i, *complete))
                })
                .into_iter()
                .collect(),
            denied: Some(DeniedReason::PermissionDenied),
            ..Findings::default()
        },
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => Findings {
            error: Some(message.to_string()),
            ..Findings::default()
        },
        ProbeRun::NotInstalled => Findings::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::detectors::scan::category_result;
    use crate::domain::{
        preselected, CategoryResult, DirEvidence, ItemId, Plan, ScanResult, Settings,
    };
    use std::path::Path;

    const DISK_USAGE: &str = include_str!("../adapters/fixtures/journalctl-disk-usage.txt");
    const DISK_USAGE_LEGACY: &str =
        include_str!("../adapters/fixtures/journalctl-disk-usage-legacy.txt");
    const PERMISSION_DENIED: &str =
        include_str!("../adapters/fixtures/journalctl-permission-denied.txt");
    const NOW: i64 = 1_800_000_000;
    const MIB: u64 = 1024 * 1024;
    const HOME: &str = "/home/ana";

    /// `/var/log/journal`, as the walk claims it.
    fn walked(size_bytes: u64, complete: bool) -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(DATA_DIR),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), size_bytes),
            complete,
        )
    }

    fn printed(stdout: &str) -> Findings {
        read(
            ProbeRun::Printed { stdout },
            vec![walked(1_000, true)],
            &HostContext::default(),
        )
    }

    fn denied(walked: Vec<(Item, bool)>) -> Findings {
        read(
            ProbeRun::Exited {
                stderr: PERMISSION_DENIED.trim(),
                message: "journalctl exited with status 1",
            },
            walked,
            &HostContext::default(),
        )
    }

    fn result(found: Findings) -> CategoryResult {
        category_result(
            DETECTOR.id,
            DETECTOR.category,
            DETECTOR.label,
            found,
            NOW,
            &Settings::default(),
        )
    }

    #[test]
    fn the_fixture_gives_one_gated_vacuum_of_the_space_over_500_mib() {
        let found = printed(DISK_USAGE);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert_eq!(found.items.len(), 1, "{:?}", found.items);
        let (item, complete) = &found.items[0];
        let current = parse_disk_usage(DISK_USAGE).expect("parses");
        assert_eq!(item.size_bytes, current - 500 * MIB);
        assert!(*complete);
        assert_eq!(
            item.clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::JournalVacuum {
                    max_size_bytes: 524_288_000
                }
            }
        );
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.path, PathBuf::from("/var/log/journal"));
        assert_eq!(item.detector, "journal");
        assert_eq!(item.label, "Journal logs");
        assert!(item.needs_root());
    }

    #[test]
    fn the_journal_is_your_call_and_never_preselected() {
        let (item, _) = printed(DISK_USAGE).items.remove(0);
        assert_eq!(item.safety, Safety::YourCall);
        assert!(!preselected(&item, NOW, &Settings::default()));
        let old = Item {
            orphaned: true,
            staleness: Staleness::Explicit { at: 0 },
            ..item
        };
        assert!(!preselected(&old, NOW, &Settings::default()));
        let result = result(printed(DISK_USAGE));
        assert_eq!(result.items.len(), 1);
        assert!(!result.items[0].preselected);
    }

    #[test]
    fn a_journal_under_its_target_lists_nothing() {
        assert_eq!(printed(DISK_USAGE_LEGACY), Findings::default());
        assert_eq!(vacuum_item(500 * MIB, DEFAULT_TARGET_BYTES), None);
        assert_eq!(
            vacuum_item(500 * MIB + 1, DEFAULT_TARGET_BYTES).map(|i| i.size_bytes),
            Some(1)
        );
    }

    #[test]
    fn retargeting_recomputes_the_size_and_clamps_to_the_minimum() {
        let (item, _) = printed(DISK_USAGE).items.remove(0);
        let current = parse_disk_usage(DISK_USAGE).expect("parses");
        let gib = retarget(&item, 1024 * MIB).expect("over 1 GiB");
        assert_eq!(gib.size_bytes, current - 1024 * MIB);
        assert_eq!(
            gib.clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::JournalVacuum {
                    max_size_bytes: 1024 * MIB
                }
            }
        );
        let floor = retarget(&gib, MIB).expect("over 16 MiB");
        assert_eq!(floor.size_bytes, current - MIN_JOURNAL_SIZE_BYTES);
        assert_eq!(
            floor.clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::JournalVacuum {
                    max_size_bytes: MIN_JOURNAL_SIZE_BYTES
                }
            }
        );
        let CleanMethod::Privileged { op } = &floor.clean else {
            panic!("a gated vacuum");
        };
        assert_eq!(op.validate(), Ok(()));
        assert_eq!(retarget(&item, current), None);
        let other = Item {
            clean: CleanMethod::Privileged {
                op: PrivilegedOp::CoredumpClean,
            },
            ..item
        };
        assert_eq!(retarget(&other, DEFAULT_TARGET_BYTES), None);
    }

    #[test]
    fn a_permission_denial_is_a_denied_category_not_an_error() {
        let found = denied(vec![]);
        assert_eq!(found.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(found.error, None);
        assert_eq!(found.items, []);
        let result = result(denied(vec![walked(2_000 * MIB, false)]));
        assert_eq!(result.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(result.error, None);
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].item.size_bytes, 1_500 * MIB);
        assert!(result.items[0].item.needs_root());
        assert!(!result.items[0].preselected);
    }

    #[test]
    fn a_denial_with_a_small_walked_journal_lists_nothing() {
        let found = denied(vec![walked(100 * MIB, true)]);
        assert_eq!(found.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(found.items, []);
    }

    #[test]
    fn any_other_failure_is_an_error_and_a_missing_journalctl_is_nothing() {
        let unparsable = printed("No journal files were found.");
        assert_eq!(unparsable.items, []);
        let error = unparsable.error.expect("an error");
        assert!(
            error.starts_with("could not read journalctl --disk-usage: "),
            "{error}"
        );
        let exited = read(
            ProbeRun::Exited {
                stderr: "Failed to get disk usage",
                message: "journalctl exited with status 1",
            },
            vec![walked(1_000 * MIB, true)],
            &HostContext::default(),
        );
        assert_eq!(
            exited,
            Findings {
                error: Some("journalctl exited with status 1".into()),
                ..Findings::default()
            }
        );
        let failed = read(
            ProbeRun::Failed {
                message: "journalctl timed out",
            },
            vec![],
            &HostContext::default(),
        );
        assert_eq!(failed.error.as_deref(), Some("journalctl timed out"));
        assert_eq!(
            read(
                ProbeRun::NotInstalled,
                vec![walked(1_000 * MIB, true)],
                &HostContext::default()
            ),
            Findings::default()
        );
    }

    #[test]
    fn the_vacuum_plans_as_one_gate_with_its_exact_command() {
        let items: Vec<Item> = printed(DISK_USAGE)
            .items
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], items);
        let plan = Plan::from_selection(&scan, &[ItemId(0)], &[]).expect("plans");
        assert_eq!(plan.steps().len(), 1);
        assert!(plan.steps()[0].needs_root());
        assert_eq!(
            plan.steps()[0].display(),
            "/usr/bin/journalctl --vacuum-size=524288000"
        );
    }

    #[test]
    fn the_probe_only_reads() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("journal is a probe");
        };
        assert_eq!(argv, ["/usr/bin/journalctl", "--disk-usage"]);
        assert!(Path::new(argv[0]).is_absolute());
        assert!(!argv.iter().any(|a| a.starts_with("--vacuum")));
        assert_eq!(claims, Some("/var/log/journal"));
    }

    #[test]
    fn claims_only_the_persistent_journal() {
        assert!(matches_at(&DETECTOR, "/var/log/journal"));
        for path in ["/var/log", "/run/log/journal", "/var/log/journal/abc"] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }
}
