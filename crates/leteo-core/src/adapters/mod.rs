//! Adapters that are pure: parsers and formatters that turn values into
//! other values, with no filesystem, process or network access.
//!
//! - [`pairs`]: the tokenizer for util-linux `-P` output.
//! - [`findmnt`]: the parser for `findmnt -P -b` output into mount rows.
//! - [`mountinfo`]: the parser for `/proc/<pid>/mountinfo` into the live
//!   mount points and their filesystem types.
//! - [`lsblk`]: the parser for `lsblk -P -b -s` output into block rows, and
//!   the walk that tells whether a source device sits on LUKS.
//! - [`volumes`]: the assembler that groups findmnt and lsblk rows into
//!   Volumes.
//! - [`pacman`]: the parsers for `pacman -Qdtq` output into the set of
//!   orphan package names, and for `pacman -Qi` output into each package's
//!   name, version and installed size; the parser for a package cache listing
//!   and for cache file names, the alpm version order, and the bytes a trim to
//!   the newest version of each package would reclaim.
//! - [`flatpak`]: the parser for `flatpak list --runtime` rows and their
//!   decimal sizes.
//! - [`cargo_config`]: the parser for a cargo config file into its
//!   `build.target-dir`, resolved against home.
//! - [`go_env`]: the parser for `go env GOCACHE` / `go env GOMODCACHE`
//!   output into the cache path go resolved.
//! - [`nuget_locals`]: the parser for `dotnet nuget locals global-packages
//!   --list` output into the global packages folder NuGet resolved.
//! - [`ccache`]: the parser for `ccache -k cache_dir` output into the cache
//!   directory ccache resolved.
//! - [`snapshots`]: the parsers for `findmnt -no FSROOT /` and
//!   `btrfs subvolume get-default /` into snapper snapshot numbers, and for
//!   `btrfs subvolume list -s` into a filesystem's snapshot subvolumes, and
//!   for `btrfs qgroup show --raw -e` into level-0 qgroup sizes, with the
//!   classifier that tells quotas off from a failed run.
//! - [`snapper`]: the RFC 4180 parser for `snapper --csvout list` output
//!   into the snapshots of one snapper config.
//! - [`git`]: the parsers for a linked worktree's `.git` file and for a
//!   reflog line's commit time.
//! - [`docker`]: the parsers for `docker system df` rows and their decimal
//!   sizes, and the classifier for a failed `docker` command's stderr.
//! - [`podman`]: the parser for `podman system df` rows, read by docker's
//!   rules.
//! - [`ollama`]: the parser for `ollama list` rows and their decimal sizes,
//!   and where a listed model's manifest sits.
//! - [`pins`]: the parsers for toolchain pin files (`.tool-versions`, …)
//!   into the pins a project holds.
//! - [`toolchain_defaults`]: the parsers for the version managers' global
//!   defaults (rustup's `settings.toml`, SDKMAN!'s `current` link text) into
//!   the pins they hold.
//! - [`df`]: the parser for `df -B1 --output=avail` output into the bytes
//!   available on each filesystem named.
//! - [`virsh`]: whether a file is a volume `virsh vol-list` lists.
//! - [`journalctl`]: the parser for `journalctl --disk-usage` into the bytes
//!   the journals take up, and the classifier for a journal permission denial.
//! - [`coredumpctl`]: the count of core dumps `coredumpctl list` lists.
//! - [`vdf`]: the parser for Valve's KeyValues text, with the readers for
//!   Steam's `libraryfolders.vdf` into library paths and an
//!   `appmanifest_<appid>.acf` into an installed game.
//! - [`yarn`]: whether `yarn --version` names yarn 1.
//!
//! Adapters that touch the outside world live in `src-tauri/src/adapters/`
//! or in `crates/leteo-helper`, never here (D5), and implement a trait from
//! [`crate::ports`] when a domain rule needs one. They run the tool and hand
//! its text to the parsers in this module.

pub mod cargo_config;
pub mod ccache;
pub mod coredumpctl;
pub mod df;
pub mod docker;
pub mod findmnt;
pub mod flatpak;
pub mod git;
pub mod go_env;
pub mod journalctl;
pub mod lsblk;
pub mod mountinfo;
pub mod nuget_locals;
pub mod ollama;
pub mod pacman;
pub mod pairs;
pub mod pins;
pub mod podman;
pub mod snapper;
pub mod snapshots;
mod toml_subset;
pub mod toolchain_defaults;
pub mod vdf;
pub mod virsh;
pub mod volumes;
pub mod yarn;
