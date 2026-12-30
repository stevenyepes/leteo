use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// How many bytes of a file a Scan reads, 64 KiB: the first bytes of each file
/// the walker reads into [`DirEvidence::contents`], and the tail of a gitdir's
/// `logs/HEAD`. Enough for every signature a detector checks; `CACHEDIR.TAG`
/// needs 43.
///
/// It is the single read bound: `src-tauri` defines no second one.
pub const MAX_READ_BYTES: usize = 65_536;

/// The [`HostContext::tool_paths`] key for the pnpm content-addressable
/// store, as `pnpm store path` reports it.
pub const PNPM_STORE: &str = "pnpm-store";

/// The [`HostContext::tool_paths`] key for the yarn cache folder, as `yarn
/// cache dir` reports it.
pub const YARN_CACHE: &str = "yarn-cache";

/// The [`HostContext::tool_paths`] key for the uv cache directory, as `uv
/// cache dir` reports it.
pub const UV_CACHE: &str = "uv-cache";

/// The [`HostContext::tool_paths`] key for the pip cache directory, as `pip
/// cache dir` reports it.
pub const PIP_CACHE: &str = "pip-cache";

/// The [`HostContext::tool_paths`] key for the poetry cache directory, as
/// `poetry config cache-dir` reports it.
pub const POETRY_CACHE: &str = "poetry-cache";
/// The [`HostContext::tool_paths`] key for the Go build cache, as `go env
/// GOCACHE` reports it.
pub const GO_BUILD_CACHE: &str = "go-build-cache";

/// The [`HostContext::tool_paths`] key for the Go module cache, as `go env
/// GOMODCACHE` reports it.
pub const GO_MOD_CACHE: &str = "go-mod-cache";

/// The [`HostContext::tool_paths`] key for the NuGet global packages folder,
/// as `dotnet nuget locals global-packages --list` reports it.
pub const NUGET_PACKAGES: &str = "nuget-packages";

/// The [`HostContext::tool_paths`] key for the ccache cache directory, as
/// `ccache -k cache_dir` reports it.
pub const CCACHE_DIR: &str = "ccache-dir";

/// The [`HostContext::tool_paths`] key for the RubyGems user-install
/// directory, as `gem env user_gemhome` reports it: one Ruby ABI dir such as
/// `~/.local/share/gem/ruby/3.3.0`.
pub const GEM_USER_DIR: &str = "gem-user-dir";

/// The [`HostContext::tool_paths`] key for the Composer cache directory, as
/// `composer config --global cache-dir` reports it.
pub const COMPOSER_CACHE: &str = "composer-cache";

/// The [`HostContext::tool_paths`] key for the Dart pub cache, `$PUB_CACHE`
/// when the user set it.
pub const PUB_CACHE: &str = "pub-cache";

/// The [`HostContext::tool_paths`] key for the Hugging Face hub cache, the
/// `hub` directory under `$HF_HOME` when the user set it.
pub const HF_HUB: &str = "huggingface-hub";

/// What a directory entry is, as reported without following symlinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A directory.
    Dir,
    /// A regular file.
    File,
    /// A symbolic link. Scans never follow it, so it is neither a file nor a
    /// directory.
    Symlink,
    /// Anything else: sockets, pipes, device nodes.
    Other,
}

/// One child of a directory: its name and kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The file name, without its parent path.
    pub name: String,
    /// What the entry is.
    pub kind: EntryKind,
}

/// What a Scan saw in one directory, for the detectors to classify.
///
/// Plain data: the walker in `src-tauri` fills it, and the core never reads
/// the disk. Scans never cross filesystems — `dev` is the device the
/// directory lives on — and never follow symlinks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirEvidence {
    /// The directory's path.
    pub path: PathBuf,
    /// The device id of the filesystem it lives on.
    pub dev: u64,
    /// Its direct children.
    pub entries: Vec<Entry>,
    /// File name → contents, only for the files the registry asked to read
    /// (`files_to_read`).
    ///
    /// The walker reads at most the first [`MAX_READ_BYTES`] of each file and
    /// decodes them lossily (`String::from_utf8_lossy`), so a file with a
    /// non-UTF-8 tail is still read and a huge one is never read whole.
    pub contents: BTreeMap<String, String>,
    /// File name → modification time in Unix seconds, only for the files of
    /// interest. It holds files only; child directories are in
    /// [`DirEvidence::dir_mtimes`].
    pub mtimes: BTreeMap<String, i64>,
    /// Child directory name → modification time in Unix seconds, for every child
    /// directory (from an `lstat`; a symlink is never a directory here).
    ///
    /// The walker fills it only for the directories
    /// [`holds_versions`](crate::detectors::toolchains::holds_versions) names;
    /// it is empty for every other one.
    pub dir_mtimes: BTreeMap<String, i64>,
    /// `"<child>/<grandchild>"` → modification time in Unix seconds, such as
    /// `"debug/deps"`, for every grandchild directory whose name is in
    /// [`nested_dirs_of_interest`](crate::detectors::nested_dirs_of_interest)
    /// and whose parent is a child directory. Both sit on the Scan's device
    /// (from an `lstat`; a symlink is never a directory here, at either
    /// level).
    pub nested_dir_mtimes: BTreeMap<String, i64>,
    /// The size of the whole subtree in bytes, once measured.
    pub size_bytes: Option<u64>,
}

impl DirEvidence {
    /// The directory's own name: the last path component, if it is valid
    /// UTF-8.
    pub fn name(&self) -> Option<&str> {
        self.path.file_name()?.to_str()
    }

    /// Whether a regular file with this name is a direct child. A symlink
    /// does not count.
    pub fn has_file(&self, name: &str) -> bool {
        self.has_entry(name, EntryKind::File)
    }

    /// Whether a directory with this name is a direct child. A symlink does
    /// not count.
    pub fn has_dir(&self, name: &str) -> bool {
        self.has_entry(name, EntryKind::Dir)
    }

    /// The contents read from the named file, if it was asked for and read.
    pub fn content(&self, name: &str) -> Option<&str> {
        self.contents.get(name).map(String::as_str)
    }

    /// The modification time of the named file, in Unix seconds, if it was
    /// recorded.
    pub fn mtime(&self, name: &str) -> Option<i64> {
        self.mtimes.get(name).copied()
    }

    /// The modification time of the named child directory, in Unix seconds,
    /// if it was recorded.
    pub fn dir_mtime(&self, name: &str) -> Option<i64> {
        self.dir_mtimes.get(name).copied()
    }

    /// The modification time of the directory `name` inside the child
    /// directory `child`, in Unix seconds, if it was recorded.
    pub fn nested_dir_mtime(&self, child: &str, name: &str) -> Option<i64> {
        self.nested_dir_mtimes
            .get(&format!("{child}/{name}"))
            .copied()
    }

    fn has_entry(&self, name: &str, kind: EntryKind) -> bool {
        self.entries
            .iter()
            .any(|e| e.kind == kind && e.name == name)
    }
}

/// The repository a directory belongs to, as far as the Scan could tell.
///
/// Plain data: the scan engine in `src-tauri` fills it, and the core never
/// reads the disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectContext {
    /// The root of the git repository that contains the directory.
    pub repo_root: Option<PathBuf>,
    /// The main repository, when this is a linked git worktree.
    pub worktree_of: Option<PathBuf>,
    /// Whether the directory sits under an agent checkout root.
    pub under_agent_checkout: bool,
    /// The time of the newest entry in the checkout's own reflog
    /// (`<gitdir>/logs/HEAD`), in Unix seconds. For a linked worktree that is
    /// the worktree's own reflog, not the main repository's.
    pub last_commit_at: Option<i64>,
    /// Whether this is a linked git worktree whose `.git` file points at a gitdir
    /// that no longer exists: what git calls prunable (D23).
    pub gitdir_missing: bool,
    /// The nearest ancestor directory holding a regular file named `PKGBUILD`.
    pub pkgbuild_dir: Option<PathBuf>,
}

/// What the Scan knows about the machine it runs on.
///
/// Plain data: `src-tauri` fills it, and the core never reads `PATH` or the
/// disk. A detector reads it to pick a clean method, such as `gio trash
/// --empty` when `gio` is installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostContext {
    /// The names of the commands a Step can start: the executables in the
    /// one directory a Run looks programs up in, `/usr/bin`, never the rest
    /// of the user's `PATH`. A tool that is installed elsewhere is absent,
    /// and so is one whose own clean command cannot be trusted to clean the
    /// path shown: yarn 2 and later, or a tool that names no tree in its
    /// command and could not say which directory it would clean.
    pub commands: BTreeSet<String>,
    /// Paths tools reported for themselves, keyed by what they name, such as
    /// `pnpm store path` under `"pnpm-store"`, or that the tool's documented
    /// environment variable names when the tool could not be asked. Plain
    /// data: `src-tauri` runs the probe, the core only reads the result.
    pub tool_paths: BTreeMap<String, PathBuf>,
    /// The directories the user configured as cargo's shared target dir: from
    /// `build.target-dir` in `~/.cargo/config.toml` (parsed by
    /// [`crate::adapters::cargo_config::target_dir`]) and from `CARGO_TARGET_DIR` /
    /// `CARGO_BUILD_TARGET_DIR`. Filled by the engine before the walk.
    pub cargo_target_dirs: BTreeSet<PathBuf>,
    /// The Steam library folders `libraryfolders.vdf` lists (parsed by
    /// [`crate::adapters::vdf::library_paths`]), beside the default ones
    /// `detectors::steam::library_roots` adds. Filled by the engine
    /// before the walk.
    pub steam_libraries: BTreeSet<PathBuf>,
    /// The app ids with an `appmanifest_<appid>.acf` in any Steam library: the
    /// installed games. `None` when the manifests were not read, so no Proton
    /// prefix is called orphaned (D273).
    pub steam_apps: Option<BTreeSet<u32>>,
}

impl HostContext {
    /// Whether a Step can start a command with this name; see
    /// [`commands`](Self::commands).
    pub fn has_command(&self, name: &str) -> bool {
        self.commands.contains(name)
    }

    /// The path a tool reported under this key, such as [`PNPM_STORE`], if
    /// the probe ran and found one.
    pub fn tool_path(&self, key: &str) -> Option<&Path> {
        self.tool_paths.get(key).map(PathBuf::as_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: EntryKind) -> Entry {
        Entry {
            name: name.into(),
            kind,
        }
    }

    #[test]
    fn a_symlink_is_neither_a_file_nor_a_dir() {
        let ev = DirEvidence {
            entries: vec![
                entry("link", EntryKind::Symlink),
                entry("Cargo.toml", EntryKind::File),
                entry("target", EntryKind::Dir),
            ],
            ..DirEvidence::default()
        };
        assert!(!ev.has_file("link"));
        assert!(!ev.has_dir("link"));
        assert!(ev.has_file("Cargo.toml"));
        assert!(!ev.has_dir("Cargo.toml"));
        assert!(ev.has_dir("target"));
        assert!(!ev.has_file("target"));
        assert!(!ev.has_file("absent"));
    }

    #[test]
    fn name_is_the_last_path_component() {
        let ev = DirEvidence {
            path: PathBuf::from("/home/u/proj/target"),
            ..DirEvidence::default()
        };
        assert_eq!(ev.name(), Some("target"));
        let root = DirEvidence {
            path: PathBuf::from("/"),
            ..DirEvidence::default()
        };
        assert_eq!(root.name(), None);
    }

    #[test]
    fn content_and_mtime_look_up_by_file_name() {
        let ev = DirEvidence {
            contents: BTreeMap::from([("CACHEDIR.TAG".into(), "Signature".into())]),
            mtimes: BTreeMap::from([("Cargo.lock".into(), 1_700_000_000)]),
            ..DirEvidence::default()
        };
        assert_eq!(ev.content("CACHEDIR.TAG"), Some("Signature"));
        assert_eq!(ev.content("Cargo.lock"), None);
        assert_eq!(ev.mtime("Cargo.lock"), Some(1_700_000_000));
        assert_eq!(ev.mtime("CACHEDIR.TAG"), None);
    }

    #[test]
    fn dir_mtime_looks_up_by_child_dir_name() {
        let ev = DirEvidence {
            mtimes: BTreeMap::from([("Cargo.lock".into(), 1_700_000_000)]),
            dir_mtimes: BTreeMap::from([("debug".into(), 1_800_000_000)]),
            ..DirEvidence::default()
        };
        assert_eq!(ev.dir_mtime("debug"), Some(1_800_000_000));
        assert_eq!(ev.dir_mtime("release"), None);
        assert_eq!(ev.dir_mtime("Cargo.lock"), None);
        assert_eq!(ev.mtime("debug"), None);
    }

    #[test]
    fn nested_dir_mtime_looks_up_by_child_and_grandchild_name() {
        let ev = DirEvidence {
            dir_mtimes: BTreeMap::from([("debug".into(), 1_800_000_000)]),
            nested_dir_mtimes: BTreeMap::from([("debug/deps".into(), 1_900_000_000)]),
            ..DirEvidence::default()
        };
        assert_eq!(ev.nested_dir_mtime("debug", "deps"), Some(1_900_000_000));
        assert_eq!(ev.nested_dir_mtime("release", "deps"), None);
        assert_eq!(ev.nested_dir_mtime("debug", "incremental"), None);
        assert_eq!(ev.dir_mtime("debug/deps"), None);
    }

    #[test]
    fn a_default_project_has_no_missing_gitdir() {
        assert!(!ProjectContext::default().gitdir_missing);
    }

    #[test]
    fn the_read_bound_is_64_kib() {
        assert_eq!(MAX_READ_BYTES, 64 * 1024);
    }

    #[test]
    fn has_command_looks_up_by_name() {
        let host = HostContext {
            commands: BTreeSet::from(["gio".to_string()]),
            ..HostContext::default()
        };
        assert!(host.has_command("gio"));
        assert!(!host.has_command("gi"));
        assert!(!HostContext::default().has_command("gio"));
    }

    #[test]
    fn tool_path_looks_up_by_key() {
        let host = HostContext {
            tool_paths: BTreeMap::from([(
                PNPM_STORE.to_string(),
                PathBuf::from("/home/u/.local/share/pnpm/store/v3"),
            )]),
            ..HostContext::default()
        };
        assert_eq!(
            host.tool_path(PNPM_STORE),
            Some(Path::new("/home/u/.local/share/pnpm/store/v3"))
        );
        assert_eq!(host.tool_path(YARN_CACHE), None);
        assert_eq!(HostContext::default().tool_path(PNPM_STORE), None);
    }

    #[test]
    fn the_tool_path_keys_are_kebab_case() {
        assert_eq!(PNPM_STORE, "pnpm-store");
        assert_eq!(YARN_CACHE, "yarn-cache");
        assert_eq!(UV_CACHE, "uv-cache");
        assert_eq!(PIP_CACHE, "pip-cache");
        assert_eq!(POETRY_CACHE, "poetry-cache");
        assert_eq!(GO_BUILD_CACHE, "go-build-cache");
        assert_eq!(GO_MOD_CACHE, "go-mod-cache");
        assert_eq!(NUGET_PACKAGES, "nuget-packages");
        assert_eq!(CCACHE_DIR, "ccache-dir");

        assert_eq!(GEM_USER_DIR, "gem-user-dir");
        assert_eq!(COMPOSER_CACHE, "composer-cache");
        assert_eq!(PUB_CACHE, "pub-cache");
        assert_eq!(HF_HUB, "huggingface-hub");
    }
}
