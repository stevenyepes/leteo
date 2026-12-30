//! Reads each version manager's global default from its own files (D230).
//!
//! It only reads: what a file's text pins is `leteo_core`'s to parse. Every
//! read fails closed. A default that could not be read whole and as it is
//! leaves its manager `None` in [`ToolchainDefaults`], so none of that
//! manager's versions is flagged unpinned. That covers a file or a directory
//! above it that is a symlink (config files are often links into a dotfiles
//! checkout, and a Scan follows none), one that is not a regular file, holds
//! [`MAX_READ_BYTES`] or more, is not UTF-8, cannot be opened, or is under one
//! of the user's excluded paths.
//!
//! A file that does not exist is read as "no default", since each manager then
//! has none among the versions it installed: rustup and asdf report that no
//! version is set, nvm leaves `node` to the system, pyenv uses `system`, and a
//! mise or SDKMAN! with no default activates nothing. The managers that take a
//! default from more than one file have every one of them read.

use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use leteo_core::adapters::pins::{mise_toml, nvmrc, python_version, tool_versions};
use leteo_core::adapters::toolchain_defaults::{rustup_overrides, rustup_settings, sdkman_current};
use leteo_core::domain::{is_excluded, Pin, ToolchainDefaults, MAX_READ_BYTES};

use super::evidence::{read_bounded, Part};

/// Where the managers keep their machine-wide settings.
const ETC: &str = "/etc";

/// A default that exists, or may, but could not be read.
#[derive(Debug, PartialEq, Eq)]
struct Unread;

/// Each manager's global default, from its files under `home` and `/etc`,
/// never reading one at or under an `excluded` path.
///
/// A `home` that is not absolute gives nothing read: its files would be looked
/// up in the working directory.
pub(super) fn read(home: &Path, excluded: &[PathBuf]) -> ToolchainDefaults {
    read_from(home, Path::new(ETC), excluded)
}

/// [`read`] with the machine-wide settings' directory passed in, so a test
/// can write them.
fn read_from(home: &Path, etc: &Path, excluded: &[PathBuf]) -> ToolchainDefaults {
    if !home.is_absolute() {
        return ToolchainDefaults::default();
    }
    let files = Files { excluded };
    let under_home = |rel: &str, parse: fn(&str) -> Vec<Pin>| {
        files
            .text(home, Path::new(rel))
            .map(|text| text.as_deref().map(parse).unwrap_or_default())
            .ok()
    };
    ToolchainDefaults {
        mise: files.mise(home, etc).ok(),
        asdf: under_home(".tool-versions", tool_versions::parse),
        nvm: under_home(".nvm/alias/default", nvmrc::parse),
        pyenv: under_home(".pyenv/version", python_version::parse),
        sdkman: files.sdkman(home).ok(),
        rustup: files.rustup(home, etc).ok(),
    }
}

/// The reads, bounded by the user's excluded paths.
struct Files<'a> {
    excluded: &'a [PathBuf],
}

impl Files<'_> {
    /// The `lstat` of `base/rel`: `None` when it, or a directory above it
    /// below `base`, does not exist. Every directory between them must be a
    /// real one, so nothing is read through a symlink and a dangling one is
    /// never taken for an absent file.
    fn lstat(&self, base: &Path, rel: &Path) -> Result<Option<Metadata>, Unread> {
        let mut path = base.to_path_buf();
        let mut parts = rel.iter().peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if is_excluded(&path, self.excluded) {
                return Err(Unread);
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if parts.peek().is_none() => return Ok(Some(meta)),
                Ok(meta) if meta.is_dir() => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Ok(_) | Err(_) => return Err(Unread),
            }
        }
        Err(Unread)
    }

    /// The whole text of the regular file `base/rel`, without a leading byte
    /// order mark; `None` when it does not exist.
    fn text(&self, base: &Path, rel: &Path) -> Result<Option<String>, Unread> {
        let Some(meta) = self.lstat(base, rel)? else {
            return Ok(None);
        };
        if !meta.is_file() {
            return Err(Unread);
        }
        let text = read_bounded(&base.join(rel), Part::Head).map_err(|_| Unread)?;
        // At the bound it may have been cut short; the mark counts too.
        if text.len() >= MAX_READ_BYTES || text.contains(char::REPLACEMENT_CHARACTER) {
            return Err(Unread);
        }
        Ok(Some(match text.strip_prefix('\u{FEFF}') {
            Some(rest) => rest.to_owned(),
            None => text,
        }))
    }

    /// The names in the directory `base/rel`; empty when it does not exist.
    fn names(&self, base: &Path, rel: &Path) -> Result<Vec<OsString>, Unread> {
        match self.lstat(base, rel)? {
            None => return Ok(Vec::new()),
            Some(meta) if !meta.is_dir() => return Err(Unread),
            Some(_) => {}
        }
        fs::read_dir(base.join(rel))
            .and_then(|entries| entries.map(|e| e.map(|e| e.file_name())).collect())
            .map_err(|_| Unread)
    }

    /// mise's: the `[tools]` of every global config it may merge, which are
    /// each `.toml` in `~/.config/mise` and `/etc/mise` (`config.toml`,
    /// `config.local.toml`, an environment's) and in a `conf.d` inside them.
    /// Which one wins is not worked out: each keeps its versions.
    fn mise(&self, home: &Path, etc: &Path) -> Result<Vec<Pin>, Unread> {
        let mut pins = Vec::new();
        for (base, dir) in [(home, ".config/mise"), (etc, "mise")] {
            let dir = Path::new(dir);
            for dir in [dir.to_path_buf(), dir.join("conf.d")] {
                for name in self.names(base, &dir)? {
                    let file = dir.join(name);
                    if file.extension() != Some(OsStr::new("toml")) {
                        continue;
                    }
                    if let Some(text) = self.text(base, &file)? {
                        pins.extend(mise_toml::parse(&text));
                    }
                }
            }
        }
        Ok(pins)
    }

    /// rustup's: the default in `~/.rustup/settings.toml`, or the machine's in
    /// `/etc/rustup/settings.toml` when the user set none, and the toolchain
    /// of each directory override, which no file in that project names.
    fn rustup(&self, home: &Path, etc: &Path) -> Result<Vec<Pin>, Unread> {
        let text = self
            .text(home, Path::new(".rustup/settings.toml"))?
            .unwrap_or_default();
        let mut pins = rustup_settings(&text);
        if pins.is_empty() {
            if let Some(text) = self.text(etc, Path::new("rustup/settings.toml"))? {
                pins = rustup_settings(&text);
            }
        }
        pins.extend(rustup_overrides(&text));
        Ok(pins)
    }

    /// SDKMAN!'s: the link text of each candidate's `current`, never followed.
    /// A candidate with none has no default; one whose `current` is not a
    /// symlink, or whose text is not UTF-8, has an unknown one.
    fn sdkman(&self, home: &Path) -> Result<Vec<Pin>, Unread> {
        let candidates = Path::new(".sdkman/candidates");
        let mut pins = Vec::new();
        for name in self.names(home, candidates)? {
            // The walk names no toolchain under a name that is not UTF-8.
            let Some(candidate) = name.to_str() else {
                continue;
            };
            let dir = candidates.join(candidate);
            if !self.lstat(home, &dir)?.is_some_and(|meta| meta.is_dir()) {
                continue;
            }
            let current = dir.join("current");
            let Some(meta) = self.lstat(home, &current)? else {
                continue;
            };
            // An empty link text parses to the candidate's unknown pin.
            let text = if meta.is_symlink() {
                fs::read_link(home.join(&current)).map_err(|_| Unread)?
            } else {
                PathBuf::new()
            };
            pins.extend(sdkman_current(candidate, text.to_str().unwrap_or_default()));
        }
        Ok(pins)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A new, empty home under the temp dir. Fixtures are never deleted.
    fn fixture() -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let name = format!("leteo-defaults-{}-{nanos}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, contents: impl AsRef<[u8]>) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    /// The defaults under `home`, with `home/etc` as `/etc`.
    fn read_in(home: &Path) -> ToolchainDefaults {
        read_from(home, &home.join("etc"), &[])
    }

    fn version(tool: &str, version: &str) -> Pin {
        Pin::Version {
            tool: tool.into(),
            version: version.into(),
        }
    }

    /// Each manager's file, relative to home, with a default in it.
    const FILES: [(&str, &str); 5] = [
        (".config/mise/config.toml", "[tools]\nnode = \"20\"\n"),
        (".tool-versions", "nodejs 20.11.0\n"),
        (".nvm/alias/default", "20\n"),
        (".pyenv/version", "3.12.1\n"),
        (".rustup/settings.toml", "default_toolchain = \"stable\"\n"),
    ];

    /// What was read for the manager whose file is `FILES[n]`.
    fn nth(defaults: ToolchainDefaults, n: usize) -> Option<Vec<Pin>> {
        let ToolchainDefaults {
            mise,
            asdf,
            nvm,
            pyenv,
            rustup,
            ..
        } = defaults;
        [mise, asdf, nvm, pyenv, rustup].into_iter().nth(n).unwrap()
    }

    #[test]
    fn a_home_with_no_manager_files_has_no_defaults_and_all_are_read() {
        let none = Some(Vec::new());
        assert_eq!(
            read_in(&fixture()),
            ToolchainDefaults {
                mise: none.clone(),
                asdf: none.clone(),
                nvm: none.clone(),
                pyenv: none.clone(),
                sdkman: none.clone(),
                rustup: none,
            }
        );
    }

    #[test]
    fn each_managers_default_is_read_from_its_file() {
        let home = fixture();
        for (file, text) in FILES {
            // A byte order mark in front changes nothing.
            write(&home.join(file), format!("\u{FEFF}{text}"));
        }
        let java = home.join(".sdkman/candidates/java");
        fs::create_dir_all(java.join("21.0.2-tem")).unwrap();
        symlink(java.join("21.0.2-tem"), java.join("current")).unwrap();
        fs::create_dir_all(home.join(".sdkman/candidates/gradle/8.5")).unwrap();
        assert_eq!(
            read_in(&home),
            ToolchainDefaults {
                mise: Some(vec![version("node", "20")]),
                asdf: Some(vec![version("node", "20.11.0")]),
                nvm: Some(vec![version("node", "20")]),
                pyenv: Some(vec![version("python", "3.12.1")]),
                sdkman: Some(vec![version("java", "21.0.2-tem")]),
                rustup: Some(vec![version("rust", "stable")]),
            }
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_as_it_is_leaves_its_manager_unread() {
        type Break = fn(&Path, &str);
        let breaks: [(&str, Break); 7] = [
            ("a symlink", |path, text| {
                let real = path.with_file_name("real");
                write(&real, text);
                symlink(real, path).unwrap();
            }),
            ("a dangling symlink", |path, _| {
                symlink("nowhere", path).unwrap();
            }),
            ("a directory", |path, _| fs::create_dir(path).unwrap()),
            ("over the bound", |path, text| {
                write(path, format!("{text}{}", "#\n".repeat(MAX_READ_BYTES)));
            }),
            ("exactly the bound", |path, text| {
                let padding = "#".repeat(MAX_READ_BYTES - text.len());
                write(path, format!("{text}{padding}"));
            }),
            ("not UTF-8", |path, text| {
                write(path, [text.as_bytes(), b"# \xff\n"].concat());
            }),
            ("unreadable", |path, text| {
                write(path, text);
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            }),
        ];
        for (what, apply) in breaks {
            for (n, (file, text)) in FILES.into_iter().enumerate() {
                let home = fixture();
                let path = home.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                apply(&path, text);
                if what == "unreadable" && fs::read(&path).is_ok() {
                    continue; // Running as root.
                }
                assert_eq!(nth(read_in(&home), n), None, "{file}: {what}");
            }
        }
    }

    #[test]
    fn a_symlinked_or_unlistable_directory_above_a_file_leaves_it_unread() {
        for target in ["dotfiles", "gone"] {
            let home = fixture();
            write(&home.join("dotfiles/mise/config.toml"), FILES[0].1);
            write(&home.join("dotfiles/version"), FILES[3].1);
            symlink(home.join(target), home.join(".config")).unwrap();
            symlink(home.join(target), home.join(".pyenv")).unwrap();
            symlink(home.join(target), home.join(".sdkman")).unwrap();
            let defaults = read_in(&home);
            assert_eq!(defaults.mise, None, "{target}");
            assert_eq!(defaults.pyenv, None, "{target}");
            assert_eq!(defaults.sdkman, None, "{target}");
            assert_eq!(defaults.nvm, Some(Vec::new()), "{target}");
        }
    }

    #[test]
    fn a_malformed_file_is_an_unknown_pin_not_an_absent_default() {
        let home = fixture();
        write(&home.join(".rustup/settings.toml"), "default_toolchain = 3");
        write(&home.join(".config/mise/config.toml"), "[tools]\nnode = 3");
        let unknown = |tool: &str| {
            Some(vec![Pin::Unknown {
                tool: Some(tool.into()),
            }])
        };
        let defaults = read_in(&home);
        assert_eq!(defaults.rustup, unknown("rust"));
        assert_eq!(defaults.mise, unknown("node"));
    }

    #[test]
    fn every_global_mise_config_counts_and_one_unread_leaves_mise_unread() {
        let home = fixture();
        let tool = |name: &str, v: &str| format!("[tools]\n{name} = \"{v}\"\n");
        write(
            &home.join(".config/mise/config.local.toml"),
            tool("go", "1.22"),
        );
        write(&home.join(".config/mise/conf.d/a.toml"), tool("node", "20"));
        write(&home.join(".config/mise/notes.txt"), "not read");
        write(&home.join("etc/mise/config.toml"), tool("python", "3.12"));
        assert_eq!(
            read_in(&home).mise,
            Some(vec![
                version("go", "1.22"),
                version("node", "20"),
                version("python", "3.12"),
            ])
        );
        symlink("a.toml", home.join(".config/mise/conf.d/b.toml")).unwrap();
        assert_eq!(read_in(&home).mise, None);
    }

    #[test]
    fn rustup_falls_back_to_the_machines_default_and_keeps_overrides() {
        let home = fixture();
        let etc = home.join("etc/rustup/settings.toml");
        write(&etc, "default_toolchain = \"beta\"");
        assert_eq!(read_in(&home).rustup, Some(vec![version("rust", "beta")]));
        let user = home.join(".rustup/settings.toml");
        write(&user, "[overrides]\n\"/p\" = \"nightly\"\n");
        assert_eq!(
            read_in(&home).rustup,
            Some(vec![version("rust", "beta"), version("rust", "nightly")])
        );
        write(&user, "default_toolchain = \"stable\"");
        assert_eq!(read_in(&home).rustup, Some(vec![version("rust", "stable")]));
    }

    #[test]
    fn sdkmans_current_is_read_as_link_text_and_never_followed() {
        let home = fixture();
        let candidates = home.join(".sdkman/candidates");
        for name in ["java", "maven", "scala"] {
            fs::create_dir_all(candidates.join(name)).unwrap();
        }
        symlink("21-gone", candidates.join("java/current")).unwrap();
        fs::create_dir(candidates.join("maven/current")).unwrap();
        assert_eq!(
            read_in(&home).sdkman.map(|mut pins| {
                pins.sort();
                pins
            }),
            Some(vec![
                version("java", "21-gone"),
                Pin::Unknown {
                    tool: Some("maven".into())
                },
            ])
        );
    }

    #[test]
    fn an_excluded_file_is_not_read_and_a_relative_home_reads_nothing() {
        let home = fixture();
        write(&home.join(".pyenv/version"), "3.12.1");
        let excluded = [home.join(".pyenv")];
        let defaults = read_from(&home, &home.join("etc"), &excluded);
        assert_eq!(defaults.pyenv, None);
        assert_eq!(defaults.nvm, Some(Vec::new()));
        assert_eq!(read(Path::new(""), &[]), ToolchainDefaults::default());
    }
}
