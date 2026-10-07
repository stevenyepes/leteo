//! The parser for `pacman -Qdtq`: the names of the installed packages that
//! were pulled in as dependencies and that nothing needs any more.

use std::collections::BTreeSet;

/// Parses the whole output of `pacman -Qdtq` into the set of orphan names.
///
/// Each line is one package name, trimmed. Blank and whitespace-only lines
/// are skipped, so empty output gives an empty set. Names are not checked
/// here: the caller compares them with the names it was asked to remove.
pub fn orphans(qdtq: &str) -> BTreeSet<String> {
    qdtq.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn orphans_reads_one_name_per_line() {
        assert_eq!(
            orphans("libfoo\npython-bar\nlib32-gcc-libs"),
            names(&["libfoo", "python-bar", "lib32-gcc-libs"])
        );
    }

    #[test]
    fn orphans_keeps_names_with_plus_at_and_dot() {
        let cases = [
            ("gtk+\n", names(&["gtk+"])),
            ("foo@1.2_x\n", names(&["foo@1.2_x"])),
            ("python3.12-bar\n", names(&["python3.12-bar"])),
        ];
        for (case, expected) in cases {
            assert_eq!(orphans(case), expected, "{case:?}");
        }
    }

    #[test]
    fn orphans_ignores_a_trailing_newline() {
        assert_eq!(orphans("libfoo\nlibbar\n"), names(&["libfoo", "libbar"]));
    }

    #[test]
    fn orphans_ignores_blank_lines() {
        let cases = [
            "libfoo\n\nlibbar\n",
            "\nlibfoo\nlibbar",
            "libfoo\n   \n\t\nlibbar\n",
            "  libfoo  \nlibbar\r\n",
        ];
        for case in cases {
            assert_eq!(orphans(case), names(&["libfoo", "libbar"]), "{case:?}");
        }
    }

    #[test]
    fn orphans_of_empty_output_is_empty() {
        for case in ["", "\n", "  \n\t\n"] {
            assert_eq!(orphans(case), BTreeSet::new(), "{case:?}");
        }
    }
}
