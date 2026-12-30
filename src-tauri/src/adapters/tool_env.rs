//! The variables that would make a tool act on another tree than the one
//! Leteo shows.
//!
//! A toolchain manager's uninstall names a version, and a podman prune names
//! nothing, so the tool's own environment decides which tree it acts on. The
//! detectors claim each tool's default directory under home; without these
//! variables the tool uses that directory too.

use std::ffi::OsStr;
use std::path::Path;

/// The variables a run of `program`, a bare name or a path, must not inherit.
/// Empty for every other program: `gio` needs `XDG_DATA_HOME` to find the
/// trash, and `/usr/bin/cargo` may be a rustup proxy that needs
/// `RUSTUP_HOME`, so none of these is dropped for every tool.
pub fn moving_vars(program: &str) -> &'static [&'static str] {
    match Path::new(program).file_name().and_then(OsStr::to_str) {
        Some("rustup") => &["RUSTUP_HOME"],
        Some("mise") => &["MISE_DATA_DIR", "MISE_INSTALLS_DIR", "XDG_DATA_HOME"],
        // asdf before 0.16 and pyenv are bash scripts, and bash sources the
        // file BASH_ENV names, which often sets these again.
        Some("asdf") => &["ASDF_DATA_DIR", "BASH_ENV"],
        Some("pyenv") => &["PYENV_ROOT", "BASH_ENV"],
        // A remote service, by variable or by a containers.conf that sets
        // `remote`, then another storage directory.
        Some("podman") => &[
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
            "CONTAINERS_CONF",
            "CONTAINERS_CONF_OVERRIDE",
            "CONTAINERS_STORAGE_CONF",
            "XDG_DATA_HOME",
        ],
        // Another repository than the one `-C` names.
        Some("git") => &[
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_NAMESPACE",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_known_by_its_name_whatever_its_path() {
        assert_eq!(moving_vars("rustup"), ["RUSTUP_HOME"]);
        assert_eq!(moving_vars("/usr/bin/rustup"), ["RUSTUP_HOME"]);
        assert!(moving_vars("/usr/bin/podman").contains(&"CONTAINER_HOST"));
    }

    #[test]
    fn a_tool_that_needs_its_variables_keeps_them() {
        for program in ["gio", "/usr/bin/cargo", "rm", "/usr/bin/virsh", ""] {
            assert_eq!(moving_vars(program), [""; 0], "{program}");
        }
    }
}
