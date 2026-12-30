//! Detectors: the rules that turn what a Scan saw into Items.
//!
//! The flow is evidence → classify → claim → [`Item`]:
//!
//! 1. The scan engine in `src-tauri` walks a Volume and fills a
//!    [`DirEvidence`] per directory, reading only the files the registry asks
//!    for ([`files_to_read`]) and recording only the mtimes it cares about
//!    ([`files_of_interest`]).
//! 2. [`classify`] offers each directory, as a [`Candidate`], to every
//!    [`Detector`] in [`REGISTRY`]. Among those whose [`Signature`] matches,
//!    the most specific wins ([`Signature::specificity`]); a tie goes to the
//!    detector listed first.
//! 3. The winner's [`Claim`] becomes an [`Item`] once the engine has measured
//!    the directory: [`Claim::item`] resolves staleness, the clean method and
//!    orphan status through the detector.
//! 4. After the walk, [`cache_remainder::remainder`] turns whatever in
//!    `~/.cache` no detector claimed into Items of its own, and
//!    [`cargo_target::scope_recurrence_tip`] keeps the shared-target-dir tip
//!    only on Rust build output that several checkouts of one repo build.
//!    [`libvirt::session`], [`libvirt::system`] and [`vm_image::images`] are
//!    passes of the same kind over the regular files the walk reached, as
//!    [`FileEntry`]s: a detector classifies directories only, and a disk image
//!    is a file. The scan engine runs them, and [`large_file::largest`], over
//!    the files it walked (D238, D254). [`steam::games`] is one over the Steam app
//!    manifests the engine reads, which the walk never lists as Items: Steam
//!    owns its games (D272). No engine feeds it yet either.
//! 5. Last, [`scan::report`] runs the toolchain flag pass,
//!    [`toolchains::flag_unpinned`], once over every detector's Items: an
//!    installed toolchain version is flagged unpinned only when no pin in the
//!    Scan's pin index and no read global default protects it, and nothing
//!    is flagged when a pin could not be told or a default was not read.
//!
//! The engine decides descent and sizing through [`walk`]: [`walk::visit`]
//! says whether a directory is claimed and sized whole or descended into, and
//! [`walk::may_enter`] which children it may enter. It never restates them.
//!
//! # Adding a detector
//!
//! 1. Add one file under `crates/leteo-core/src/detectors/` holding a
//!    `pub const DETECTOR: Detector` and its unit tests.
//! 2. Add one entry for it to [`REGISTRY`].
//! 3. Add one fixture test showing it claims the directory it should, and
//!    nothing else.
//!
//! A [`Signature::Probe`] detector also gives a `read` fn. The engine runs its
//! command and hands `read` what happened, as a [`ProbeRun`], with the Items
//! the walk claimed for it and the Scan's [`HostContext`]; `read` returns its
//! final findings. So what a
//! tool's output or failure means — Items, readings, an error, a denial — is
//! decided here, never in the engine, and is tested from captured output.
//!
//! `detectors/` may import from `domain/`; `domain/` never imports from here.

pub mod agent_worktree;
pub mod asdf;
pub mod bun;
pub mod cache_remainder;
pub mod cachedir_tag;
pub mod cargo_git;
pub mod cargo_registry;
pub mod cargo_shared_target;
pub mod cargo_target;
pub mod chromium;
pub mod composer;
pub mod conda_env;
pub mod conda_pkgs;
pub mod coredump;
pub mod cpp;
pub mod dart;
pub mod docker;
pub mod dotnet;
pub mod elixir;
pub mod firefox;
#[cfg(test)]
mod fixture;
pub mod flatpak_system;
pub mod flatpak_user;
pub mod go_build;
pub mod go_mod;
pub mod gradle;
pub mod haskell;
pub mod hugging_face;
pub mod jetbrains;
pub mod journal;
pub mod large_file;
pub mod libvirt;
pub mod lm_studio;
pub mod maven;
pub mod mise;
pub mod node_modules;
pub mod npm;
pub mod nvm;
pub mod ollama;
pub mod ollama_system;
pub mod pacman_cache;
pub mod pacman_orphans;
pub mod paru;
pub mod pip;
pub mod pnpm;
pub mod podman;
pub mod poetry;
pub mod pyenv;
pub mod python_pycache;
pub mod python_venv;
pub mod python_venv_unmanaged;
pub mod ruby;
pub mod rustup;
pub mod scan;
pub mod sdkman;
pub mod steam;
pub mod thumbnails;
pub mod toolchains;
pub mod trash;
pub mod uv;
pub mod vm_image;
pub mod vscode;
pub mod walk;
pub mod yarn;
pub mod yay;
pub mod zen;
pub mod zig;

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::domain::{
    is_unsafe_display_char, Category, CleanMethod, DirEvidence, HostContext, Item, Owner,
    ProjectContext, ProjectGroup, RecurrenceTip, Safety, Staleness,
};

/// One regular file the walk reached, sized by the disk space it holds: the
/// input of the post-passes over files, [`libvirt`] and [`vm_image`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// The file's path.
    pub path: PathBuf,
    /// Its size on disk, in bytes: `st_blocks * 512`, as the walk and D79
    /// count, not the file's length. A sparse image counts what it holds,
    /// not what it could grow to (D252).
    pub size_bytes: u64,
    /// Its modification time, in Unix seconds, or `None` when it was not
    /// read.
    pub modified: Option<i64>,
}

/// The staleness of an Item that is one file: the mtime of `file` itself,
/// named by its file name, or Unknown when the walk did not read it.
pub(super) fn file_staleness(file: &FileEntry) -> Staleness {
    let name = file.path.file_name().and_then(|n| n.to_str());
    match (file.modified, name) {
        (Some(at), Some(name)) => Staleness::EvidenceMtime {
            file: name.to_string(),
            at,
        },
        _ => Staleness::Unknown,
    }
}

/// The file a [`Signature::CacheDirTag`] looks for.
const CACHEDIR_TAG: &str = "CACHEDIR.TAG";

/// The line a valid `CACHEDIR.TAG` starts with, per the Cache Directory
/// Tagging Specification.
const CACHEDIR_TAG_SIGNATURE: &str = "Signature: 8a477f597d28d172789f06886806bc55";

/// The text a `CACHEDIR.TAG` written by cargo holds, which a
/// [`Signature::ConfiguredTargetDir`] requires.
pub(super) const CARGO_TAG_TEXT: &str = "created by cargo";

/// The rustc-info cache cargo keeps in a target dir. cargo rewrites it only
/// when that cache is stale — a new rustc, other flags or environment — not on
/// every build.
pub(super) const RUSTC_INFO: &str = ".rustc_info.json";

/// The directories cargo writes inside each profile dir of a target dir
/// (`debug/`, `release/`, …) on every `build`, `check`, `test` or `clippy`,
/// and when rust-analyzer checks the project.
pub(super) const CARGO_PROFILE_SUBDIRS: &[&str] = &["deps", ".fingerprint", "incremental"];

/// How a [`Detector`] recognises the directory it claims.
#[derive(Debug)]
pub enum Signature {
    /// A directory named `dir_name` whose parent holds a regular file named
    /// `marker`, such as `target/` beside `Cargo.toml`.
    MarkerBeside {
        /// The directory's own name.
        dir_name: &'static str,
        /// The file that must sit beside it, in its parent.
        marker: &'static str,
    },
    /// A directory named `dir_name` for which `accept` holds, whatever sits
    /// beside it: unlike [`MarkerBeside`](Signature::MarkerBeside), it also
    /// claims a directory whose owner is gone, so its detector's
    /// [`orphaned`](Detector::orphaned) can say so.
    DirNamed {
        /// The directory's own name.
        dir_name: &'static str,
        /// Whether this one may be claimed; refuses directories that are not
        /// the detector's to take, such as an installed tool's.
        accept: fn(&Candidate<'_>) -> bool,
    },
    /// A directory, whatever its name, holding a regular file named `file`
    /// (never a symlink or directory), for which `accept` holds, unless it is
    /// a protected root: the scan root, a Volume root, the home directory or
    /// an ancestor of it, or a repository root (a directory holding `.git`,
    /// or the project's [`repo_root`](ProjectContext::repo_root)). The file
    /// is just a file anyone can drop or commit, so it never turns one of
    /// those into what it marks; the walk descends into it instead (D35).
    HoldsFile {
        /// The file it must hold, such as `pyvenv.cfg`.
        file: &'static str,
        /// Whether this one may be claimed.
        accept: fn(&Candidate<'_>) -> bool,
    },
    /// A directory under the home directory holding a valid `CACHEDIR.TAG`
    /// regular file, unless it is a protected root: the scan root, a Volume
    /// root, the home directory or an ancestor of it, or a repository root (a
    /// directory holding `.git`, or the project's
    /// [`repo_root`](ProjectContext::repo_root)). A tag is just a file anyone
    /// can drop or commit, so it never turns one of those into a cache; the
    /// walk descends into it instead (D35). Outside home a tagged directory
    /// belongs to the system, such as the fontconfig cache a Flatpak runtime
    /// ships, which the user can neither remove nor regenerate (D195).
    CacheDirTag,
    /// A directory named `dir_name`, holding a valid `CACHEDIR.TAG` regular
    /// file whose text contains `tag_text`, and not a protected root (D35).
    /// What sits beside it never matters: a `target/` beside `Cargo.toml` but
    /// without cargo's tag is not claimed, as `cargo clean --target-dir`
    /// itself refuses it (D92).
    NamedTag {
        /// The directory's own name.
        dir_name: &'static str,
        /// The text its `CACHEDIR.TAG` must contain.
        tag_text: &'static str,
    },
    /// A directory listed in [`HostContext::cargo_target_dirs`] that holds a
    /// valid `CACHEDIR.TAG` containing `created by cargo` and is not a
    /// protected root.
    ConfiguredTargetDir,
    /// One well-known path, absolute or starting with `~/`.
    KnownPath {
        /// The path; a leading `~` expands to the home directory.
        path: &'static str,
    },
    /// Any of several well-known paths, absolute or starting with `~/`, where
    /// a component that is exactly `*` stands for any one name: one level,
    /// never zero and never two (D37).
    PathPattern {
        /// The patterns; a leading `~` expands to the home directory.
        patterns: &'static [&'static str],
    },
    /// A path a tool reports for itself, supplied by the host under `key`
    /// ([`HostContext::tool_path`]), else `default`, absolute or starting
    /// with `~/`. Only one of the two is ever matched.
    ToolPath {
        /// The [`HostContext::tool_paths`] key.
        key: &'static str,
        /// The path used when the host supplied none; a leading `~` expands to
        /// home.
        default: &'static str,
    },
    /// A directory directly inside the path a [`ToolPath`](Signature::ToolPath)
    /// with the same `key` and `default` would match, whose name `accept`
    /// takes. The tool's directory itself and anything deeper are never
    /// matched.
    ToolPathChild {
        /// The [`HostContext::tool_paths`] key.
        key: &'static str,
        /// The path used when the host supplied none; a leading `~` expands to
        /// home.
        default: &'static str,
        /// Whether a child with this name is one this detector claims.
        accept: fn(&str) -> bool,
    },
    /// Space only a tool can report, read from its output rather than from a
    /// directory. Matches only the directory it [`claims`](Signature::Probe::claims),
    /// if any.
    Probe {
        /// The command whose output is read; the program is an absolute path.
        argv: &'static [&'static str],
        /// A directory the tool keeps its data in, absolute or starting with
        /// `~/`, which this detector also claims, so the walk attributes it here
        /// rather than listing it as denied (D74). `None` claims nothing.
        ///
        /// A claim also ties the probe to the Volume holding the path: the
        /// command runs only on a Scan or rescan whose walk claimed it, so its
        /// findings never land on another Volume's report
        /// ([`scan::probe_runs`], D105). With `None` it runs on every Scan.
        claims: Option<&'static str>,
        /// Turns what the command did, and the Items the walk claimed for this
        /// detector with whether each size is complete, into its findings. It
        /// is also handed the Scan's [`HostContext`], so what it lists can
        /// depend on the commands the host has.
        read: fn(ProbeRun<'_>, Vec<(Item, bool)>, &HostContext) -> scan::Findings,
    },
    /// A directory named by a Steam app id (ASCII digits only, fitting a
    /// `u32`) directly inside `<library>/steamapps/<dir>`, for each Steam
    /// library [`steam::library_roots`] gives: the defaults and those in
    /// [`HostContext::steam_libraries`]. `<dir>` itself and anything deeper
    /// are never matched.
    SteamLibraryChild {
        /// The directory under `steamapps`, such as `compatdata`.
        dir: &'static str,
    },
}

impl Signature {
    /// How specific the signature is; when several detectors match one
    /// directory, the highest wins. [`KnownPath`](Signature::KnownPath),
    /// [`PathPattern`](Signature::PathPattern),
    /// [`ToolPath`](Signature::ToolPath),
    /// [`ToolPathChild`](Signature::ToolPathChild),
    /// [`ConfiguredTargetDir`](Signature::ConfiguredTargetDir),
    /// [`SteamLibraryChild`](Signature::SteamLibraryChild) and
    /// [`Probe`](Signature::Probe) 3, [`MarkerBeside`](Signature::MarkerBeside),
    /// [`DirNamed`](Signature::DirNamed),
    /// [`HoldsFile`](Signature::HoldsFile) and
    /// [`NamedTag`](Signature::NamedTag) 2,
    /// [`CacheDirTag`](Signature::CacheDirTag) 1. A Probe that claims nothing
    /// never matches, so its rank only matters for a claimed path.
    pub fn specificity(&self) -> u8 {
        match self {
            Self::KnownPath { .. }
            | Self::PathPattern { .. }
            | Self::ToolPath { .. }
            | Self::ToolPathChild { .. }
            | Self::ConfiguredTargetDir
            | Self::SteamLibraryChild { .. }
            | Self::Probe { .. } => 3,
            Self::MarkerBeside { .. }
            | Self::DirNamed { .. }
            | Self::HoldsFile { .. }
            | Self::NamedTag { .. } => 2,
            Self::CacheDirTag => 1,
        }
    }
}

/// What happened when the engine ran a [`Signature::Probe`]'s command. A
/// cancel never reaches here: the engine stops the Scan instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeRun<'a> {
    /// It exited 0 and printed `stdout`.
    Printed {
        /// What it wrote to stdout.
        stdout: &'a str,
    },
    /// Its program does not exist: the tool is not installed.
    NotInstalled,
    /// It ran and exited non-zero.
    Exited {
        /// What it wrote to stderr, trimmed.
        stderr: &'a str,
        /// The failure as the engine words it, for `CategoryResult.error`.
        message: &'a str,
    },
    /// Anything else stopped it: a timeout, output that is not UTF-8, a spawn
    /// error other than not-found, an empty argv or a relative program.
    Failed {
        /// The failure as the engine words it.
        message: &'a str,
    },
}

/// One measurement read from a [`Signature::Probe`]'s output; it lives in
/// `domain` and is re-exported here.
pub use crate::domain::ProbeReading;

/// Where a [`Detector`] finds out when its Item was last used. Each signal
/// looks in the directory first, then in its parent, except
/// [`NewestMtime`](StalenessSignal::NewestMtime) and
/// [`ChildDirMtime`](StalenessSignal::ChildDirMtime), which read the directory
/// only.
#[derive(Debug)]
pub enum StalenessSignal {
    /// The modification time of a named evidence file.
    EvidenceMtime {
        /// The file whose mtime is read.
        file: &'static str,
    },
    /// A timestamp parsed from a named file's content.
    ParsedTimestamp {
        /// The file whose content is parsed.
        file: &'static str,
        /// Turns the content into Unix seconds, if it holds a timestamp.
        parse: fn(&str) -> Option<i64>,
    },
    /// The modification time of the first file found: one named in `in_dir`
    /// inside the directory, else one named in `in_parent` beside it.
    FirstMtime {
        /// Looked up in the directory, in order.
        in_dir: &'static [&'static str],
        /// Looked up in the parent, in order.
        in_parent: &'static [&'static str],
    },
    /// The newest modification time among the named files, every child
    /// directory when `child_dirs`, and the named directories inside any child
    /// directory — read from the claimed directory only, never its parent.
    NewestMtime {
        /// The files whose mtimes are compared, checked in this order.
        files: &'static [&'static str],
        /// Whether every child directory's mtime is compared too, after the
        /// files, in name order.
        child_dirs: bool,
        /// The names of directories inside a child directory whose mtimes
        /// are compared last, in `"<child>/<name>"` order, from
        /// [`DirEvidence::nested_dir_mtimes`]. The Item reports that key as
        /// its file.
        nested_dirs: &'static [&'static str],
    },
    /// The modification time of one named child directory, read from the
    /// claimed directory only, never its parent.
    ChildDirMtime {
        /// The child directory whose mtime is read.
        dir: &'static str,
    },
    /// The evidence cannot tell.
    Unknown,
}

/// One kind of reclaimable space: how to recognise it, which Category it
/// belongs to, and how it is removed.
#[derive(Debug)]
pub struct Detector {
    /// Unique, kebab-case; becomes [`Item::detector`].
    pub id: &'static str,
    /// The finer kind within the Category; becomes [`Item::label`].
    pub label: &'static str,
    /// How it recognises its directory.
    pub signature: Signature,
    /// The rail screen its Items are listed under.
    pub category: Category,
    /// Whether its Items regenerate or are the user's call.
    pub safety: Safety,
    /// Where it reads when its Item was last used.
    pub staleness: StalenessSignal,
    /// File names whose mtimes the Scan records. The pin index reads its own
    /// files, [`PIN_FILES`](crate::adapters::pins::PIN_FILES), not these.
    pub files_of_interest: &'static [&'static str],
    /// File names whose contents the Scan reads.
    pub files_to_read: &'static [&'static str],
    /// How to keep this space from growing back, if there is a way.
    pub recurrence_tip: Option<RecurrenceTip>,
    /// How a claimed directory is removed.
    pub clean: fn(&Candidate<'_>) -> CleanMethod,
    /// Whether whatever owned a claimed directory is gone.
    pub orphaned: fn(&Candidate<'_>) -> bool,
    /// A caution shown beside each of its Items; becomes [`Item::note`].
    pub note: Option<&'static str>,
}

impl Detector {
    /// Whether this detector's [`Signature`] matches the candidate directory.
    pub fn matches(&self, c: &Candidate<'_>) -> bool {
        match self.signature {
            Signature::MarkerBeside { dir_name, marker } => {
                c.dir.name() == Some(dir_name) && c.parent.is_some_and(|p| p.has_file(marker))
            }
            Signature::DirNamed { dir_name, accept } => c.dir.name() == Some(dir_name) && accept(c),
            Signature::HoldsFile { file, accept } => {
                c.dir.has_file(file) && !is_protected_root(c) && accept(c)
            }
            Signature::CacheDirTag => c.dir.path.starts_with(c.home) && valid_tag(c).is_some(),
            Signature::NamedTag { dir_name, tag_text } => {
                c.dir.name() == Some(dir_name)
                    && valid_tag(c).is_some_and(|tag| tag.contains(tag_text))
            }
            Signature::ConfiguredTargetDir => {
                c.host.cargo_target_dirs.contains(&c.dir.path)
                    && valid_tag(c).is_some_and(|tag| tag.contains(CARGO_TAG_TEXT))
            }
            Signature::KnownPath { path } => c.dir.path == expand_home(path, c.home),
            Signature::PathPattern { patterns } => patterns
                .iter()
                .any(|p| matches_pattern(&c.dir.path, &expand_home(p, c.home))),
            Signature::ToolPath { key, default } => {
                c.dir.path == resolved_tool_path(key, default, c.home, c.host)
            }
            Signature::ToolPathChild {
                key,
                default,
                accept,
            } => {
                c.dir.path.parent() == Some(&resolved_tool_path(key, default, c.home, c.host))
                    && c.dir.name().is_some_and(accept)
            }
            Signature::Probe { claims, .. } => {
                claims.is_some_and(|p| c.dir.path == expand_home(p, c.home))
            }
            Signature::SteamLibraryChild { dir } => steam::is_library_child(c, dir),
        }
    }

    /// When the candidate was last used, read through this detector's
    /// [`StalenessSignal`]: from the directory, else from its parent, else
    /// [`Staleness::Unknown`]. [`StalenessSignal::NewestMtime`] reads the
    /// directory alone: the newest of its candidates, the first one listed
    /// winning a tie. [`StalenessSignal::ChildDirMtime`] reads the directory
    /// alone too.
    pub fn staleness_of(&self, c: &Candidate<'_>) -> Staleness {
        let dir_then_parent = || std::iter::once(c.dir).chain(c.parent);
        let found = match self.staleness {
            StalenessSignal::EvidenceMtime { file } => dir_then_parent()
                .find_map(|ev| ev.mtime(file))
                .map(|at| Staleness::EvidenceMtime {
                    file: file.to_string(),
                    at,
                }),
            StalenessSignal::ParsedTimestamp { file, parse } => dir_then_parent()
                .find_map(|ev| ev.content(file).and_then(parse))
                .map(|at| Staleness::Explicit { at }),
            StalenessSignal::FirstMtime { in_dir, in_parent } => {
                let first_in = |ev: &DirEvidence, files: &'static [&'static str]| {
                    files
                        .iter()
                        .find_map(|&file| ev.mtime(file).map(|at| (file, at)))
                };
                first_in(c.dir, in_dir)
                    .or_else(|| c.parent.and_then(|p| first_in(p, in_parent)))
                    .map(|(file, at)| Staleness::EvidenceMtime {
                        file: file.to_string(),
                        at,
                    })
            }
            StalenessSignal::NewestMtime {
                files,
                child_dirs,
                nested_dirs,
            } => newest_mtime(c.dir, files, child_dirs, nested_dirs),
            StalenessSignal::ChildDirMtime { dir } => {
                c.dir.dir_mtime(dir).map(|at| Staleness::EvidenceMtime {
                    file: dir.to_string(),
                    at,
                })
            }
            StalenessSignal::Unknown => None,
        };
        found.unwrap_or(Staleness::Unknown)
    }
}

/// One directory offered to the detectors, with what is known around it.
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    /// The directory itself.
    pub dir: &'a DirEvidence,
    /// Its parent, unless the directory is where the Scan started.
    pub parent: Option<&'a DirEvidence>,
    /// Its parent's parent, unless the parent is where the Scan started.
    /// A rule that needs a marker two levels up reads it here, such as
    /// `vendor/bundle` beside a `Gemfile.lock`.
    pub grandparent: Option<&'a DirEvidence>,
    /// The repository it belongs to.
    pub project: &'a ProjectContext,
    /// The user's home directory, which a leading `~` expands to.
    pub home: &'a Path,
    /// What is known about the machine, such as which commands it has.
    pub host: &'a HostContext,
}

/// A detector's claim on a directory: it will become one [`Item`].
#[derive(Debug)]
pub struct Claim<'a> {
    /// The detector that won the directory.
    pub detector: &'static Detector,
    /// The directory it claimed.
    pub candidate: Candidate<'a>,
}

impl Claim<'_> {
    /// The Item for this claim, measured at `size_bytes`. Staleness, the clean
    /// method and orphan status come from the detector's functions; the
    /// Category, safety, id, label, tip and note are copied from it; the
    /// project group comes from the candidate's [`ProjectContext`]. A Build
    /// artifacts Item also gets its [`Owner`] from the candidate's project,
    /// and a toolchain detector's Item its [`Toolchain`](crate::domain::Toolchain)
    /// from `toolchains::identity`.
    pub fn item(&self, size_bytes: u64) -> Item {
        let d = self.detector;
        let path = &self.candidate.dir.path;
        Item {
            path: path.clone(),
            category: d.category,
            safety: d.safety,
            clean: (d.clean)(&self.candidate),
            size_bytes,
            staleness: d.staleness_of(&self.candidate),
            orphaned: (d.orphaned)(&self.candidate),
            project: ProjectGroup::of(self.candidate.project),
            detector: d.id,
            label: d.label,
            recurrence_tip: d.recurrence_tip.clone(),
            note: d.note,
            owner: (d.category == Category::BuildArtifacts)
                .then(|| Owner::of(self.candidate.project, path))
                .flatten(),
            unavailable: None,
            toolchain: toolchains::identity(d.id, &self.candidate),
            snapshot: None,
            game: None,
            agent_worktree: None,
        }
    }
}

/// Every detector, in tie-break order: when two equally specific detectors
/// match one directory, the one listed first wins.
pub static REGISTRY: &[Detector] = &[
    thumbnails::DETECTOR,
    trash::DETECTOR,
    jetbrains::DETECTOR,
    vscode::DETECTOR,
    firefox::DETECTOR,
    zen::DETECTOR,
    chromium::DETECTOR,
    node_modules::DETECTOR,
    python_venv::DETECTOR,
    python_venv_unmanaged::DETECTOR,
    python_pycache::DETECTOR,
    npm::DETECTOR,
    pnpm::DETECTOR,
    yarn::DETECTOR,
    bun::DETECTOR,
    uv::DETECTOR,
    pip::DETECTOR,
    poetry::DETECTOR,
    conda_pkgs::DETECTOR,
    conda_env::DETECTOR,
    go_build::DETECTOR,
    go_mod::DETECTOR,
    pacman_cache::DETECTOR,
    docker::DETECTOR,
    podman::DETECTOR,
    pacman_orphans::DETECTOR,
    flatpak_user::DETECTOR,
    flatpak_system::DETECTOR,
    journal::DETECTOR,
    coredump::DETECTOR,
    hugging_face::DETECTOR,
    ollama::DETECTOR,
    ollama_system::DETECTOR,
    lm_studio::DETECTOR,
    cargo_registry::DETECTOR,
    cargo_git::DETECTOR,
    rustup::DETECTOR,
    nvm::DETECTOR,
    sdkman::DETECTOR,
    pyenv::DETECTOR,
    asdf::DETECTOR,
    mise::DETECTOR,
    cargo_shared_target::DETECTOR,
    cargo_target::DETECTOR,
    gradle::CACHE,
    gradle::BUILD,
    gradle::PROJECT_CACHE,
    maven::REPOSITORY,
    maven::TARGET,
    dotnet::NUGET,
    dotnet::BIN,
    dotnet::OBJ,
    cpp::CMAKE_BUILD,
    cpp::CMAKE_IN_SOURCE,
    cpp::CCACHE,
    ruby::GEMS,
    ruby::BUNDLE,
    composer::CACHE,
    composer::VENDOR,
    dart::PUB_CACHE,
    dart::DART_TOOL,
    dart::BUILD,
    zig::GLOBAL_CACHE,
    zig::ZIG_CACHE,
    zig::ZIG_CACHE_LEGACY,
    zig::ZIG_OUT,
    haskell::STACK_WORK,
    haskell::DIST_NEWSTYLE,
    haskell::STACK_PROGRAMS,
    haskell::STACK_CACHE,
    haskell::CABAL_STORE,
    elixir::BUILD,
    elixir::DEPS,
    elixir::HEX,
    elixir::MIX,
    paru::DETECTOR,
    yay::DETECTOR,
    steam::PREFIX,
    steam::SHADER_CACHE,
    cachedir_tag::DETECTOR,
];

/// Which detector in [`REGISTRY`] claims the candidate, if any. See
/// [`classify_with`].
pub fn classify(c: Candidate<'_>) -> Option<Claim<'_>> {
    classify_with(REGISTRY, c)
}

/// Which detector in `registry` claims the candidate, if any.
///
/// Among the detectors that match, the highest
/// [`specificity`](Signature::specificity) wins, and a tie goes to the one
/// listed first. A directory whose path is not valid UTF-8, or holds a control
/// or bidi formatting character, is never claimed: [`Item::path`] is shown raw,
/// so the path the user sees never differs from the real one.
pub fn classify_with<'a>(registry: &'static [Detector], c: Candidate<'a>) -> Option<Claim<'a>> {
    classify_enabled(registry, &[], c)
}

/// Which detector in `registry` claims the candidate, if any, ignoring every
/// detector whose id is in `disabled` exactly as if it were absent from
/// `registry`.
///
/// So a lower-ranked enabled detector may claim a directory a disabled one
/// would have won, and when none does the walk descends into it. Otherwise as
/// [`classify_with`].
pub fn classify_enabled<'a>(
    registry: &'static [Detector],
    disabled: &[String],
    c: Candidate<'a>,
) -> Option<Claim<'a>> {
    if c.dir.path.to_str()?.chars().any(is_unsafe_display_char) {
        return None;
    }
    let enabled = registry
        .iter()
        .filter(|d| !disabled.iter().any(|id| id == d.id));
    let mut best: Option<&'static Detector> = None;
    for d in enabled.filter(|d| d.matches(&c)) {
        if best.is_none_or(|b| d.signature.specificity() > b.signature.specificity()) {
            best = Some(d);
        }
    }
    best.map(|detector| Claim {
        detector,
        candidate: c,
    })
}

/// Whether the whole of `registry`, disabled detectors included, would give
/// the candidate to a detector whose id is in `disabled`.
///
/// Such a directory is never offered as a `~/.cache` remainder entry: turning
/// a detector off must not hand its directory to
/// [`cache_remainder`] instead.
pub fn claimed_by_disabled(
    registry: &'static [Detector],
    disabled: &[String],
    c: Candidate<'_>,
) -> bool {
    classify_with(registry, c)
        .is_some_and(|claim| disabled.iter().any(|id| id == claim.detector.id))
}

/// The detector in [`REGISTRY`] whose id is `id`, if any. See
/// [`detector_in`].
pub fn detector(id: &str) -> Option<&'static Detector> {
    detector_in(REGISTRY, id)
}

/// The detector in `registry` whose id is `id`, if any. Ids are unique within
/// [`REGISTRY`]; in another registry the first match wins.
pub fn detector_in(registry: &'static [Detector], id: &str) -> Option<&'static Detector> {
    registry.iter().find(|d| d.id == id)
}

/// What the Settings screen shows of one detector: enough to list it and let
/// the user turn it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectorInfo {
    /// The detector's id, as in [`Detector::id`].
    pub id: &'static str,
    /// The finer kind within the Category, as in [`Detector::label`].
    pub label: &'static str,
    /// The rail screen its Items are listed under.
    pub category: Category,
    /// Whether its Items regenerate or are the user's call.
    pub safety: Safety,
}

/// Every detector in [`REGISTRY`], in [`REGISTRY`] order, then the
/// [`cache_remainder`], [`vm_image`], [`large_file`], [`libvirt`] (session,
/// then system), [`steam::games`] and [`agent_worktree`] passes, which are not in
/// the registry but can be turned off like one (D197, D238, D272, D315).
///
/// The remainder's own Items are amber above
/// [`cache_remainder::THRESHOLD_BYTES`] and emerald below it; it is listed as
/// the user's call, the more cautious of the two. Every VM image, large
/// file, libvirt image, Steam game and agent worktree Item is the user's call.
pub fn detector_infos() -> Vec<DetectorInfo> {
    REGISTRY
        .iter()
        .map(|d| DetectorInfo {
            id: d.id,
            label: d.label,
            category: d.category,
            safety: d.safety,
        })
        .chain([
            DetectorInfo {
                id: cache_remainder::ID,
                label: cache_remainder::LABEL,
                category: cache_remainder::CATEGORY,
                safety: Safety::YourCall,
            },
            DetectorInfo {
                id: vm_image::ID,
                label: vm_image::LABEL,
                category: vm_image::CATEGORY,
                safety: Safety::YourCall,
            },
            DetectorInfo {
                id: large_file::ID,
                label: large_file::LABEL,
                category: large_file::CATEGORY,
                safety: Safety::YourCall,
            },
            DetectorInfo {
                id: libvirt::SESSION_ID,
                label: libvirt::SESSION_LABEL,
                category: libvirt::CATEGORY,
                safety: Safety::YourCall,
            },
            DetectorInfo {
                id: libvirt::SYSTEM_ID,
                label: libvirt::SYSTEM_LABEL,
                category: libvirt::CATEGORY,
                safety: Safety::YourCall,
            },
            DetectorInfo {
                id: steam::GAME_ID,
                label: steam::GAME_LABEL,
                category: steam::GAME_CATEGORY,
                safety: Safety::YourCall,
            },
            DetectorInfo {
                id: agent_worktree::ID,
                label: agent_worktree::LABEL,
                category: agent_worktree::CATEGORY,
                safety: Safety::YourCall,
            },
        ])
        .collect()
}

/// The ids of [`detector_infos`], in the same order: every id a setting may
/// name as a detector.
pub fn detector_ids() -> Vec<&'static str> {
    detector_infos().iter().map(|d| d.id).collect()
}

/// Every file name whose mtime some detector in [`REGISTRY`] wants recorded.
/// See [`files_of_interest_with`].
pub fn files_of_interest() -> BTreeSet<&'static str> {
    files_of_interest_with(REGISTRY)
}

/// Every file name whose mtime some detector in `registry` wants recorded.
///
/// Builds a new set on each call, so the walker computes it once per Scan,
/// not once per directory.
pub fn files_of_interest_with(registry: &'static [Detector]) -> BTreeSet<&'static str> {
    union_over(registry, |d| d.files_of_interest)
}

/// Every directory name some detector in [`REGISTRY`] compares inside a
/// child directory ([`StalenessSignal::NewestMtime`]'s `nested_dirs`). The
/// walker records the mtime of each such grandchild directory in
/// [`DirEvidence::nested_dir_mtimes`].
///
/// Builds a new set on each call, so the walker computes it once per Scan,
/// not once per directory.
pub fn nested_dirs_of_interest() -> BTreeSet<&'static str> {
    union_over(REGISTRY, nested_dirs)
}

/// The `nested_dirs` of a [`StalenessSignal::NewestMtime`] detector; none for
/// any other signal.
fn nested_dirs(d: &Detector) -> &'static [&'static str] {
    match d.staleness {
        StalenessSignal::NewestMtime { nested_dirs, .. } => nested_dirs,
        _ => &[],
    }
}

/// Every file name whose contents some detector in [`REGISTRY`] wants read.
/// See [`files_to_read_with`].
pub fn files_to_read() -> BTreeSet<&'static str> {
    files_to_read_with(REGISTRY)
}

/// Every file name whose contents some detector in `registry` wants read.
///
/// The walker reads only the first
/// [`MAX_READ_BYTES`](crate::domain::MAX_READ_BYTES) (64 KiB) of each such
/// regular file and decodes them lossily (`String::from_utf8_lossy`) into
/// [`DirEvidence::contents`]. A `CACHEDIR.TAG` is defined only by its first 43
/// bytes: `read_to_string` would miss a valid tag with a non-UTF-8 tail and
/// could read an unbounded file.
///
/// Builds a new set on each call, so the walker computes it once per Scan,
/// not once per directory.
pub fn files_to_read_with(registry: &'static [Detector]) -> BTreeSet<&'static str> {
    union_over(registry, |d| d.files_to_read)
}

/// The text of the candidate's `CACHEDIR.TAG`, if it is a regular file that
/// starts with the signature line and the candidate is not a protected root
/// ([`is_protected_root`]). Every tag-driven [`Signature`] reads its tag
/// through here, so none can skip D35.
fn valid_tag<'a>(c: &Candidate<'a>) -> Option<&'a str> {
    if !c.dir.has_file(CACHEDIR_TAG) || is_protected_root(c) {
        return None;
    }
    c.dir
        .content(CACHEDIR_TAG)
        .filter(|tag| tag.starts_with(CACHEDIR_TAG_SIGNATURE))
}

/// Whether the candidate is a directory a tag-driven [`Signature`], or a
/// [`Signature::HoldsFile`], must never claim through the file it holds,
/// whatever that file says (D35). It refuses:
///
/// - the scan root, which has no parent;
/// - a Volume root, on another device than its parent;
/// - the home directory or any ancestor of it;
/// - a repository root: a directory holding `.git` (a directory, or the file a
///   linked worktree has), or the project's `repo_root`.
///
/// Refusing rather than claiming lets the walk descend, so the real caches
/// inside are still found.
fn is_protected_root(c: &Candidate<'_>) -> bool {
    let dir = c.dir;
    c.parent.is_none_or(|p| p.dev != dir.dev)
        || c.home.starts_with(&dir.path)
        || dir.has_dir(".git")
        || dir.has_file(".git")
        || c.project.repo_root.as_deref() == Some(dir.path.as_path())
}

/// `path` with a leading `~` component expanded to `home`. Any other path,
/// `~user/…` included, is taken literally.
fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// The path a [`Signature::ToolPath`] matches, and the parent of what a
/// [`Signature::ToolPathChild`] matches: the one the host reported
/// under `key`, if it is usable, else `default` with `~` expanded to `home`.
///
/// A reported path is usable when it is absolute, valid UTF-8, holds no `..`
/// component, and is neither `/` nor `home` nor an ancestor of it. An
/// unusable one falls back to the default silently.
fn resolved_tool_path(key: &str, default: &str, home: &Path, host: &HostContext) -> PathBuf {
    host.tool_path(key)
        .filter(|p| {
            p.is_absolute()
                && p.to_str().is_some()
                && !p.components().any(|c| c == Component::ParentDir)
                && !home.starts_with(p)
        })
        .map_or_else(|| expand_home(default, home), Path::to_path_buf)
}

/// The root of a tool's store or cache given the path it reported: the parent
/// when the last component is `v` followed by one or more ASCII digits, such
/// as pnpm's `store/v10`, else the path itself.
pub(crate) fn store_root(path: &Path) -> &Path {
    let versioned = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix('v'))
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
    match path.parent() {
        Some(parent) if versioned => parent,
        _ => path,
    }
}

/// The tool's own clean command, `argv` followed by the tree `pin`, when the
/// host has the program `argv` starts with (D39, D112); otherwise the claimed
/// directory is removed as one tree.
fn tool_or_remove_tree(c: &Candidate<'_>, argv: &[&str], pin: &Path) -> CleanMethod {
    match argv.first() {
        Some(program) if c.host.has_command(program) => {
            let mut argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
            argv.push(pin.to_string_lossy().into_owned());
            CleanMethod::ToolCommand { argv }
        }
        _ => remove_tree(c),
    }
}

/// Removes the claimed directory as one tree, for a detector whose tool has
/// no clean command of its own.
fn remove_tree(c: &Candidate<'_>) -> CleanMethod {
    CleanMethod::RemoveTree {
        path: c.dir.path.clone(),
    }
}

/// Removes only those of `subdirs` the claimed directory holds as real
/// directories (never a symlink), in one `rm` over their sorted paths. With
/// none present, removes the claimed directory as one tree.
fn remove_present(c: &Candidate<'_>, subdirs: &[&str]) -> CleanMethod {
    let mut present: Vec<PathBuf> = subdirs
        .iter()
        .filter(|name| c.dir.has_dir(name))
        .map(|name| c.dir.path.join(name))
        .collect();
    if present.is_empty() {
        return remove_tree(c);
    }
    present.sort();
    present.dedup();
    let argv = ["rm", "-rf", "--one-file-system", "--"]
        .into_iter()
        .map(str::to_string)
        .chain(present.iter().map(|p| p.to_string_lossy().into_owned()))
        .collect();
    CleanMethod::ToolCommand { argv }
}

/// The newest recorded mtime in `dir` among `files`, in order, then, when
/// `child_dirs`, every child directory in name order, then every directory
/// inside a child directory whose name is in `nested_dirs`, in
/// `"<child>/<name>"` order. A later candidate wins only when strictly newer,
/// so a tie goes to the first.
fn newest_mtime(
    dir: &DirEvidence,
    files: &[&str],
    child_dirs: bool,
    nested_dirs: &[&str],
) -> Option<Staleness> {
    let file_times = files
        .iter()
        .filter_map(|&name| dir.mtime(name).map(|at| (name, at)));
    let dir_times = dir
        .dir_mtimes
        .iter()
        .filter(|_| child_dirs)
        .map(|(name, &at)| (name.as_str(), at));
    let nested_times = dir
        .nested_dir_mtimes
        .iter()
        .filter(|(key, _)| {
            key.split_once('/')
                .is_some_and(|(_, name)| nested_dirs.contains(&name))
        })
        .map(|(key, &at)| (key.as_str(), at));
    let mut newest: Option<(&str, i64)> = None;
    for (name, at) in file_times.chain(dir_times).chain(nested_times) {
        if newest.is_none_or(|(_, best)| at > best) {
            newest = Some((name, at));
        }
    }
    newest.map(|(file, at)| Staleness::EvidenceMtime {
        file: file.to_string(),
        at,
    })
}

/// For a detector whose owner the evidence cannot check yet.
fn never_orphaned(_: &Candidate<'_>) -> bool {
    false
}

/// Whether `path` matches `pattern` component by component: the same number
/// of components, each equal, except that a `*` pattern component matches any
/// one name.
fn matches_pattern(path: &Path, pattern: &Path) -> bool {
    path.components().count() == pattern.components().count()
        && path
            .components()
            .zip(pattern.components())
            .all(|(have, want)| match want {
                Component::Normal(name) if name == "*" => matches!(have, Component::Normal(_)),
                _ => have == want,
            })
}

fn union_over(
    registry: &[Detector],
    pick: fn(&Detector) -> &'static [&'static str],
) -> BTreeSet<&'static str> {
    registry
        .iter()
        .flat_map(|d| pick(d).iter().copied())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Entry, EntryKind, OwnerKind, MAX_READ_BYTES, PNPM_STORE, YARN_CACHE};
    use std::collections::BTreeMap;

    fn remove_tree(c: &Candidate<'_>) -> CleanMethod {
        CleanMethod::RemoveTree {
            path: c.dir.path.clone(),
        }
    }

    fn never(_: &Candidate<'_>) -> bool {
        false
    }

    fn always(_: &Candidate<'_>) -> bool {
        true
    }

    fn no_findings(_: ProbeRun<'_>, _: Vec<(Item, bool)>, _: &HostContext) -> scan::Findings {
        scan::Findings::default()
    }

    fn parse_secs(s: &str) -> Option<i64> {
        s.trim().parse().ok()
    }

    const fn detector(id: &'static str, signature: Signature) -> Detector {
        Detector {
            id,
            label: "Test",
            signature,
            category: Category::BuildArtifacts,
            safety: Safety::Regenerates,
            staleness: StalenessSignal::Unknown,
            files_of_interest: &[],
            files_to_read: &[],
            recurrence_tip: None,
            clean: remove_tree,
            orphaned: never,
            note: None,
        }
    }

    const CACHE: Detector = detector("cache", Signature::CacheDirTag);
    const MARKER: Detector = detector(
        "marker",
        Signature::MarkerBeside {
            dir_name: "target",
            marker: "Cargo.toml",
        },
    );
    const KNOWN: Detector = detector(
        "known",
        Signature::KnownPath {
            path: "~/proj/target",
        },
    );
    const PROBE: Detector = detector(
        "probe",
        Signature::Probe {
            argv: &["/usr/bin/true"],
            claims: None,
            read: no_findings,
        },
    );
    const CLAIMING_PROBE: Detector = detector(
        "claiming-probe",
        Signature::Probe {
            argv: &["/usr/bin/true"],
            claims: Some("/var/lib/x"),
            read: no_findings,
        },
    );

    static ALL_THREE: &[Detector] = &[CACHE, MARKER, KNOWN];
    static MARKER_AND_CACHE: &[Detector] = &[CACHE, MARKER];
    static CACHE_ONLY: &[Detector] = &[CACHE];
    static PROBE_ONLY: &[Detector] = &[PROBE];
    static MARKER_ONLY: &[Detector] = &[MARKER];
    static TIED: &[Detector] = &[
        detector("first", Signature::CacheDirTag),
        detector("second", Signature::CacheDirTag),
    ];
    static TIED_REVERSED: &[Detector] = &[
        detector("second", Signature::CacheDirTag),
        detector("first", Signature::CacheDirTag),
    ];

    const HOME: &str = "/home/ana";

    fn file(name: &str) -> Entry {
        Entry {
            name: name.into(),
            kind: EntryKind::File,
        }
    }

    /// `/home/ana/proj/target`, holding a valid `CACHEDIR.TAG`.
    fn tagged_target() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/proj/target"),
            entries: vec![file(CACHEDIR_TAG)],
            contents: BTreeMap::from([(
                CACHEDIR_TAG.into(),
                format!("{CACHEDIR_TAG_SIGNATURE}\n# a cache\n"),
            )]),
            ..DirEvidence::default()
        }
    }

    /// `/home/ana/proj`, holding `Cargo.toml`.
    fn cargo_project() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/proj"),
            entries: vec![file("Cargo.toml")],
            ..DirEvidence::default()
        }
    }

    static HOST: HostContext = HostContext {
        commands: BTreeSet::new(),
        tool_paths: BTreeMap::new(),
        cargo_target_dirs: BTreeSet::new(),
        steam_libraries: BTreeSet::new(),
        steam_apps: None,
    };

    fn candidate<'a>(
        dir: &'a DirEvidence,
        parent: Option<&'a DirEvidence>,
        project: &'a ProjectContext,
    ) -> Candidate<'a> {
        Candidate {
            dir,
            parent,
            grandparent: None,
            project,
            home: Path::new(HOME),
            host: &HOST,
        }
    }

    fn winner(registry: &'static [Detector], c: Candidate<'_>) -> Option<&'static str> {
        classify_with(registry, c).map(|claim| claim.detector.id)
    }

    #[test]
    fn no_probe_runs_a_removal() {
        for d in REGISTRY {
            if let Signature::Probe { argv, .. } = d.signature {
                assert!(
                    !argv
                        .iter()
                        .any(|a| *a == "uninstall" || a.starts_with("-R") || *a == "prune"),
                    "{}: {argv:?}",
                    d.id
                );
            }
        }
    }

    #[test]
    fn registry_ids_are_unique() {
        let mut seen = BTreeSet::new();
        for d in REGISTRY {
            assert!(seen.insert(d.id), "duplicate detector id {}", d.id);
        }
    }

    #[test]
    fn detector_infos_list_the_registry_in_order_then_cache_remainder_then_file_passes() {
        let ids: Vec<&str> = detector_infos().iter().map(|d| d.id).collect();
        let mut expected: Vec<&str> = REGISTRY.iter().map(|d| d.id).collect();
        expected.extend(["cache-remainder", "vm-image", "large-file"]);
        expected.extend(["libvirt-session", "libvirt-system", "steam-game"]);
        expected.push("agent-worktree");
        assert_eq!(ids, expected);
        assert_eq!(detector_ids(), expected);
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate detector id in {ids:?}");
    }

    #[test]
    fn detector_infos_copy_each_detectors_label_category_and_safety() {
        let infos = detector_infos();
        for (info, d) in infos.iter().zip(REGISTRY) {
            assert_eq!(info.label, d.label);
            assert_eq!(info.category, d.category);
            assert_eq!(info.safety, d.safety);
        }
        let [remainder, image, large, session, system, game, worktree] = &infos[REGISTRY.len()..]
        else {
            panic!("seven passes follow the registry: {infos:?}");
        };
        assert_eq!(remainder.label, cache_remainder::LABEL);
        assert_eq!(remainder.category, cache_remainder::CATEGORY);
        assert_eq!(remainder.safety, Safety::YourCall);
        assert_eq!(image.label, vm_image::LABEL);
        assert_eq!(image.category, Category::LargeFilesGames);
        assert_eq!(image.safety, Safety::YourCall);
        assert_eq!(large.label, large_file::LABEL);
        assert_eq!(large.category, Category::LargeFilesGames);
        assert_eq!(large.safety, Safety::YourCall);
        for (info, label) in [
            (session, libvirt::SESSION_LABEL),
            (system, libvirt::SYSTEM_LABEL),
        ] {
            assert_eq!(info.label, label);
            assert_eq!(info.category, Category::Containers);
            assert_eq!(info.safety, Safety::YourCall);
        }
        assert_eq!(game.label, steam::GAME_LABEL);
        assert_eq!(game.category, Category::LargeFilesGames);
        assert_eq!(game.safety, Safety::YourCall);
        assert_eq!(worktree.label, agent_worktree::LABEL);
        assert_eq!(worktree.category, Category::BuildArtifacts);
        assert_eq!(worktree.safety, Safety::YourCall);
    }

    #[test]
    fn detector_info_serialises_in_camel_case_with_kebab_case_values() {
        let infos = detector_infos();
        let remainder = infos.iter().find(|d| d.id == cache_remainder::ID);
        let json = serde_json::to_value(remainder).expect("serialises");
        assert_eq!(
            json,
            serde_json::json!({
                "id": "cache-remainder",
                "label": "Cache remainder",
                "category": "system-apps",
                "safety": "your-call",
            })
        );
    }

    #[test]
    fn files_to_read_includes_cachedir_tag() {
        assert!(files_to_read().contains(CACHEDIR_TAG));
    }

    #[test]
    fn detector_finds_a_registry_entry_by_id() {
        let found = super::detector("cachedir-tag").map(|d| d.id);
        assert_eq!(found, Some(cachedir_tag::DETECTOR.id));
        assert!(super::detector("nope").is_none());
    }

    #[test]
    fn detector_in_looks_only_in_the_given_registry() {
        let registry: &'static [Detector] = Box::leak(Box::new([
            detector("a", Signature::CacheDirTag),
            detector("b", Signature::CacheDirTag),
        ]));
        assert_eq!(detector_in(registry, "b").map(|d| d.id), Some("b"));
        assert!(detector_in(registry, "cachedir-tag").is_none());
    }

    #[test]
    fn file_helpers_read_the_given_registry() {
        let registry: &'static [Detector] = Box::leak(Box::new([Detector {
            files_of_interest: &["Cargo.lock"],
            files_to_read: &[".python-version"],
            ..detector("a", Signature::CacheDirTag)
        }]));
        assert_eq!(
            files_of_interest_with(registry),
            BTreeSet::from(["Cargo.lock"])
        );
        assert_eq!(
            files_to_read_with(registry),
            BTreeSet::from([".python-version"])
        );
        assert_eq!(files_to_read(), files_to_read_with(REGISTRY));
        assert_eq!(files_of_interest(), files_of_interest_with(REGISTRY));
    }

    #[test]
    fn the_read_bound_covers_the_cachedir_tag_signature() {
        assert_eq!(CACHEDIR_TAG_SIGNATURE.len(), 43);
        assert!(CACHEDIR_TAG_SIGNATURE.len() <= MAX_READ_BYTES);
    }

    #[test]
    fn specificity_ranks_known_path_over_marker_over_cachedir_tag() {
        assert_eq!(KNOWN.signature.specificity(), 3);
        assert_eq!(CONFIGURED.signature.specificity(), 3);
        assert_eq!(MARKER.signature.specificity(), 2);
        assert_eq!(NAMED_TAG.signature.specificity(), 2);
        assert_eq!(CACHE.signature.specificity(), 1);

        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert!(CACHE.matches(&c) && MARKER.matches(&c) && KNOWN.matches(&c));
        assert_eq!(winner(ALL_THREE, c), Some("known"));
        assert_eq!(winner(MARKER_AND_CACHE, c), Some("marker"));
        assert_eq!(winner(CACHE_ONLY, c), Some("cache"));
    }

    fn disabled(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    fn enabled_winner(disabled: &[String], c: Candidate<'_>) -> Option<&'static str> {
        classify_enabled(ALL_THREE, disabled, c).map(|claim| claim.detector.id)
    }

    #[test]
    fn a_disabled_detector_never_wins_and_a_lower_ranked_enabled_one_can() {
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert_eq!(enabled_winner(&[], c), Some("known"));
        assert_eq!(enabled_winner(&disabled(&["known"]), c), Some("marker"));
        assert_eq!(
            enabled_winner(&disabled(&["known", "marker"]), c),
            Some("cache")
        );
        assert_eq!(enabled_winner(&disabled(&["marker"]), c), Some("known"));
        assert_eq!(
            enabled_winner(&disabled(&["known", "marker", "cache"]), c),
            None
        );
        assert_eq!(enabled_winner(&disabled(&["nope"]), c), Some("known"));
    }

    #[test]
    fn a_disabled_tie_winner_hands_the_tie_to_the_next_detector() {
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        let winner = classify_enabled(TIED, &disabled(&["first"]), c).map(|w| w.detector.id);
        assert_eq!(winner, Some("second"));
    }

    #[test]
    fn claimed_by_disabled_asks_whether_the_full_registry_gives_it_to_a_disabled_one() {
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert!(claimed_by_disabled(ALL_THREE, &disabled(&["known"]), c));
        assert!(!claimed_by_disabled(ALL_THREE, &disabled(&["marker"]), c));
        assert!(!claimed_by_disabled(ALL_THREE, &[], c));
        let bare = DirEvidence {
            path: PathBuf::from("/home/ana/proj/src"),
            ..DirEvidence::default()
        };
        let c = candidate(&bare, Some(&parent), &project);
        assert!(!claimed_by_disabled(
            ALL_THREE,
            &disabled(&["known", "marker", "cache"]),
            c
        ));
    }

    #[test]
    fn specificity_ranks_a_configured_target_dir_over_named_tag_over_cachedir_tag() {
        static TARGETS: &[Detector] = &[CACHE, NAMED_TAG, CONFIGURED];
        static TAG_AND_CACHE: &[Detector] = &[CACHE, NAMED_TAG];
        let (dir, parent, project) = (
            cargo_tagged(SHARED),
            bare_parent(SHARED),
            ProjectContext::default(),
        );
        let host = listing(&[SHARED]);
        let c = Candidate {
            host: &host,
            ..candidate(&dir, Some(&parent), &project)
        };
        assert!(CACHE.matches(&c) && NAMED_TAG.matches(&c) && CONFIGURED.matches(&c));
        assert_eq!(winner(TARGETS, c), Some("configured"));
        assert_eq!(winner(TAG_AND_CACHE, c), Some("named-tag"));
    }

    #[test]
    fn a_tie_goes_to_the_earlier_detector() {
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert_eq!(winner(TIED, c), Some("first"));
        assert_eq!(winner(TIED_REVERSED, c), Some("second"));
    }

    #[test]
    fn a_probe_never_matches_a_directory() {
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert!(!PROBE.matches(&c));
        assert_eq!(winner(PROBE_ONLY, c), None);
    }

    #[test]
    fn a_claiming_probe_matches_exactly_its_claimed_dir() {
        let project = ProjectContext::default();
        let at = |path: &str| DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        };
        let (claimed, parent, child) = (at("/var/lib/x"), at("/var/lib"), at("/var/lib/x/y"));
        assert!(CLAIMING_PROBE.matches(&candidate(&claimed, Some(&parent), &project)));
        assert!(!CLAIMING_PROBE.matches(&candidate(&parent, None, &project)));
        assert!(!CLAIMING_PROBE.matches(&candidate(&child, Some(&claimed), &project)));
        assert!(!PROBE.matches(&candidate(&claimed, Some(&parent), &project)));
    }

    #[test]
    fn a_claiming_probe_expands_home() {
        let d = detector(
            "home-probe",
            Signature::Probe {
                argv: &["/usr/bin/true"],
                claims: Some("~/.local/share/x"),
                read: no_findings,
            },
        );
        let (dir, project) = (
            DirEvidence {
                path: PathBuf::from("/home/ana/.local/share/x"),
                ..DirEvidence::default()
            },
            ProjectContext::default(),
        );
        assert!(d.matches(&candidate(&dir, None, &project)));
    }

    #[test]
    fn a_probe_ranks_with_known_paths() {
        assert_eq!(PROBE.signature.specificity(), 3);
        assert_eq!(CLAIMING_PROBE.signature.specificity(), 3);
        assert_eq!(
            CLAIMING_PROBE.signature.specificity(),
            KNOWN.signature.specificity()
        );
    }

    #[test]
    fn a_path_with_a_control_or_bidi_char_is_never_claimed() {
        let (parent, project) = (cargo_project(), ProjectContext::default());
        let clean = tagged_target();
        assert_eq!(
            winner(CACHE_ONLY, candidate(&clean, Some(&parent), &project)),
            Some("cache")
        );
        for name in ["tar\nget", "tar\rget", "\u{202E}tegrat", "tar\u{200B}get"] {
            let dir = DirEvidence {
                path: PathBuf::from("/home/ana/proj").join(name),
                ..tagged_target()
            };
            let c = candidate(&dir, Some(&parent), &project);
            assert!(CACHE.matches(&c), "{name:?}");
            assert_eq!(winner(CACHE_ONLY, c), None, "{name:?}");
        }
    }

    #[test]
    fn a_marker_without_target_sibling_is_not_matched() {
        let dir = tagged_target();
        let project = ProjectContext::default();
        let bare_parent = DirEvidence {
            path: PathBuf::from("/home/ana/proj"),
            entries: vec![file("README.md")],
            ..DirEvidence::default()
        };
        assert_eq!(
            winner(MARKER_ONLY, candidate(&dir, Some(&bare_parent), &project)),
            None
        );
        assert_eq!(winner(MARKER_ONLY, candidate(&dir, None, &project)), None);

        let marker_is_a_dir = DirEvidence {
            entries: vec![Entry {
                name: "Cargo.toml".into(),
                kind: EntryKind::Dir,
            }],
            ..bare_parent
        };
        let c = candidate(&dir, Some(&marker_is_a_dir), &project);
        assert_eq!(winner(MARKER_ONLY, c), None);

        let parent = cargo_project();
        let other_name = DirEvidence {
            path: PathBuf::from("/home/ana/proj/build"),
            ..DirEvidence::default()
        };
        let c = candidate(&other_name, Some(&parent), &project);
        assert_eq!(winner(MARKER_ONLY, c), None);
    }

    #[test]
    fn a_cachedir_tag_needs_the_signature_in_a_regular_file() {
        let (parent, project) = (cargo_project(), ProjectContext::default());
        let valid = tagged_target();
        assert!(CACHE.matches(&candidate(&valid, Some(&parent), &project)));
        let wrong = DirEvidence {
            contents: BTreeMap::from([(CACHEDIR_TAG.into(), "Signature: nope".into())]),
            ..tagged_target()
        };
        assert!(!CACHE.matches(&candidate(&wrong, Some(&parent), &project)));
        let unread = DirEvidence {
            contents: BTreeMap::new(),
            ..tagged_target()
        };
        assert!(!CACHE.matches(&candidate(&unread, Some(&parent), &project)));
        let symlinked = DirEvidence {
            entries: vec![Entry {
                name: CACHEDIR_TAG.into(),
                kind: EntryKind::Symlink,
            }],
            ..tagged_target()
        };
        assert!(!CACHE.matches(&candidate(&symlinked, Some(&parent), &project)));
    }

    const NAMED_TAG: Detector = detector(
        "named-tag",
        Signature::NamedTag {
            dir_name: "target",
            tag_text: CARGO_TAG_TEXT,
        },
    );
    const CONFIGURED: Detector = detector("configured", Signature::ConfiguredTargetDir);

    /// The tag cargo writes into every target dir.
    const CARGO_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n# For information about cache directory tags see https://bford.info/cachedir/\n";

    /// A shared target dir, named `target` so `NamedTag` may match it too.
    const SHARED: &str = "/home/ana/.cache/cargo/target";

    /// The directory at `path`, holding cargo's `CACHEDIR.TAG`.
    fn cargo_tagged(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            entries: vec![file(CACHEDIR_TAG)],
            contents: BTreeMap::from([(CACHEDIR_TAG.into(), CARGO_TAG.into())]),
            ..DirEvidence::default()
        }
    }

    /// The parent of `path`, holding no marker.
    fn bare_parent(path: &str) -> DirEvidence {
        let path = Path::new(path).parent().map(Path::to_path_buf);
        DirEvidence {
            path: path.unwrap_or_default(),
            entries: vec![file("README.md")],
            ..DirEvidence::default()
        }
    }

    /// A host whose configured cargo target dirs are `paths`.
    fn listing(paths: &[&str]) -> HostContext {
        HostContext {
            cargo_target_dirs: paths.iter().map(PathBuf::from).collect(),
            ..HostContext::default()
        }
    }

    #[test]
    fn named_tag_never_matches_on_a_manifest_beside_it_alone() {
        let project = ProjectContext::default();
        let (dir, parent) = (at("/home/ana/proj/target"), cargo_project());
        assert!(!NAMED_TAG.matches(&candidate(&dir, Some(&parent), &project)));
    }

    #[test]
    fn named_tag_matches_on_the_tag_with_or_without_a_manifest_beside_it() {
        let project = ProjectContext::default();
        let path = "/home/ana/proj/target";
        let dir = cargo_tagged(path);
        for parent in [bare_parent(path), cargo_project()] {
            assert!(NAMED_TAG.matches(&candidate(&dir, Some(&parent), &project)));
        }
    }

    #[test]
    fn named_tag_rejects_the_wrong_name_and_a_tag_without_its_text() {
        let project = ProjectContext::default();
        let path = "/home/ana/proj/build";
        let (dir, parent) = (cargo_tagged(path), cargo_project());
        assert!(!NAMED_TAG.matches(&candidate(&dir, Some(&parent), &project)));

        let path = "/home/ana/proj/target";
        let parent = bare_parent(path);
        let foreign = DirEvidence {
            contents: BTreeMap::from([(
                CACHEDIR_TAG.into(),
                format!("{CACHEDIR_TAG_SIGNATURE}\n# created by bazel\n"),
            )]),
            ..cargo_tagged(path)
        };
        assert!(!NAMED_TAG.matches(&candidate(&foreign, Some(&parent), &project)));
        assert!(CACHE.matches(&candidate(&foreign, Some(&parent), &project)));
    }

    #[test]
    fn named_tag_rejects_a_tag_with_an_invalid_signature_line() {
        let project = ProjectContext::default();
        let path = "/home/ana/proj/target";
        let parent = bare_parent(path);
        let unsigned = DirEvidence {
            contents: BTreeMap::from([(
                CACHEDIR_TAG.into(),
                "# This file is a cache directory tag created by cargo.\n".into(),
            )]),
            ..cargo_tagged(path)
        };
        assert!(!NAMED_TAG.matches(&candidate(&unsigned, Some(&parent), &project)));
        let symlinked = DirEvidence {
            entries: vec![Entry {
                name: CACHEDIR_TAG.into(),
                kind: EntryKind::Symlink,
            }],
            ..cargo_tagged(path)
        };
        assert!(!NAMED_TAG.matches(&candidate(&symlinked, Some(&parent), &project)));
    }

    #[test]
    fn named_tag_never_claims_a_protected_root_even_beside_a_manifest() {
        let path = "/home/ana/proj/target";
        for parent in [bare_parent(path), cargo_project()] {
            let parent = &parent;
            let plain = ProjectContext::default();
            let tagged = cargo_tagged(path);
            assert!(NAMED_TAG.matches(&candidate(&tagged, Some(parent), &plain)));

            let with_git = DirEvidence {
                entries: vec![
                    file(CACHEDIR_TAG),
                    Entry {
                        name: ".git".into(),
                        kind: EntryKind::Dir,
                    },
                ],
                ..cargo_tagged(path)
            };
            assert!(!NAMED_TAG.matches(&candidate(&with_git, Some(parent), &plain)));
            let with_git_file = DirEvidence {
                entries: vec![file(CACHEDIR_TAG), file(".git")],
                ..cargo_tagged(path)
            };
            assert!(!NAMED_TAG.matches(&candidate(&with_git_file, Some(parent), &plain)));

            let repo = ProjectContext {
                repo_root: Some(PathBuf::from(path)),
                ..ProjectContext::default()
            };
            assert!(!NAMED_TAG.matches(&candidate(&tagged, Some(parent), &repo)));

            let volume_root = DirEvidence {
                dev: 7,
                ..cargo_tagged(path)
            };
            assert!(!NAMED_TAG.matches(&candidate(&volume_root, Some(parent), &plain)));
        }

        let plain = ProjectContext::default();
        assert!(!NAMED_TAG.matches(&candidate(&cargo_tagged(path), None, &plain)));
    }

    #[test]
    fn a_configured_target_dir_matches_only_a_listed_path_holding_the_cargo_tag() {
        let project = ProjectContext::default();
        let host = listing(&[SHARED, HOME]);
        let on = |dir: &DirEvidence, parent: &DirEvidence| {
            CONFIGURED.matches(&Candidate {
                host: &host,
                ..candidate(dir, Some(parent), &project)
            })
        };
        let parent = bare_parent(SHARED);
        assert!(on(&cargo_tagged(SHARED), &parent));

        let unlisted = "/home/ana/.cache/other/target";
        assert!(!on(&cargo_tagged(unlisted), &bare_parent(unlisted)));

        assert!(!on(&at(SHARED), &parent));
        let foreign = DirEvidence {
            contents: BTreeMap::from([(
                CACHEDIR_TAG.into(),
                format!("{CACHEDIR_TAG_SIGNATURE}\n# created by bazel\n"),
            )]),
            ..cargo_tagged(SHARED)
        };
        assert!(!on(&foreign, &parent));

        assert!(!on(&cargo_tagged(HOME), &bare_parent(HOME)));
    }

    #[test]
    fn a_known_path_expands_tilde_from_home_only() {
        let project = ProjectContext::default();
        let dir = tagged_target();
        let c = candidate(&dir, None, &project);
        assert!(KNOWN.matches(&c));
        let absolute = detector(
            "abs",
            Signature::KnownPath {
                path: "/home/ana/proj/target",
            },
        );
        assert!(absolute.matches(&c));
        let elsewhere = Candidate {
            home: Path::new("/home/bea"),
            ..c
        };
        assert!(!KNOWN.matches(&elsewhere));
        let below = DirEvidence {
            path: PathBuf::from("/home/ana/proj/target/debug"),
            ..DirEvidence::default()
        };
        assert!(!KNOWN.matches(&candidate(&below, None, &project)));
        let not_home = detector(
            "tilde-user",
            Signature::KnownPath {
                path: "~ana/proj/target",
            },
        );
        assert!(!not_home.matches(&c));
    }

    const PATTERN: Detector = detector(
        "pattern",
        Signature::PathPattern {
            patterns: &[
                "~/.cache/mozilla/firefox/*/cache2",
                "~/.config/Code - OSS/Cache",
            ],
        },
    );

    fn at(path: &str) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from(path),
            ..DirEvidence::default()
        }
    }

    #[test]
    fn a_pattern_star_matches_exactly_one_component() {
        let project = ProjectContext::default();
        let matches = |path: &str| PATTERN.matches(&candidate(&at(path), None, &project));
        assert!(matches(
            "/home/ana/.cache/mozilla/firefox/abc.default/cache2"
        ));
        assert!(matches("/home/ana/.cache/mozilla/firefox/*/cache2"));
        assert!(!matches("/home/ana/.cache/mozilla/firefox/cache2"));
        assert!(!matches("/home/ana/.cache/mozilla/firefox/a/b/cache2"));
        assert!(!matches("/home/ana/.cache/mozilla/firefox/abc.default"));
        assert!(!matches(
            "/home/ana/.cache/mozilla/firefox/abc.default/cache2/entries"
        ));
        assert!(!matches(
            "/home/bea/.cache/mozilla/firefox/abc.default/cache2"
        ));
    }

    #[test]
    fn any_one_of_several_patterns_matches_and_literals_may_hold_spaces() {
        let project = ProjectContext::default();
        let matches = |path: &str| PATTERN.matches(&candidate(&at(path), None, &project));
        assert!(matches("/home/ana/.config/Code - OSS/Cache"));
        assert!(!matches("/home/ana/.config/Code/Cache"));
        assert!(!matches("/home/ana/.config/Code - OSS"));
    }

    #[test]
    fn a_path_pattern_ties_with_a_known_path_and_registry_order_decides() {
        static PATTERN_FIRST: &[Detector] = &[
            detector(
                "pattern",
                Signature::PathPattern {
                    patterns: &["~/*/target"],
                },
            ),
            KNOWN,
        ];
        static KNOWN_FIRST: &[Detector] = &[
            KNOWN,
            detector(
                "pattern",
                Signature::PathPattern {
                    patterns: &["~/*/target"],
                },
            ),
        ];
        assert_eq!(PATTERN.signature.specificity(), 3);
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert_eq!(winner(PATTERN_FIRST, c), Some("pattern"));
        assert_eq!(winner(KNOWN_FIRST, c), Some("known"));
    }

    const TOOL: Detector = detector(
        "tool",
        Signature::ToolPath {
            key: PNPM_STORE,
            default: "~/.local/share/pnpm/store",
        },
    );

    fn host_with(path: &str) -> HostContext {
        HostContext {
            tool_paths: BTreeMap::from([(PNPM_STORE.to_string(), PathBuf::from(path))]),
            ..HostContext::default()
        }
    }

    #[test]
    fn a_tool_path_matches_the_host_path_when_given_else_the_default() {
        let project = ProjectContext::default();
        let (default, reported) = (
            at("/home/ana/.local/share/pnpm/store"),
            at("/srv/pnpm/store/v10"),
        );
        let host = host_with("/srv/pnpm/store/v10");
        let with_host = |dir| Candidate {
            host: &host,
            ..candidate(dir, None, &project)
        };
        assert!(TOOL.matches(&with_host(&reported)));
        assert!(!TOOL.matches(&with_host(&default)));
        assert!(TOOL.matches(&candidate(&default, None, &project)));
        assert!(!TOOL.matches(&candidate(&reported, None, &project)));
        let other_key = HostContext {
            tool_paths: BTreeMap::from([(YARN_CACHE.to_string(), PathBuf::from("/srv/yarn"))]),
            ..HostContext::default()
        };
        let c = Candidate {
            host: &other_key,
            ..candidate(&default, None, &project)
        };
        assert!(TOOL.matches(&c));
    }

    #[test]
    fn a_tool_path_ignores_an_unusable_host_path_and_uses_the_default() {
        let project = ProjectContext::default();
        let default = at("/home/ana/.local/share/pnpm/store");
        for unusable in [
            "pnpm/store",
            "/srv/pnpm/../store",
            "/home/ana/../ana/.local/share/pnpm/store",
            "/",
            "/home/ana",
            "/home",
        ] {
            let host = host_with(unusable);
            let c = |dir| Candidate {
                host: &host,
                ..candidate(dir, None, &project)
            };
            assert!(TOOL.matches(&c(&default)), "{unusable}");
            assert!(!TOOL.matches(&c(&at(unusable))), "{unusable}");
        }
    }

    #[test]
    fn a_tool_path_ties_with_a_known_path_and_registry_order_decides() {
        static TOOL_FIRST: &[Detector] = &[
            detector(
                "tool",
                Signature::ToolPath {
                    key: PNPM_STORE,
                    default: "~/proj/target",
                },
            ),
            KNOWN,
        ];
        static KNOWN_FIRST: &[Detector] = &[
            KNOWN,
            detector(
                "tool",
                Signature::ToolPath {
                    key: PNPM_STORE,
                    default: "~/proj/target",
                },
            ),
        ];
        assert_eq!(TOOL.signature.specificity(), 3);
        let (dir, parent, project) = (tagged_target(), cargo_project(), ProjectContext::default());
        let c = candidate(&dir, Some(&parent), &project);
        assert_eq!(winner(TOOL_FIRST, c), Some("tool"));
        assert_eq!(winner(KNOWN_FIRST, c), Some("known"));
    }

    fn starts_with_models(name: &str) -> bool {
        name.starts_with("models--")
    }

    const TOOL_CHILD: Detector = detector(
        "tool-child",
        Signature::ToolPathChild {
            key: PNPM_STORE,
            default: "~/.local/share/pnpm/store",
            accept: starts_with_models,
        },
    );

    #[test]
    fn a_tool_path_child_matches_an_accepted_child_of_the_resolved_path() {
        let project = ProjectContext::default();
        let host = host_with("/srv/pnpm/store");
        let on = |path: &str, host: &HostContext| {
            TOOL_CHILD.matches(&Candidate {
                host,
                ..candidate(&at(path), None, &project)
            })
        };
        let none = HostContext::default();
        assert!(on("/home/ana/.local/share/pnpm/store/models--a", &none));
        assert!(on("/srv/pnpm/store/models--a", &host));
        assert!(!on("/home/ana/.local/share/pnpm/store/models--a", &host));
        assert!(!on("/srv/pnpm/store/models--a", &none));
        for refused in [
            "/home/ana/.local/share/pnpm/store",
            "/home/ana/.local/share/pnpm/store/models--a/blobs",
            "/home/ana/.local/share/pnpm/store/.locks",
            "/home/ana/.local/share/pnpm/models--a",
        ] {
            assert!(!on(refused, &none), "{refused}");
        }
        assert_eq!(TOOL_CHILD.signature.specificity(), 3);
    }

    #[test]
    fn a_tool_path_child_falls_back_to_the_default_for_an_unusable_host_path() {
        let project = ProjectContext::default();
        for unusable in ["pnpm/store", "/srv/../store", "/", "/home"] {
            let host = host_with(unusable);
            let on = |path: &str| {
                TOOL_CHILD.matches(&Candidate {
                    host: &host,
                    ..candidate(&at(path), None, &project)
                })
            };
            assert!(
                on("/home/ana/.local/share/pnpm/store/models--a"),
                "{unusable}"
            );
            assert!(!on(&format!("{unusable}/models--a")), "{unusable}");
        }
    }

    const CHILD_DIR: Detector = Detector {
        staleness: StalenessSignal::ChildDirMtime { dir: "refs" },
        ..detector("child-dir", Signature::CacheDirTag)
    };

    #[test]
    fn child_dir_mtime_reads_the_named_child_dir_of_the_dir_only() {
        let project = ProjectContext::default();
        let dir = with_times(&[("refs", 50)], &[("refs", 100), ("blobs", 900)]);
        let parent = with_times(&[], &[("refs", 800)]);
        assert_eq!(
            CHILD_DIR.staleness_of(&candidate(&dir, Some(&parent), &project)),
            evidence("refs", 100)
        );
        let bare = with_times(&[("refs", 50)], &[("blobs", 900)]);
        assert_eq!(
            CHILD_DIR.staleness_of(&candidate(&bare, Some(&parent), &project)),
            Staleness::Unknown
        );
        assert_eq!(
            CHILD_DIR.staleness_of(&candidate(&bare, None, &project)),
            Staleness::Unknown
        );
    }

    /// Every Item an AI model detector makes is amber, in Large files &
    /// games, and never pre-selected, even orphaned and long unused. So is
    /// every other detector's in that Category, but for Steam's shader
    /// caches, which Steam rebuilds (D273).
    #[test]
    fn model_items_are_the_users_call_and_never_preselected() {
        for d in REGISTRY
            .iter()
            .filter(|d| d.category == Category::LargeFilesGames && d.id != steam::SHADER_CACHE.id)
        {
            assert_eq!(d.safety, Safety::YourCall, "{}", d.id);
        }

        let host = HostContext::default();
        let project = ProjectContext::default();
        let walked = |path: &str, d: &'static Detector| {
            let dir = DirEvidence {
                dir_mtimes: BTreeMap::from([("refs".into(), 0)]),
                ..at(path)
            };
            Claim {
                detector: d,
                candidate: Candidate {
                    host: &host,
                    ..candidate(&dir, None, &project)
                },
            }
            .item(1_000_000_000)
        };
        let mut items = vec![
            walked(
                "/home/ana/.cache/huggingface/hub/models--a--b",
                &hugging_face::DETECTOR,
            ),
            walked("/home/ana/.lmstudio/models/pub/model", &lm_studio::DETECTOR),
        ];
        let stdout = include_str!("../adapters/fixtures/ollama-list.txt");
        let Signature::Probe { read, .. } = ollama::DETECTOR.signature else {
            panic!("ollama is a probe");
        };
        let models = walked("/home/ana/.ollama/models", &ollama::DETECTOR);
        let found = read(ProbeRun::Printed { stdout }, vec![(models, true)], &host);
        items.extend(found.items.into_iter().map(|(i, _)| i));
        assert_eq!(items.len(), 7);

        let mut found = scan::Findings::default();
        for mut item in items {
            assert_eq!(item.safety, Safety::YourCall, "{:?}", item.path);
            assert_eq!(item.category, Category::LargeFilesGames, "{:?}", item.path);
            item.orphaned = true;
            item.staleness = Staleness::Explicit { at: 0 };
            found.items.push((item, true));
        }
        let settings = crate::domain::Settings::default();
        let result = scan::category_result(
            "large-files",
            Category::LargeFilesGames,
            "Large files",
            found,
            1_800_000_000,
            &settings,
        );
        assert_eq!(result.items.len(), 7);
        for i in &result.items {
            assert!(!i.preselected, "{:?}", i.item.path);
        }
    }

    /// Every VM image and large file Item is amber, in Large files & games,
    /// and never pre-selected, even ten years unused.
    #[test]
    fn file_pass_items_are_the_users_call_and_never_preselected() {
        const DECADE: u64 = 10 * 365 * 24 * 60 * 60;
        let now = 1_800_000_000;
        let decade_ago = now - DECADE as i64;
        let file = |path: &str| FileEntry {
            path: PathBuf::from(path),
            size_bytes: 2 << 30,
            modified: Some(decade_ago),
        };
        let home = Path::new("/home/ana");
        let images = vm_image::images(home, &[file("/home/ana/vms/old.qcow2")], &[]);
        let large = large_file::largest(home, &[file("/home/ana/Downloads/old.iso")], &images);
        assert_eq!((images.len(), large.len()), (1, 1));

        let settings = crate::domain::Settings::default();
        let mut found = scan::Findings::default();
        for item in images.into_iter().chain(large) {
            assert_eq!(item.safety, Safety::YourCall, "{:?}", item.path);
            assert_eq!(item.category, Category::LargeFilesGames, "{:?}", item.path);
            assert_eq!(item.staleness.age_secs(now), Some(DECADE));
            assert!(
                !crate::domain::preselected(&item, now, &settings),
                "{:?}",
                item.path
            );
            found.items.push((item, true));
        }
        let result = scan::category_result(
            "large-files",
            Category::LargeFilesGames,
            "Large files",
            found,
            now,
            &settings,
        );
        assert_eq!(result.items.len(), 2);
        for i in &result.items {
            assert!(!i.preselected, "{:?}", i.item.path);
        }
    }

    /// Every toolchain version detector is in the registry and amber.
    #[test]
    fn every_toolchain_detector_is_your_call() {
        for id in [
            "mise-install",
            "asdf-install",
            "nvm-node",
            "pyenv-version",
            "sdkman-candidate",
            "rustup-toolchain",
        ] {
            let d = REGISTRY.iter().find(|d| d.id == id);
            assert_eq!(d.map(|d| d.safety), Some(Safety::YourCall), "{id}");
        }
    }

    const NAMED: Detector = detector(
        "named",
        Signature::DirNamed {
            dir_name: "node_modules",
            accept: always,
        },
    );

    /// `/home/ana/proj/node_modules`, holding a valid `CACHEDIR.TAG`.
    fn tagged_node_modules() -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/proj/node_modules"),
            ..tagged_target()
        }
    }

    #[test]
    fn a_dir_named_matches_its_exact_name_when_accept_holds() {
        let project = ProjectContext::default();
        let dir = tagged_node_modules();
        let bare_parent = at("/home/ana/proj");
        assert!(NAMED.matches(&candidate(&dir, Some(&bare_parent), &project)));
        assert!(NAMED.matches(&candidate(&dir, None, &project)));

        let refusing = detector(
            "refusing",
            Signature::DirNamed {
                dir_name: "node_modules",
                accept: never,
            },
        );
        assert!(!refusing.matches(&candidate(&dir, Some(&bare_parent), &project)));

        for other in ["Node_Modules", "NODE_MODULES", "node_modules2", "node"] {
            let dir = at(&format!("/home/ana/proj/{other}"));
            assert!(
                !NAMED.matches(&candidate(&dir, Some(&bare_parent), &project)),
                "{other}"
            );
        }
    }

    #[test]
    fn a_dir_named_beats_a_cachedir_tag() {
        static CACHE_FIRST: &[Detector] = &[CACHE, NAMED];
        static NAMED_FIRST: &[Detector] = &[NAMED, CACHE];
        assert_eq!(NAMED.signature.specificity(), 2);
        let (dir, parent, project) = (
            tagged_node_modules(),
            at("/home/ana/proj"),
            ProjectContext::default(),
        );
        let c = candidate(&dir, Some(&parent), &project);
        assert!(CACHE.matches(&c) && NAMED.matches(&c));
        assert_eq!(winner(CACHE_FIRST, c), Some("named"));
        assert_eq!(winner(NAMED_FIRST, c), Some("named"));
    }

    const HOLDS: Detector = detector(
        "holds",
        Signature::HoldsFile {
            file: "pyvenv.cfg",
            accept: always,
        },
    );

    /// `path`, holding `pyvenv.cfg` as `kind` and a valid `CACHEDIR.TAG`.
    fn venv_at(path: &str, kind: EntryKind) -> DirEvidence {
        let mut dir = DirEvidence {
            path: PathBuf::from(path),
            ..tagged_target()
        };
        dir.entries.push(Entry {
            name: "pyvenv.cfg".into(),
            kind,
        });
        dir
    }

    #[test]
    fn a_holds_file_matches_only_a_regular_file_of_that_name() {
        let (project, parent) = (ProjectContext::default(), at("/home/ana/proj"));
        let matches =
            |d: &Detector, dir: &DirEvidence| d.matches(&candidate(dir, Some(&parent), &project));
        let named_anything = "/home/ana/proj/whatever";
        assert!(matches(&HOLDS, &venv_at(named_anything, EntryKind::File)));
        assert!(!matches(
            &HOLDS,
            &venv_at(named_anything, EntryKind::Symlink)
        ));
        assert!(!matches(&HOLDS, &venv_at(named_anything, EntryKind::Dir)));
        assert!(!matches(&HOLDS, &at(named_anything)));

        let refusing = detector(
            "refusing",
            Signature::HoldsFile {
                file: "pyvenv.cfg",
                accept: never,
            },
        );
        assert!(!matches(
            &refusing,
            &venv_at(named_anything, EntryKind::File)
        ));
    }

    #[test]
    fn a_holds_file_never_claims_a_protected_root() {
        let path = "/home/ana/proj";
        let (parent, plain) = (at("/home/ana"), ProjectContext::default());
        let venv = venv_at(path, EntryKind::File);
        assert!(HOLDS.matches(&candidate(&venv, Some(&parent), &plain)));
        assert!(!HOLDS.matches(&candidate(&venv, None, &plain)));

        let mut with_git = venv_at(path, EntryKind::File);
        with_git.entries.push(Entry {
            name: ".git".into(),
            kind: EntryKind::Dir,
        });
        assert!(!HOLDS.matches(&candidate(&with_git, Some(&parent), &plain)));
        let mut with_git_file = venv_at(path, EntryKind::File);
        with_git_file.entries.push(file(".git"));
        assert!(!HOLDS.matches(&candidate(&with_git_file, Some(&parent), &plain)));

        let repo = ProjectContext {
            repo_root: Some(PathBuf::from(path)),
            ..ProjectContext::default()
        };
        assert!(!HOLDS.matches(&candidate(&venv, Some(&parent), &repo)));

        let volume_root = DirEvidence {
            dev: 7,
            ..venv_at(path, EntryKind::File)
        };
        assert!(!HOLDS.matches(&candidate(&volume_root, Some(&parent), &plain)));

        let home = venv_at(HOME, EntryKind::File);
        assert!(!HOLDS.matches(&candidate(&home, Some(&at("/home")), &plain)));
    }

    #[test]
    fn a_holds_file_beats_a_cachedir_tag() {
        static CACHE_FIRST: &[Detector] = &[CACHE, HOLDS];
        static HOLDS_FIRST: &[Detector] = &[HOLDS, CACHE];
        assert_eq!(HOLDS.signature.specificity(), 2);
        let (dir, parent, project) = (
            venv_at("/home/ana/proj/.venv", EntryKind::File),
            at("/home/ana/proj"),
            ProjectContext::default(),
        );
        let c = candidate(&dir, Some(&parent), &project);
        assert!(CACHE.matches(&c) && HOLDS.matches(&c));
        assert_eq!(winner(CACHE_FIRST, c), Some("holds"));
        assert_eq!(winner(HOLDS_FIRST, c), Some("holds"));
    }

    #[test]
    fn a_path_pattern_beats_a_holds_file_under_pyenv_versions() {
        const PYENV: Detector = detector(
            "pyenv",
            Signature::PathPattern {
                patterns: &["~/.pyenv/versions/*"],
            },
        );
        static HOLDS_FIRST: &[Detector] = &[HOLDS, PYENV];
        static PYENV_FIRST: &[Detector] = &[PYENV, HOLDS];
        let (dir, parent, project) = (
            venv_at("/home/ana/.pyenv/versions/3.12.1", EntryKind::File),
            at("/home/ana/.pyenv/versions"),
            ProjectContext::default(),
        );
        let c = candidate(&dir, Some(&parent), &project);
        assert!(PYENV.matches(&c) && HOLDS.matches(&c));
        assert_eq!(winner(HOLDS_FIRST, c), Some("pyenv"));
        assert_eq!(winner(PYENV_FIRST, c), Some("pyenv"));
    }

    #[test]
    fn no_venv_is_claimed_by_both_venv_detectors() {
        let venv = |path: &str| DirEvidence {
            path: PathBuf::from(path),
            entries: vec![file("pyvenv.cfg")],
            ..DirEvidence::default()
        };
        let beside = |path: &str, names: &[&str]| DirEvidence {
            path: PathBuf::from(path),
            entries: names.iter().map(|name| file(name)).collect(),
            ..DirEvidence::default()
        };
        let mut projects: Vec<Vec<&str>> = [
            "pyproject.toml",
            "uv.lock",
            "poetry.lock",
            "requirements.txt",
            "requirements-dev.txt",
        ]
        .iter()
        .map(|name| vec![*name])
        .collect();
        projects.push(vec![]);
        projects.push(vec!["notes.txt"]);
        let tool_roots = [
            "/home/ana/.local/share/pipx/venvs",
            "/home/ana/.local/pipx/venvs",
            "/home/ana/.local/share/uv/tools",
        ];
        let project = ProjectContext::default();
        for names in &projects {
            for root in ["/home/ana/proj"].iter().chain(&tool_roots) {
                let (dir, parent) = (venv(&format!("{root}/x")), beside(root, names));
                let c = candidate(&dir, Some(&parent), &project);
                let claimed: Vec<&str> = [python_venv::DETECTOR, python_venv_unmanaged::DETECTOR]
                    .iter()
                    .filter(|d| d.matches(&c))
                    .map(|d| d.id)
                    .collect();
                let guarded = tool_roots.contains(root);
                let expected = usize::from(!guarded);
                assert_eq!(claimed.len(), expected, "{root} beside {names:?}");
                assert_eq!(winner(REGISTRY, c), claimed.first().copied());
            }
        }
    }

    #[test]
    fn store_root_strips_only_a_trailing_v_and_digits() {
        let root = |p: &str| store_root(Path::new(p)).to_path_buf();
        assert_eq!(root("/p/store/v10"), PathBuf::from("/p/store"));
        assert_eq!(root("/p/store/v6"), PathBuf::from("/p/store"));
        assert_eq!(root("/p/store"), PathBuf::from("/p/store"));
        assert_eq!(root("/c/yarn"), PathBuf::from("/c/yarn"));
        assert_eq!(root("/p/store/vx"), PathBuf::from("/p/store/vx"));
        assert_eq!(root("/p/store/v"), PathBuf::from("/p/store/v"));
        assert_eq!(root("/p/store/v1x"), PathBuf::from("/p/store/v1x"));
    }

    #[test]
    fn staleness_reads_the_named_mtime_from_the_dir_then_the_parent() {
        let d = Detector {
            staleness: StalenessSignal::EvidenceMtime { file: "Cargo.lock" },
            ..detector("mtime", Signature::CacheDirTag)
        };
        let project = ProjectContext::default();
        let with_lock = |path: &str, at: i64| DirEvidence {
            path: PathBuf::from(path),
            mtimes: BTreeMap::from([("Cargo.lock".into(), at)]),
            ..DirEvidence::default()
        };
        let dir = with_lock("/home/ana/proj/target", 100);
        let parent = with_lock("/home/ana/proj", 200);
        let bare_dir = DirEvidence::default();
        let bare_parent = DirEvidence::default();
        let mtime = |at| Staleness::EvidenceMtime {
            file: "Cargo.lock".into(),
            at,
        };

        assert_eq!(
            d.staleness_of(&candidate(&dir, Some(&parent), &project)),
            mtime(100)
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare_dir, Some(&parent), &project)),
            mtime(200)
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare_dir, Some(&bare_parent), &project)),
            Staleness::Unknown
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare_dir, None, &project)),
            Staleness::Unknown
        );
        assert_eq!(
            CACHE.staleness_of(&candidate(&dir, Some(&parent), &project)),
            Staleness::Unknown
        );
    }

    #[test]
    fn first_mtime_takes_the_first_dir_hit_else_the_first_parent_hit() {
        let d = Detector {
            staleness: StalenessSignal::FirstMtime {
                in_dir: &[".hidden.lock", "inner.lock"],
                in_parent: &["a.lock", "b.lock"],
            },
            ..detector("first", Signature::CacheDirTag)
        };
        let project = ProjectContext::default();
        let with = |files: &[(&str, i64)]| DirEvidence {
            mtimes: files.iter().map(|&(f, at)| (f.into(), at)).collect(),
            ..DirEvidence::default()
        };
        let mtime = |file: &str, at| Staleness::EvidenceMtime {
            file: file.into(),
            at,
        };
        let both_inner = with(&[("inner.lock", 10), (".hidden.lock", 20)]);
        let only_second_inner = with(&[("inner.lock", 10)]);
        let both_parent = with(&[("b.lock", 30), ("a.lock", 40)]);
        let only_second_parent = with(&[("b.lock", 30)]);
        let parent_names = with(&[("a.lock", 50)]);
        let dir_names = with(&[("inner.lock", 60)]);
        let bare = DirEvidence::default();

        assert_eq!(
            d.staleness_of(&candidate(&both_inner, Some(&both_parent), &project)),
            mtime(".hidden.lock", 20)
        );
        assert_eq!(
            d.staleness_of(&candidate(&only_second_inner, Some(&both_parent), &project)),
            mtime("inner.lock", 10)
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare, Some(&both_parent), &project)),
            mtime("a.lock", 40)
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare, Some(&only_second_parent), &project)),
            mtime("b.lock", 30)
        );
        // Each list is looked up only in its own place.
        assert_eq!(
            d.staleness_of(&candidate(&parent_names, Some(&dir_names), &project)),
            Staleness::Unknown
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare, Some(&bare), &project)),
            Staleness::Unknown
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare, None, &project)),
            Staleness::Unknown
        );
    }

    #[test]
    fn staleness_parses_the_named_file_from_the_dir_then_the_parent() {
        let d = Detector {
            staleness: StalenessSignal::ParsedTimestamp {
                file: "stamp",
                parse: parse_secs,
            },
            ..detector("parsed", Signature::CacheDirTag)
        };
        let project = ProjectContext::default();
        let with_stamp = |content: &str| DirEvidence {
            contents: BTreeMap::from([("stamp".into(), content.into())]),
            ..DirEvidence::default()
        };
        let (dir, parent, garbled) = (with_stamp("100"), with_stamp("200\n"), with_stamp("x"));
        let bare = DirEvidence::default();

        assert_eq!(
            d.staleness_of(&candidate(&dir, Some(&parent), &project)),
            Staleness::Explicit { at: 100 }
        );
        assert_eq!(
            d.staleness_of(&candidate(&bare, Some(&parent), &project)),
            Staleness::Explicit { at: 200 }
        );
        assert_eq!(
            d.staleness_of(&candidate(&garbled, Some(&parent), &project)),
            Staleness::Explicit { at: 200 }
        );
        assert_eq!(
            d.staleness_of(&candidate(&garbled, Some(&bare), &project)),
            Staleness::Unknown
        );
    }

    const NEWEST: Detector = Detector {
        staleness: StalenessSignal::NewestMtime {
            files: &[".rustc_info.json", "CACHEDIR.TAG"],
            child_dirs: true,
            nested_dirs: &["deps", "incremental"],
        },
        ..detector("newest", Signature::CacheDirTag)
    };

    fn with_times(files: &[(&str, i64)], dirs: &[(&str, i64)]) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/proj/target"),
            mtimes: files.iter().map(|&(n, at)| (n.into(), at)).collect(),
            dir_mtimes: dirs.iter().map(|&(n, at)| (n.into(), at)).collect(),
            ..DirEvidence::default()
        }
    }

    fn evidence(file: &str, at: i64) -> Staleness {
        Staleness::EvidenceMtime {
            file: file.into(),
            at,
        }
    }

    #[test]
    fn newest_mtime_picks_the_newest_file_or_child_dir() {
        let project = ProjectContext::default();
        let newest = |dir: &DirEvidence| NEWEST.staleness_of(&candidate(dir, None, &project));

        let dir_wins = with_times(
            &[(".rustc_info.json", 100), ("CACHEDIR.TAG", 150)],
            &[("debug", 300), ("release", 200)],
        );
        assert_eq!(newest(&dir_wins), evidence("debug", 300));

        let file_wins = with_times(
            &[(".rustc_info.json", 100), ("CACHEDIR.TAG", 400)],
            &[("debug", 300)],
        );
        assert_eq!(newest(&file_wins), evidence("CACHEDIR.TAG", 400));

        let files_only = Detector {
            staleness: StalenessSignal::NewestMtime {
                files: &[".rustc_info.json"],
                child_dirs: false,
                nested_dirs: &[],
            },
            ..detector("files-only", Signature::CacheDirTag)
        };
        assert_eq!(
            files_only.staleness_of(&candidate(&dir_wins, None, &project)),
            evidence(".rustc_info.json", 100)
        );
    }

    #[test]
    fn newest_mtime_compares_the_listed_dirs_inside_each_child_dir_last() {
        let project = ProjectContext::default();
        let newest = |dir: &DirEvidence| NEWEST.staleness_of(&candidate(dir, None, &project));
        let nested = |dir: DirEvidence, nested: &[(&str, i64)]| DirEvidence {
            nested_dir_mtimes: nested.iter().map(|&(k, at)| (k.into(), at)).collect(),
            ..dir
        };
        let base = || {
            with_times(
                &[(".rustc_info.json", 100)],
                &[("debug", 200), ("doc", 150)],
            )
        };

        let deps_wins = nested(base(), &[("debug/deps", 300), ("release/deps", 250)]);
        assert_eq!(newest(&deps_wins), evidence("debug/deps", 300));

        let unlisted = nested(base(), &[("debug/.fingerprint", 900), ("debug/build", 900)]);
        assert_eq!(newest(&unlisted), evidence("debug", 200));

        let older = nested(base(), &[("debug/deps", 180)]);
        assert_eq!(newest(&older), evidence("debug", 200));

        let tie = nested(base(), &[("debug/incremental", 200), ("debug/deps", 200)]);
        assert_eq!(newest(&tie), evidence("debug", 200));

        let nested_tie = nested(
            with_times(&[], &[]),
            &[("release/deps", 200), ("debug/incremental", 200)],
        );
        assert_eq!(newest(&nested_tie), evidence("debug/incremental", 200));
    }

    #[test]
    fn nested_dirs_of_interest_are_cargo_s_profile_subdirs() {
        assert_eq!(
            nested_dirs_of_interest(),
            BTreeSet::from(["deps", ".fingerprint", "incremental"])
        );
    }

    #[test]
    fn newest_mtime_never_reads_the_parent() {
        let project = ProjectContext::default();
        let dir = with_times(&[(".rustc_info.json", 100)], &[]);
        let parent = DirEvidence {
            path: PathBuf::from("/home/ana/proj"),
            ..with_times(&[(".rustc_info.json", 900)], &[("target", 900)])
        };
        assert_eq!(
            NEWEST.staleness_of(&candidate(&dir, Some(&parent), &project)),
            evidence(".rustc_info.json", 100)
        );
        let bare = DirEvidence::default();
        assert_eq!(
            NEWEST.staleness_of(&candidate(&bare, Some(&parent), &project)),
            Staleness::Unknown
        );
    }

    #[test]
    fn newest_mtime_with_nothing_recorded_is_unknown() {
        let project = ProjectContext::default();
        let unrelated = with_times(&[("Cargo.lock", 500)], &[]);
        assert_eq!(
            NEWEST.staleness_of(&candidate(&unrelated, None, &project)),
            Staleness::Unknown
        );
    }

    #[test]
    fn newest_mtime_breaks_a_tie_by_order() {
        let project = ProjectContext::default();
        let newest = |dir: &DirEvidence| NEWEST.staleness_of(&candidate(dir, None, &project));

        let files_tie = with_times(&[("CACHEDIR.TAG", 200), (".rustc_info.json", 200)], &[]);
        assert_eq!(newest(&files_tie), evidence(".rustc_info.json", 200));

        let file_and_dir_tie = with_times(&[("CACHEDIR.TAG", 200)], &[("debug", 200)]);
        assert_eq!(newest(&file_and_dir_tie), evidence("CACHEDIR.TAG", 200));

        let dirs_tie = with_times(&[], &[("release", 200), ("debug", 200)]);
        assert_eq!(newest(&dirs_tie), evidence("debug", 200));
    }

    fn holding(entries: &[(&str, EntryKind)]) -> DirEvidence {
        DirEvidence {
            path: PathBuf::from("/home/ana/.cargo/registry"),
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.into(),
                    kind,
                })
                .collect(),
            ..DirEvidence::default()
        }
    }

    fn rm(paths: &[&str]) -> CleanMethod {
        CleanMethod::ToolCommand {
            argv: ["rm", "-rf", "--one-file-system", "--"]
                .iter()
                .chain(paths)
                .map(|a| a.to_string())
                .collect(),
        }
    }

    #[test]
    fn remove_present_removes_the_present_subdirs_sorted() {
        let project = ProjectContext::default();
        let dir = holding(&[
            ("src", EntryKind::Dir),
            ("index", EntryKind::Dir),
            ("cache", EntryKind::Dir),
            ("other", EntryKind::Dir),
        ]);
        assert_eq!(
            remove_present(&candidate(&dir, None, &project), &["src", "cache", "index"]),
            rm(&[
                "/home/ana/.cargo/registry/cache",
                "/home/ana/.cargo/registry/index",
                "/home/ana/.cargo/registry/src",
            ])
        );
    }

    #[test]
    fn remove_present_skips_absent_and_symlinked_subdirs() {
        let project = ProjectContext::default();
        let dir = holding(&[
            ("cache", EntryKind::Symlink),
            ("index", EntryKind::File),
            ("src", EntryKind::Dir),
        ]);
        assert_eq!(
            remove_present(
                &candidate(&dir, None, &project),
                &["cache", "index", "src", "absent"]
            ),
            rm(&["/home/ana/.cargo/registry/src"])
        );
    }

    #[test]
    fn remove_present_with_none_present_removes_the_tree() {
        let project = ProjectContext::default();
        let dir = holding(&[("cache", EntryKind::Symlink), ("other", EntryKind::Dir)]);
        assert_eq!(
            remove_present(&candidate(&dir, None, &project), &["cache", "index", "src"]),
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/.cargo/registry")
            }
        );
    }

    #[test]
    fn a_claim_becomes_an_item_through_its_detector() {
        static ORPHAN: Detector = Detector {
            id: "orphan",
            label: "Orphan",
            signature: Signature::CacheDirTag,
            category: Category::PackageCaches,
            safety: Safety::YourCall,
            staleness: StalenessSignal::EvidenceMtime { file: "Cargo.lock" },
            files_of_interest: &[],
            files_to_read: &[],
            recurrence_tip: Some(RecurrenceTip {
                text: "tip",
                snippet: "snippet",
            }),
            clean: remove_tree,
            orphaned: always,
            note: Some("Close it first."),
        };
        let dir = DirEvidence {
            mtimes: BTreeMap::from([("Cargo.lock".into(), 42)]),
            ..tagged_target()
        };
        let project = ProjectContext::default();
        let claim = Claim {
            detector: &ORPHAN,
            candidate: candidate(&dir, None, &project),
        };
        let item = claim.item(4096);
        assert_eq!(item.path, PathBuf::from("/home/ana/proj/target"));
        assert_eq!(item.category, Category::PackageCaches);
        assert_eq!(item.safety, Safety::YourCall);
        assert_eq!(
            item.clean,
            CleanMethod::RemoveTree {
                path: PathBuf::from("/home/ana/proj/target")
            }
        );
        assert_eq!(item.size_bytes, 4096);
        assert_eq!(
            item.staleness,
            Staleness::EvidenceMtime {
                file: "Cargo.lock".into(),
                at: 42
            }
        );
        assert!(item.orphaned);
        assert_eq!(item.detector, "orphan");
        assert_eq!(item.label, "Orphan");
        assert_eq!(item.recurrence_tip, ORPHAN.recurrence_tip);
        assert_eq!(item.note, Some("Close it first."));
        assert_eq!(item.project, None);
        assert_eq!(item.owner, None);
    }

    #[test]
    fn a_claims_item_carries_its_candidates_project_group() {
        let dir = tagged_target();
        let project = ProjectContext {
            repo_root: Some(PathBuf::from("/home/ana/proj-wt")),
            worktree_of: Some(PathBuf::from("/home/ana/proj")),
            ..ProjectContext::default()
        };
        let claim = Claim {
            detector: &REGISTRY[0],
            candidate: candidate(&dir, None, &project),
        };
        assert_eq!(
            claim.item(0).project,
            Some(ProjectGroup::Worktree {
                repo_root: PathBuf::from("/home/ana/proj-wt"),
                worktree_of: PathBuf::from("/home/ana/proj"),
            })
        );
    }

    #[test]
    fn only_a_build_artifacts_item_gets_an_owner() {
        let (dir, parent) = (tagged_target(), cargo_project());
        let project = ProjectContext {
            repo_root: Some(PathBuf::from("/home/ana/proj")),
            ..ProjectContext::default()
        };
        let item_of = |detector: &'static Detector| {
            Claim {
                detector,
                candidate: candidate(&dir, Some(&parent), &project),
            }
            .item(1)
        };

        let tagged = item_of(&cachedir_tag::DETECTOR);
        assert_ne!(tagged.category, Category::BuildArtifacts);
        assert_eq!(tagged.owner, None);

        static BUILD: Detector = detector("build", Signature::CacheDirTag);
        let built = item_of(&BUILD);
        assert_eq!(
            built.owner,
            Some(Owner {
                kind: OwnerKind::Repo,
                group: Some(PathBuf::from("/home/ana/proj")),
                worktree: None,
            })
        );
    }

    #[test]
    fn file_lists_are_unions_over_the_registry() {
        static LISTS: &[Detector] = &[
            Detector {
                files_of_interest: &["Cargo.lock"],
                files_to_read: &[CACHEDIR_TAG],
                ..detector("a", Signature::CacheDirTag)
            },
            Detector {
                files_of_interest: &["Cargo.lock", "package-lock.json"],
                files_to_read: &[".python-version"],
                ..detector("b", Signature::CacheDirTag)
            },
        ];
        assert_eq!(
            union_over(LISTS, |d| d.files_of_interest),
            BTreeSet::from(["Cargo.lock", "package-lock.json"])
        );
        assert_eq!(
            union_over(LISTS, |d| d.files_to_read),
            BTreeSet::from([CACHEDIR_TAG, ".python-version"])
        );
    }

    #[test]
    fn nested_dirs_are_a_union_over_newest_mtime_detectors() {
        static SIGNALS: &[Detector] = &[
            Detector {
                staleness: StalenessSignal::NewestMtime {
                    files: &[],
                    child_dirs: true,
                    nested_dirs: &["deps", "incremental"],
                },
                ..detector("a", Signature::CacheDirTag)
            },
            Detector {
                staleness: StalenessSignal::NewestMtime {
                    files: &[],
                    child_dirs: false,
                    nested_dirs: &["deps", ".fingerprint"],
                },
                ..detector("b", Signature::CacheDirTag)
            },
            Detector {
                staleness: StalenessSignal::EvidenceMtime { file: "deps" },
                ..detector("c", Signature::CacheDirTag)
            },
        ];
        assert_eq!(
            union_over(SIGNALS, nested_dirs),
            BTreeSet::from(["deps", "incremental", ".fingerprint"])
        );
    }
}
