//! The parser for what `go env GOCACHE` or `go env GOMODCACHE` prints: one
//! line, the directory go resolved for that variable.
//!
//! The Go [build cache](crate::detectors::go_build::DETECTOR) and
//! [module cache](crate::detectors::go_mod::DETECTOR) detectors read it from
//! [`HostContext::tool_paths`](crate::domain::HostContext::tool_paths), under
//! [`GO_BUILD_CACHE`](crate::domain::GO_BUILD_CACHE) and
//! [`GO_MOD_CACHE`](crate::domain::GO_MOD_CACHE).

use std::path::{Component, Path, PathBuf};

use crate::domain::is_unsafe_display_char;

/// The path `go env <VAR>` printed, without its one trailing newline.
///
/// `None` unless the output is one non-empty line holding an absolute path
/// with no `..` component and no control, invisible or bidi formatting
/// character, the ones a Step's display would escape: empty output,
/// `off` (what `GOCACHE=off` prints), a relative path or several lines give
/// `None`, never a guess.
pub fn path(stdout: &str) -> Option<PathBuf> {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    if line.is_empty() || line.contains('\n') || line.chars().any(is_unsafe_display_char) {
        return None;
    }
    let path = Path::new(line);
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    Some(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shape `go env <VAR>` prints.
    const GOCACHE: &str = include_str!("fixtures/go-env-gocache.txt");
    const GOMODCACHE: &str = include_str!("fixtures/go-env-gomodcache.txt");
    const GOCACHE_OFF: &str = include_str!("fixtures/go-env-gocache-off.txt");

    #[test]
    fn the_fixtures_give_the_reported_paths() {
        assert_eq!(
            path(GOCACHE),
            Some(PathBuf::from("/home/ana/.cache/go-build"))
        );
        assert_eq!(
            path(GOMODCACHE),
            Some(PathBuf::from("/home/ana/go/pkg/mod"))
        );
    }

    #[test]
    fn a_disabled_build_cache_gives_none() {
        assert_eq!(path(GOCACHE_OFF), None);
    }

    #[test]
    fn a_line_without_a_newline_is_read() {
        assert_eq!(
            path("/data/go-build"),
            Some(PathBuf::from("/data/go-build"))
        );
    }

    #[test]
    fn anything_but_one_absolute_line_gives_none() {
        for stdout in [
            "",
            "\n",
            "\n\n",
            "go/pkg/mod\n",
            "~/go/pkg/mod\n",
            "/home/ana/../bea/go/pkg/mod\n",
            "/home/ana/go/pkg/mod\n/tmp\n",
            "/home/ana/go/pkg/mod\n\n",
            "/home/ana/go/pkg/mod\r\n",
            "/home/ana/\u{202E}dom\n",
        ] {
            assert_eq!(path(stdout), None, "{stdout:?}");
        }
    }
}
