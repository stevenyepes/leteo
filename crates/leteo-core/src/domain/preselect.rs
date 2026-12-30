use super::{Item, Safety, Settings};

const SECS_PER_DAY: u64 = 86_400;

/// Whether `item` starts ticked when the user opens a Category (D16).
///
/// Only emerald Items can start ticked, and only when they are orphaned, or
/// stale: unused for strictly more than
/// [`stale_after_days`](Settings::stale_after_days) as of `now`, in Unix
/// seconds. Exactly the threshold is not stale. An amber Item is never
/// pre-selected, even when orphaned, and [`Unknown`](super::Staleness::Unknown)
/// staleness never counts as stale.
///
/// Rejected: pre-selecting every emerald Item, as the mockup draws it, which
/// would tick active projects for a full rebuild; and pre-selecting nothing,
/// which wastes the "free after plan" stat. `now` is a parameter so the rule
/// stays pure and testable.
///
/// The webview mirrors this rule as `preselectedAt` in `src/lib/scan.ts`, to
/// re-apply a changed threshold to a held Scan; `shared_truth_table` below
/// holds the rows both must pass.
pub fn preselected(item: &Item, now: i64, settings: &Settings) -> bool {
    if item.safety == Safety::YourCall {
        return false;
    }
    if item.orphaned {
        return true;
    }
    let threshold = u64::from(settings.stale_after_days) * SECS_PER_DAY;
    item.staleness
        .age_secs(now)
        .is_some_and(|age| age > threshold)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Category, CleanMethod, Staleness};
    use std::path::PathBuf;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn item(safety: Safety, staleness: Staleness, orphaned: bool) -> Item {
        let path = PathBuf::from("/home/ana/proj/target");
        Item {
            path: path.clone(),
            category: Category::BuildArtifacts,
            safety,
            clean: CleanMethod::RemoveTree { path },
            size_bytes: 1024,
            staleness,
            orphaned,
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

    fn used_days_ago(days: i64) -> Staleness {
        Staleness::Explicit {
            at: NOW - days * DAY,
        }
    }

    fn stale_after(days: u32) -> Settings {
        Settings {
            stale_after_days: days,
            ..Settings::default()
        }
    }

    /// The rows `preselectedAt` in `src/lib/scan.test.ts` repeats, row for row.
    #[test]
    fn shared_truth_table() {
        use Safety::{Regenerates, YourCall};
        let used_secs_ago = |secs: i64| Staleness::Explicit { at: NOW - secs };
        let fourteen_days = 14 * DAY;
        let rows = [
            ("amber", YourCall, used_secs_ago(30 * DAY), false, 14, false),
            (
                "orphaned emerald",
                Regenerates,
                used_secs_ago(0),
                true,
                14,
                true,
            ),
            (
                "age == threshold",
                Regenerates,
                used_secs_ago(fourteen_days),
                false,
                14,
                false,
            ),
            (
                "age == threshold + 1 s",
                Regenerates,
                used_secs_ago(fourteen_days + 1),
                false,
                14,
                true,
            ),
            (
                "unknown staleness",
                Regenerates,
                Staleness::Unknown,
                false,
                14,
                false,
            ),
            (
                "threshold 1 day, age 1 day",
                Regenerates,
                used_secs_ago(DAY),
                false,
                1,
                false,
            ),
            (
                "threshold 1 day, age 1 day + 1 s",
                Regenerates,
                used_secs_ago(DAY + 1),
                false,
                1,
                true,
            ),
            (
                "amber orphan",
                YourCall,
                used_secs_ago(30 * DAY),
                true,
                14,
                false,
            ),
            (
                "stale by evidence mtime",
                Regenerates,
                Staleness::EvidenceMtime {
                    file: "Cargo.lock".into(),
                    at: NOW - 15 * DAY,
                },
                false,
                14,
                true,
            ),
            (
                "used after the Scan",
                Regenerates,
                used_secs_ago(-30 * DAY),
                false,
                14,
                false,
            ),
        ];
        for (name, safety, staleness, orphaned, days, expected) in rows {
            let item = item(safety, staleness, orphaned);
            assert_eq!(
                preselected(&item, NOW, &stale_after(days)),
                expected,
                "row `{name}`"
            );
        }
    }

    #[test]
    fn preselection_table() {
        use Safety::{Regenerates, YourCall};
        let rows = [
            (
                "amber never",
                item(YourCall, used_days_ago(30), false),
                Settings::default(),
                false,
            ),
            (
                "emerald orphan",
                item(Regenerates, used_days_ago(0), true),
                Settings::default(),
                true,
            ),
            (
                "emerald stale 15 days",
                item(Regenerates, used_days_ago(15), false),
                Settings::default(),
                true,
            ),
            (
                "emerald 2 days",
                item(Regenerates, used_days_ago(2), false),
                Settings::default(),
                false,
            ),
            (
                "emerald unknown staleness",
                item(Regenerates, Staleness::Unknown, false),
                Settings::default(),
                false,
            ),
            (
                "threshold read from settings: 1 day, age 2 days",
                item(Regenerates, used_days_ago(2), false),
                stale_after(1),
                true,
            ),
            (
                "threshold read from settings: 30 days, age 15 days",
                item(Regenerates, used_days_ago(15), false),
                stale_after(30),
                false,
            ),
            (
                "emerald exactly 14 days",
                item(Regenerates, used_days_ago(14), false),
                Settings::default(),
                false,
            ),
            (
                "emerald unknown staleness but orphaned",
                item(Regenerates, Staleness::Unknown, true),
                Settings::default(),
                true,
            ),
            (
                "emerald stale by evidence mtime",
                item(
                    Regenerates,
                    Staleness::EvidenceMtime {
                        file: "Cargo.lock".into(),
                        at: NOW - 15 * DAY,
                    },
                    false,
                ),
                Settings::default(),
                true,
            ),
            (
                "amber orphan",
                item(YourCall, used_days_ago(30), true),
                Settings::default(),
                false,
            ),
        ];
        for (name, item, settings, expected) in rows {
            assert_eq!(preselected(&item, NOW, &settings), expected, "row `{name}`");
        }
    }
}
