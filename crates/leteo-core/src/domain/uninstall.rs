//! Whether a toolchain manager's uninstall command removes exactly one
//! version directory.
//!
//! `rustup`, `mise`, `asdf` and `pyenv` take a version's name, not its path,
//! and read some names as another version. The detectors offer the command,
//! and the Plan runs it, only when [`uninstalls_exactly`] says the name can
//! mean nothing but the directory shown; any other version is removed as a
//! tree.

use std::path::{Component, Path};

use super::canonical_tool;

/// The toolchain managers [`uninstalls_exactly`] knows, by program name.
pub(crate) const TOOLCHAIN_MANAGERS: &[&str] = &["rustup", "mise", "asdf", "pyenv"];

/// The tools whose mise uninstall reaches outside the version's directory:
/// `rust` runs `rustup toolchain uninstall`, and `dotnet` can remove an SDK
/// from a root its versions share.
const MISE_SHARED_TOOLS: &[&str] = &["rust", "dotnet"];

/// Whether `argv` is the uninstall command of one of [`TOOLCHAIN_MANAGERS`]
/// and removes the version directory `path`, and no other, when the manager
/// keeps its default data directory under `home`:
///
/// - `rustup toolchain uninstall <name>` at `~/.rustup/toolchains/<name>`,
///   where `<name>` spells out its host (`-unknown-linux-<env>`). rustup
///   completes a shorter one, so `stable` would remove
///   `stable-x86_64-unknown-linux-gnu`;
/// - `mise uninstall <tool>@<version>` at
///   `~/.local/share/mise/installs/<tool>/<version>`, where `<tool>` is plain
///   letters, digits and `_`, is no alias (`nodejs` would remove `node`'s
///   version) and is not one of [`MISE_SHARED_TOOLS`]. mise also matches a
///   version by prefix, but refuses to run without `--all` when more than one
///   matches, so while the exact directory is there it removes that one or
///   nothing;
/// - `asdf uninstall <plugin> <version>` at
///   `~/.asdf/installs/<plugin>/<version>`;
/// - `pyenv uninstall -f <version>` at `~/.pyenv/versions/<version>`.
///
/// A mise or asdf `<version>` is letters, digits, `.`, `_`, `+` and `-`, with
/// at least one digit, so it is never a keyword such as `latest` nor a
/// `ref:` or `path:`. No name is empty or starts with `-` or `.`. The
/// environment that would move the data directory is the Run's to remove.
pub(crate) fn uninstalls_exactly(argv: &[String], path: &Path, home: &Path) -> bool {
    let Ok(below_home) = path.strip_prefix(home) else {
        return false;
    };
    let Some(dirs) = below_home
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<&str>>>()
    else {
        return false;
    };
    let Some((program, args)) = argv.split_first() else {
        return false;
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match (program, args.as_slice(), dirs.as_slice()) {
        ("rustup", ["toolchain", "uninstall", name], [".rustup", "toolchains", dir]) => {
            name == dir && is_plain(name) && names_its_host(name)
        }
        ("mise", ["uninstall", spec], [".local", "share", "mise", "installs", tool, version]) => {
            *spec == format!("{tool}@{version}") && is_mise_tool(tool) && is_version(version)
        }
        ("asdf", ["uninstall", plugin, version], [".asdf", "installs", dir, version_dir]) => {
            plugin == dir && version == version_dir && is_plain(plugin) && is_version(version)
        }
        ("pyenv", ["uninstall", "-f", version], [".pyenv", "versions", dir]) => {
            version == dir && is_plain(version)
        }
        _ => false,
    }
}

/// Whether `name` is not empty and cannot be read as an option or a hidden
/// file.
fn is_plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['-', '.'])
}

/// Whether a rustup toolchain name spells out its host, so rustup has nothing
/// to complete it with.
fn names_its_host(name: &str) -> bool {
    name.split_once("-unknown-linux-")
        .is_some_and(|(before, env)| !before.is_empty() && !env.is_empty())
}

/// Whether `mise uninstall <tool>@…` acts on `tool`'s own directory alone.
fn is_mise_tool(tool: &str) -> bool {
    !tool.is_empty()
        && tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && canonical_tool(tool) == tool
        && !MISE_SHARED_TOOLS.contains(&tool)
}

/// Whether mise and asdf read `version` as an installed version's name.
fn is_version(version: &str) -> bool {
    is_plain(version)
        && version.chars().any(|c| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/ana";
    const GNU: &str = "stable-x86_64-unknown-linux-gnu";

    fn exact(argv: &[&str], path: &str) -> bool {
        let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        uninstalls_exactly(&argv, Path::new(path), Path::new(HOME))
    }

    fn rustup(name: &str) -> bool {
        exact(
            &["rustup", "toolchain", "uninstall", name],
            &format!("{HOME}/.rustup/toolchains/{name}"),
        )
    }

    fn mise(tool: &str, version: &str) -> bool {
        exact(
            &["mise", "uninstall", &format!("{tool}@{version}")],
            &format!("{HOME}/.local/share/mise/installs/{tool}/{version}"),
        )
    }

    fn asdf(plugin: &str, version: &str) -> bool {
        exact(
            &["asdf", "uninstall", plugin, version],
            &format!("{HOME}/.asdf/installs/{plugin}/{version}"),
        )
    }

    fn pyenv(version: &str) -> bool {
        exact(
            &["pyenv", "uninstall", "-f", version],
            &format!("{HOME}/.pyenv/versions/{version}"),
        )
    }

    #[test]
    fn a_name_that_can_only_mean_the_shown_directory_is_exact() {
        assert!(rustup(GNU));
        assert!(rustup("nightly-2026-01-02-aarch64-unknown-linux-musl"));
        assert!(mise("node", "20.11.0"));
        assert!(mise("java", "temurin-21.0.2+13.0.LTS"));
        assert!(asdf("nodejs", "20.11.0"));
        assert!(asdf("golang-custom", "1.22"));
        assert!(pyenv("3.11.9"));
        assert!(pyenv("pypy3.10-7.3.15"));
    }

    #[test]
    fn a_rustup_name_without_its_whole_host_is_not_exact() {
        // rustup completes each of these with the host's own tuple, so it
        // would remove another toolchain than the directory named so.
        for name in [
            "stable",
            "1.75",
            "nightly-2026-01-02",
            "nightly-x86_64",
            "beta-x86_64-unknown-linux",
            "beta-x86_64-unknown-linux-",
        ] {
            assert!(!rustup(name), "{name}");
        }
    }

    #[test]
    fn a_mise_alias_or_shared_tool_is_not_exact() {
        for tool in [
            "nodejs",
            "golang",
            "rust",
            "dotnet",
            "npm-prettier",
            "ubi:x",
            "node[a=b]",
            "",
        ] {
            assert!(!mise(tool, "1.0.0"), "{tool}");
        }
    }

    #[test]
    fn a_version_keyword_scheme_or_option_is_not_exact() {
        for version in [
            "latest", "system", "ref:v1", "path:x1", "-1", ".1", "", "1@2", "1 2",
        ] {
            assert!(!mise("node", version), "mise {version}");
            assert!(!asdf("nodejs", version), "asdf {version}");
        }
        for version in ["-3.11", ".3.11", ""] {
            assert!(!pyenv(version), "pyenv {version}");
        }
        assert!(!asdf("-nodejs", "20.11.0"));
    }

    #[test]
    fn another_path_than_the_one_the_command_removes_is_not_exact() {
        let node = "/home/ana/.local/share/mise/installs/node/20.11.0";
        let cases: [(&[&str], &str); 10] = [
            (&["mise", "uninstall", "node@20.11"], node),
            (&["mise", "uninstall", "go@20.11.0"], node),
            (&["mise", "uninstall", "node"], node),
            (&["mise", "uninstall", "--all", "node@20.11.0"], node),
            (
                &["mise", "uninstall", "node@20.11.0"],
                "/home/ana/.local/share/mise/installs/node",
            ),
            (
                &["mise", "uninstall", "node@20.11.0"],
                "/srv/mise/installs/node/20.11.0",
            ),
            (
                &["mise", "uninstall", "node@20.11.0"],
                "/home/ana/mise/installs/node/20.11.0",
            ),
            (
                &["asdf", "uninstall", "python", "3.11.9"],
                "/home/ana/.asdf/installs/nodejs/3.11.9",
            ),
            (
                &["pyenv", "uninstall", "3.11.9"],
                "/home/ana/.pyenv/versions/3.11.9",
            ),
            (
                &["pyenv", "uninstall", "-f", "3.11.9"],
                "/home/ana/.pyenv/versions/../3.11.9",
            ),
        ];
        for (argv, path) in cases {
            assert!(!exact(argv, path), "{argv:?} at {path}");
        }
        assert!(!exact(&[], node));
        assert!(!exact(&["rm", "-rf", node], node));
    }
}
