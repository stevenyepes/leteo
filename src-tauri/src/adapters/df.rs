//! Reads each touched mount point with one `df` per mount point:
//! `df -B1 --output=avail,used -- <mount point>` for the Reconciliation,
//! whose gained is measured from used, and `df -B1 --output=avail -- <path>`
//! for a Move's target folder.
//!
//! `df` runs read-only through [`process::run`], by absolute path, with a
//! fixed argv and no shell. Its text goes to `leteo_core` unparsed. A reading
//! that fails is `None` and never fails the Run that asked for it.

use std::time::Duration;

use leteo_core::adapters::df::{parse_avail, parse_avail_used, DfError};
use leteo_core::domain::DfReading;

use super::process;

const DF: &str = "/usr/bin/df";
/// How long each `df` may run before its reading gives up.
const TOOL_TIMEOUT: Duration = Duration::from_secs(10);

/// The bytes available on each of `targets`, in order: one `df` per target.
///
/// A target's reading is `None` when `df` cannot be run, misses its
/// deadline, exits non-zero, or prints output that does not parse to exactly
/// one value. An empty `targets` runs nothing.
pub fn avail(targets: &[String]) -> Vec<Option<u64>> {
    targets
        .iter()
        .map(|target| {
            let args = ["-B1", "--output=avail", "--", target.as_str()];
            process::run("df", DF, &args, TOOL_TIMEOUT, None)
                .ok()
                .and_then(|text| single(parse_avail(&text)))
        })
        .collect()
}

/// The available and used bytes of each of `targets`, in order: one `df`
/// per target, both columns from the same call.
///
/// A target's reading is `None` when `df` cannot be run, misses its
/// deadline, exits non-zero, or prints output that does not parse to exactly
/// one reading. An empty `targets` runs nothing.
pub fn readings(targets: &[String]) -> Vec<Option<DfReading>> {
    targets
        .iter()
        .map(|target| {
            let args = ["-B1", "--output=avail,used", "--", target.as_str()];
            process::run("df", DF, &args, TOOL_TIMEOUT, None)
                .ok()
                .and_then(|text| single(parse_avail_used(&text)))
        })
        .collect()
}

/// The one value of a parsed `df` output, or `None` when it did not parse or
/// holds any other number of values.
fn single<T: Copy>(parsed: Result<Vec<T>, DfError>) -> Option<T> {
    match parsed.ok()?.as_slice() {
        [value] => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// A new, empty directory under the temp dir. Never deleted, as in the
    /// Run tests.
    fn fixture() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("leteo-df-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn one_parsed_value_is_the_reading() {
        assert_eq!(single(parse_avail("Avail\n1234\n")), Some(1234));
    }

    #[test]
    fn no_value_is_no_reading() {
        assert_eq!(single(parse_avail("Avail\n")), None);
    }

    #[test]
    fn two_values_are_no_reading() {
        assert_eq!(single(parse_avail("Avail\n1\n2\n")), None);
    }

    #[test]
    fn output_that_does_not_parse_is_no_reading() {
        assert_eq!(single(parse_avail("")), None);
        assert_eq!(single(parse_avail("Avail\n12G\n")), None);
    }

    #[test]
    fn no_targets_give_no_readings() {
        assert_eq!(avail(&[]), Vec::<Option<u64>>::new());
        assert_eq!(readings(&[]), Vec::<Option<DfReading>>::new());
    }

    #[test]
    fn one_parsed_avail_used_pair_is_the_reading() {
        assert_eq!(
            single(parse_avail_used("Avail Used\n12 34\n")),
            Some(DfReading {
                avail_bytes: 12,
                used_bytes: 34
            })
        );
        assert_eq!(single(parse_avail_used("Avail Used\n12 34\n5 6\n")), None);
        assert_eq!(single(parse_avail_used("Avail Used\n12\n")), None);
    }

    /// Spawns the real `df` with the Reconciliation's argv, so a broken argv
    /// fails here instead of nulling every gained.
    #[test]
    fn a_real_directory_gives_one_avail_used_reading_per_target() {
        let dir = fixture();
        let targets = [
            dir.display().to_string(),
            dir.join("missing").display().to_string(),
        ];

        let readings = readings(&targets);

        assert!(matches!(readings[..], [Some(_), None]), "{readings:?}");
    }

    /// Spawns the real `df` with the production argv and parses its output, so
    /// a broken argv, binary path or parse fails here instead of nulling every
    /// Reconciliation. A missing `df` fails too: the reading is `None`.
    #[test]
    fn a_real_directory_gives_one_reading() {
        let dir = fixture().display().to_string();

        assert!(matches!(avail(&[dir])[..], [Some(_)]));
    }

    #[test]
    fn two_targets_give_two_readings() {
        let first = fixture();
        let second = first.join("second");
        std::fs::create_dir_all(&second).unwrap();
        let targets = [first.display().to_string(), second.display().to_string()];

        let readings = avail(&targets);

        assert!(matches!(readings[..], [Some(_), Some(_)]), "{readings:?}");
    }

    /// Every real directory shares one filesystem, so order shows only when a
    /// target in between has no reading.
    #[test]
    fn readings_follow_target_order() {
        let dir = fixture();
        let targets = [
            dir.display().to_string(),
            dir.join("missing").display().to_string(),
            dir.display().to_string(),
        ];

        let readings = avail(&targets);

        assert!(
            matches!(readings[..], [Some(_), None, Some(_)]),
            "{readings:?}"
        );
    }
}
