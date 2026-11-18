//! The parser for what `ccache -k cache_dir` prints: one line, the cache
//! directory ccache resolved from `CCACHE_DIR` and its config files.
//!
//! The [ccache detector](crate::detectors::cpp::CCACHE) reads it from
//! [`HostContext::tool_paths`](crate::domain::HostContext::tool_paths), under
//! [`CCACHE_DIR`](crate::domain::CCACHE_DIR).

use std::path::PathBuf;

/// The path `ccache -k cache_dir` printed, without its one trailing newline.
///
/// Read by [`go_env::path`](super::go_env::path)'s rules: `None` unless the
/// output is one non-empty line holding an absolute path with no `..`
/// component and no character a Step's display would escape.
pub fn cache_dir(stdout: &str) -> Option<PathBuf> {
    super::go_env::path(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shape `ccache -k cache_dir` prints.
    const CACHE_DIR: &str = include_str!("fixtures/ccache-k-cache-dir.txt");

    #[test]
    fn the_fixture_gives_the_reported_path() {
        assert_eq!(
            cache_dir(CACHE_DIR),
            Some(PathBuf::from("/home/ana/.cache/ccache"))
        );
    }

    #[test]
    fn anything_but_one_absolute_line_gives_none() {
        for stdout in [
            "",
            "\n",
            ".ccache\n",
            "~/.ccache\n",
            "/home/ana/../bea/.ccache\n",
            "/home/ana/.cache/ccache\n/tmp\n",
            "/home/ana/\u{7}ccache\n",
        ] {
            assert_eq!(cache_dir(stdout), None, "{stdout:?}");
        }
    }
}
