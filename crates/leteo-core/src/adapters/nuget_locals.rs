//! The parser for what `dotnet nuget locals global-packages --list` prints:
//! one line, `global-packages: <path>/`, the global packages folder NuGet
//! resolved from `NUGET_PACKAGES` and its `NuGet.Config` files.
//!
//! The [NuGet detector](crate::detectors::dotnet::NUGET) reads it from
//! [`HostContext::tool_paths`](crate::domain::HostContext::tool_paths), under
//! [`NUGET_PACKAGES`](crate::domain::NUGET_PACKAGES).

use std::path::PathBuf;

/// The label NuGet prints before the folder.
const PREFIX: &str = "global-packages: ";

/// The folder `dotnet nuget locals global-packages --list` printed, without
/// its label, its one trailing `/` and its one trailing newline.
///
/// `None` unless the output is one line starting with `global-packages: `
/// whose rest passes [`go_env::path`](super::go_env::path)'s rules: an
/// absolute path with no `..` component and no character a Step's display
/// would escape.
pub fn global_packages(stdout: &str) -> Option<PathBuf> {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    let rest = line.strip_prefix(PREFIX)?;
    super::go_env::path(rest.strip_suffix('/').unwrap_or(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written in the shape `dotnet nuget locals global-packages --list`
    // prints.
    const LIST: &str = include_str!("fixtures/nuget-locals-global-packages.txt");

    #[test]
    fn the_fixture_gives_the_reported_folder_without_its_slash() {
        assert_eq!(
            global_packages(LIST),
            Some(PathBuf::from("/home/ana/.nuget/packages"))
        );
    }

    #[test]
    fn a_folder_without_a_slash_or_newline_is_read() {
        assert_eq!(
            global_packages("global-packages: /data/nuget"),
            Some(PathBuf::from("/data/nuget"))
        );
    }

    #[test]
    fn anything_but_one_labelled_absolute_line_gives_none() {
        for stdout in [
            "",
            "\n",
            "global-packages: \n",
            "global-packages: /\n",
            "/home/ana/.nuget/packages/\n",
            "http-cache: /home/ana/.local/share/NuGet/http-cache/\n",
            "global-packages: .nuget/packages/\n",
            "global-packages: /home/ana/../bea/.nuget/packages/\n",
            "global-packages: /home/ana/.nuget/packages/\nhttp-cache: /tmp/\n",
            "global-packages: /home/ana/\u{202E}nuget/\n",
        ] {
            assert_eq!(global_packages(stdout), None, "{stdout:?}");
        }
    }
}
