//! Tells whether Steam is installed on this machine, so game rows can say so
//! before they hand off to Steam.
//!
//! The probe is read-only: it lists the absolute `PATH` entries for an
//! executable `steam`, and checks whether the Flatpak app directory exists.
//! It runs no process, and never reads Steam's own files.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::scan::is_executable;

/// The Flatpak app ID Steam is published under.
const FLATPAK_ID: &str = "com.valvesoftware.Steam";

/// The system-wide Flatpak installation's app directory.
const SYSTEM_FLATPAK_APPS: &str = "/var/lib/flatpak/app";

/// The per-user Flatpak installation's app directory, under `$HOME`.
const USER_FLATPAK_APPS: &str = ".local/share/flatpak/app";

/// Whether Steam is installed, from this process's `PATH` and `HOME`.
pub fn installed() -> bool {
    let mut flatpak_apps = vec![PathBuf::from(SYSTEM_FLATPAK_APPS)];
    flatpak_apps.extend(
        env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .map(|home| home.join(USER_FLATPAK_APPS)),
    );
    installed_in(env::var_os("PATH").as_deref(), &flatpak_apps)
}

/// Whether an executable `steam` is in an absolute entry of `path`, or
/// [`FLATPAK_ID`] is a directory in one of `flatpak_apps`.
///
/// Relative `PATH` entries are ignored: they name whatever directory the
/// app happens to run from.
fn installed_in(path: Option<&OsStr>, flatpak_apps: &[PathBuf]) -> bool {
    let on_path = path
        .into_iter()
        .flat_map(env::split_paths)
        .filter(|dir| dir.is_absolute())
        .any(|dir| is_executable(&dir.join("steam")));
    on_path
        || flatpak_apps
            .iter()
            .any(|apps| is_dir(&apps.join(FLATPAK_ID)))
}

/// Whether `path` is, or links to, a directory.
fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// A new, empty directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("leteo-steam-{}-{nanos}-{n}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A `steam` file in a new `bin` directory, with `mode`; returns the
        /// directory.
        fn steam_bin(&self, mode: u32) -> PathBuf {
            let bin = self.0.join("bin");
            fs::create_dir_all(&bin).unwrap();
            let steam = bin.join("steam");
            fs::write(&steam, b"#!/bin/sh\n").unwrap();
            fs::set_permissions(&steam, fs::Permissions::from_mode(mode)).unwrap();
            bin
        }

        /// A new, empty Flatpak app directory.
        fn flatpak_apps(&self) -> PathBuf {
            let apps = self.0.join("flatpak/app");
            fs::create_dir_all(&apps).unwrap();
            apps
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `dirs` joined into one `PATH` value.
    fn path_of(dirs: &[&Path]) -> OsString {
        env::join_paths(dirs).unwrap()
    }

    #[test]
    fn an_executable_steam_on_path_is_installed() {
        let scratch = Scratch::new();
        let bin = scratch.steam_bin(0o755);
        let path = path_of(&[Path::new("/nonexistent/leteo-bin"), &bin]);
        assert!(installed_in(Some(&path), &[scratch.flatpak_apps()]));
    }

    #[test]
    fn a_steam_file_nobody_may_execute_is_not_installed() {
        let scratch = Scratch::new();
        let bin = scratch.steam_bin(0o644);
        assert!(!installed_in(
            Some(&path_of(&[&bin])),
            &[scratch.flatpak_apps()]
        ));
    }

    #[test]
    fn a_steam_directory_on_path_is_not_installed() {
        let scratch = Scratch::new();
        let bin = scratch.0.join("bin");
        fs::create_dir_all(bin.join("steam")).unwrap();
        assert!(!installed_in(Some(&path_of(&[&bin])), &[]));
    }

    #[test]
    fn the_flatpak_app_directory_means_installed() {
        let scratch = Scratch::new();
        let apps = scratch.flatpak_apps();
        fs::create_dir(apps.join(FLATPAK_ID)).unwrap();
        let empty = scratch.0.join("empty");
        fs::create_dir(&empty).unwrap();
        let missing = scratch.0.join("no-flatpak");
        assert!(installed_in(Some(&path_of(&[&empty])), &[missing, apps]));
    }

    #[test]
    fn neither_steam_on_path_nor_the_flatpak_app_is_not_installed() {
        let scratch = Scratch::new();
        let empty = scratch.0.join("empty");
        fs::create_dir(&empty).unwrap();
        let apps = scratch.flatpak_apps();
        fs::create_dir(apps.join("org.example.Other")).unwrap();
        assert!(!installed_in(Some(&path_of(&[&empty])), &[apps]));
        assert!(!installed_in(None, &[]));
    }

    #[test]
    fn a_relative_path_entry_is_ignored() {
        let scratch = Scratch::new();
        let bin = scratch.steam_bin(0o755);
        // The same `bin`, named relative to the current directory: up to `/`,
        // then down again.
        let cwd = env::current_dir().unwrap();
        let mut relative: PathBuf = cwd.components().skip(1).map(|_| "..").collect();
        relative.push(bin.strip_prefix("/").unwrap());
        assert!(relative.is_relative());
        assert!(is_executable(&relative.join("steam")));
        assert!(!installed_in(Some(&path_of(&[&relative])), &[]));
    }
}
