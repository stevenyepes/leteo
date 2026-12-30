//! The parser for what `yarn --version` prints: one line, the version.
//!
//! The [yarn detector](crate::detectors::yarn::DETECTOR) cleans with `yarn
//! cache clean --cache-folder <dir>`, which only yarn 1 takes: from yarn 2 on
//! there is no such flag, and no `yarn cache dir` either.

/// Whether `stdout`, what `yarn --version` printed, is one line naming a
/// yarn 1 version, such as `1.22.22`. Anything else, `4.5.0`, a warning
/// before the version or an empty output, is `false`, never a guess.
pub fn is_classic(stdout: &str) -> bool {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    let mut parts = line.splitn(3, '.');
    let number = |part: Option<&str>| {
        part.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    !line.contains(char::is_whitespace)
        && parts.next() == Some("1")
        && number(parts.next())
        && parts.next().is_some_and(|patch| !patch.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_yarn_1_version_is_classic() {
        assert!(is_classic("1.22.22\n"));
        assert!(is_classic("1.23.0-20240101.1\n"));
        for stdout in [
            "",
            "\n",
            "1\n",
            "1.\n",
            "10.1.0\n",
            "2.4.3\n",
            "4.5.0\n",
            "v1.22.22\n",
            "warning: old\n1.22.22\n",
            "1.22.22\nmore\n",
        ] {
            assert!(!is_classic(stdout), "{stdout:?}");
        }
    }
}
