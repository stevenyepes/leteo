//! The reader for what `coredumpctl list --no-pager` prints.
//!
//! The coredump [detector](crate::detectors::coredump::DETECTOR) probes it
//! only for a count: the size of the dumps comes from the walk of
//! `/var/lib/systemd/coredump`. coredumpctl reads the journal, so a failed run
//! is classified by [`journalctl::is_permission_denied`](super::journalctl::is_permission_denied).

/// The number of core dumps listed: the non-empty lines, not counting the
/// header line (the first, which starts with `TIME`).
pub fn count_listing(stdout: &str) -> u64 {
    let mut lines = stdout.lines().filter(|line| !line.trim().is_empty());
    let mut count = 0;
    if let Some(first) = lines.next() {
        if !first.trim_start().starts_with("TIME") {
            count += 1;
        }
    }
    count + lines.count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shape coredumpctl prints, sanitised.
    const LIST: &str = include_str!("fixtures/coredumpctl-list.txt");

    #[test]
    fn the_fixture_lists_three_dumps() {
        assert_eq!(count_listing(LIST), 3);
    }

    #[test]
    fn nothing_or_a_header_alone_lists_none() {
        assert_eq!(count_listing(""), 0);
        assert_eq!(count_listing("\n\n"), 0);
        let header = LIST.lines().next().expect("a header");
        assert_eq!(count_listing(header), 0);
        assert_eq!(count_listing(&format!("{header}\n\n")), 0);
    }

    #[test]
    fn a_listing_without_a_header_counts_every_row() {
        let rows: Vec<&str> = LIST.lines().skip(1).collect();
        assert_eq!(count_listing(&rows.join("\n")), 3);
    }
}
