//! systemd's crash dumps, `/var/lib/systemd/coredump`.
//!
//! A core dump is written again the next time a program crashes, and nothing
//! reads an old one unless a crash is being debugged, so they regenerate
//! (emerald). The Item is the directory as the walk measured it through the
//! detector's claim; the probe, `coredumpctl list`, only counts the dumps,
//! shown as a zero-byte reading so the Category's total does not change.
//!
//! The clean is the gated [`CoredumpClean`](PrivilegedOp::CoredumpClean),
//! run as root through polkit. The helper owns the path and the op carries
//! none, so nothing in a Plan can point it elsewhere (D28).
//!
//! coredumpctl reads the journal, so a user who may not read it is denied
//! for permission, not in error; the walked Item is kept, since its size
//! comes from the walk. An empty directory lists nothing (D239).

use super::scan::Findings;
use super::{never_orphaned, Candidate, Detector, ProbeRun, Signature, StalenessSignal};
use crate::adapters::coredumpctl::count_listing;
use crate::adapters::journalctl::is_permission_denied;
use crate::domain::{
    Category, CleanMethod, DeniedReason, HostContext, Item, PrivilegedOp, ProbeReading, Safety,
};

/// The probe: the dumps the journal knows of, one per line. Read-only.
const ARGV: &[&str] = &["/usr/bin/coredumpctl", "list", "--no-pager"];

/// Where systemd-coredump writes the dumps.
const DATA_DIR: &str = "/var/lib/systemd/coredump";

/// Claims `/var/lib/systemd/coredump` as one gated System & apps Item, and
/// counts its dumps with `coredumpctl list`.
pub const DETECTOR: Detector = Detector {
    id: "coredump",
    label: "Core dumps",
    signature: Signature::Probe {
        argv: ARGV,
        claims: Some(DATA_DIR),
        read,
    },
    category: Category::SystemApps,
    safety: Safety::Regenerates,
    staleness: StalenessSignal::Unknown,
    files_of_interest: &[],
    files_to_read: &[],
    recurrence_tip: None,
    clean: clean_dumps,
    orphaned: never_orphaned,
    note: None,
};

fn clean_dumps(_: &Candidate<'_>) -> CleanMethod {
    CleanMethod::Privileged {
        op: PrivilegedOp::CoredumpClean,
    }
}

/// What the probe found: the walked Items that hold anything, plus the count
/// of dumps when it listed some. A permission denial marks the Category
/// denied; `No coredumps found` and a missing `coredumpctl` add nothing; any
/// other failure is the Category's error.
fn read(run: ProbeRun<'_>, walked: Vec<(Item, bool)>, _host: &HostContext) -> Findings {
    let mut found = Findings {
        items: walked
            .into_iter()
            .filter(|(item, _)| item.size_bytes > 0)
            .collect(),
        ..Findings::default()
    };
    match run {
        ProbeRun::Printed { stdout } => {
            let count = count_listing(stdout);
            if count > 0 {
                found.readings.push(ProbeReading {
                    label: if count == 1 {
                        "1 core dump".to_string()
                    } else {
                        format!("{count} core dumps")
                    },
                    size_bytes: 0,
                });
            }
        }
        ProbeRun::Exited { stderr, .. } if is_permission_denied(stderr) => {
            found.denied = Some(DeniedReason::PermissionDenied);
        }
        ProbeRun::Exited { stderr, .. } if stderr.contains("No coredumps found") => {}
        ProbeRun::Exited { message, .. } | ProbeRun::Failed { message } => {
            found.error = Some(message.to_string());
        }
        ProbeRun::NotInstalled => {}
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::fixture::{item_at, matches_at};
    use crate::detectors::scan::category_result;
    use crate::domain::{
        preselected, CategoryResult, DirEvidence, ItemId, Plan, ScanResult, Settings, Staleness,
    };
    use std::path::{Path, PathBuf};

    const LIST: &str = include_str!("../adapters/fixtures/coredumpctl-list.txt");
    const PERMISSION_DENIED: &str =
        include_str!("../adapters/fixtures/journalctl-permission-denied.txt");
    const NOW: i64 = 1_800_000_000;
    const HOME: &str = "/home/ana";

    /// The dump directory, as the walk claims it.
    fn walked(size_bytes: u64) -> (Item, bool) {
        let dir = DirEvidence {
            path: PathBuf::from(DATA_DIR),
            ..DirEvidence::default()
        };
        (
            item_at(&DETECTOR, &dir, &HostContext::default(), size_bytes),
            true,
        )
    }

    fn printed(stdout: &str, walked: Vec<(Item, bool)>) -> Findings {
        read(
            ProbeRun::Printed { stdout },
            walked,
            &HostContext::default(),
        )
    }

    fn exited(stderr: &str, walked: Vec<(Item, bool)>) -> Findings {
        read(
            ProbeRun::Exited {
                stderr,
                message: "coredumpctl exited with status 1",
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
    fn the_dumps_are_cleaned_by_the_pathless_gated_op() {
        let (item, _) = walked(15_000_000);
        assert_eq!(
            item.clean,
            CleanMethod::Privileged {
                op: PrivilegedOp::CoredumpClean
            }
        );
        let CleanMethod::Privileged { op } = &item.clean else {
            panic!("a gated clean");
        };
        assert!(matches!(op, PrivilegedOp::CoredumpClean));
        let json = serde_json::to_value(op).expect("serialises");
        assert_eq!(json, serde_json::json!({ "op": "coredump-clean" }));
        assert!(!json.to_string().contains("path"));
        assert_eq!(
            item.clean.display(),
            "/usr/bin/find /var/lib/systemd/coredump -xdev -mindepth 1 -maxdepth 1 \
             -type f -name 'core.*' -delete"
        );
        assert!(item.needs_root());
        assert_eq!(item.category, Category::SystemApps);
        assert_eq!(item.safety, Safety::Regenerates);
        assert_eq!(item.detector, "coredump");
        assert_eq!(item.label, "Core dumps");
    }

    #[test]
    fn the_listing_is_a_zero_byte_count_beside_the_walked_item() {
        let found = printed(LIST, vec![walked(15_000_000)]);
        assert_eq!(found.error, None);
        assert_eq!(found.denied, None);
        assert_eq!(found.items, [walked(15_000_000)]);
        assert_eq!(
            found.readings,
            [ProbeReading {
                label: "3 core dumps".into(),
                size_bytes: 0,
            }]
        );
        assert_eq!(result(found).total_bytes, 15_000_000);
    }

    #[test]
    fn a_permission_denial_keeps_the_walked_item_with_no_error() {
        let found = exited(PERMISSION_DENIED.trim(), vec![walked(15_000_000)]);
        assert_eq!(found.denied, Some(DeniedReason::PermissionDenied));
        assert_eq!(found.error, None);
        assert_eq!(found.readings, []);
        assert_eq!(found.items, [walked(15_000_000)]);
    }

    #[test]
    fn an_empty_directory_lists_nothing() {
        assert_eq!(printed("", vec![walked(0)]), Findings::default());
        assert_eq!(
            exited("No coredumps found.", vec![walked(0)]),
            Findings::default()
        );
    }

    #[test]
    fn a_failure_is_an_error_but_the_walked_size_is_kept() {
        let found = exited("Failed to open journal", vec![walked(4096)]);
        assert_eq!(
            found.error.as_deref(),
            Some("coredumpctl exited with status 1")
        );
        assert_eq!(found.items, [walked(4096)]);
        let failed = read(
            ProbeRun::Failed {
                message: "coredumpctl timed out",
            },
            vec![walked(4096)],
            &HostContext::default(),
        );
        assert_eq!(failed.error.as_deref(), Some("coredumpctl timed out"));
        assert_eq!(failed.items, [walked(4096)]);
        assert_eq!(
            read(
                ProbeRun::NotInstalled,
                vec![walked(4096)],
                &HostContext::default()
            ),
            Findings {
                items: vec![walked(4096)],
                ..Findings::default()
            }
        );
    }

    #[test]
    fn the_dumps_are_not_preselected_and_plan_as_a_gate() {
        let (item, _) = walked(15_000_000);
        assert_eq!(item.staleness, Staleness::Unknown);
        assert!(!preselected(&item, NOW, &Settings::default()));
        let scan = ScanResult::new(PathBuf::from(HOME), vec![PathBuf::from("/")], vec![item]);
        let plan = Plan::from_selection(&scan, &[ItemId(0)], &[]).expect("plans");
        assert_eq!(plan.steps().len(), 1);
        assert!(plan.steps()[0].needs_root());
    }

    #[test]
    fn the_probe_only_lists() {
        let Signature::Probe { argv, claims, .. } = DETECTOR.signature else {
            panic!("coredump is a probe");
        };
        assert_eq!(argv, ["/usr/bin/coredumpctl", "list", "--no-pager"]);
        assert!(Path::new(argv[0]).is_absolute());
        assert_eq!(claims, Some("/var/lib/systemd/coredump"));
    }

    #[test]
    fn claims_only_the_dump_directory() {
        assert!(matches_at(&DETECTOR, "/var/lib/systemd/coredump"));
        for path in ["/var/lib/systemd", "/var/lib/systemd/coredump/x"] {
            assert!(!matches_at(&DETECTOR, path), "{path}");
        }
    }
}
