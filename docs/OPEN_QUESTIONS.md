# Open questions

Questions that have to be answered before the feature that depends on them is
built. When one is settled, record the answer in [DECISIONS.md](DECISIONS.md) and
remove the section here.

## 1. Scanner implementation

**Pending cold-cache numbers only.** The std walker ships ([D26](DECISIONS.md)); the
jwalk contestant was waived at the gate. To fill the cold rows of D25:

`cargo run -p leteo-bench --release -- --cold /`, then
`cargo run -p leteo-bench --release -- --cold "$HOME"`. Before each run, the bench
prints `sync; echo 3 | sudo tee /proc/sys/vm/drop_caches` and waits for Enter. The
bench never runs that command itself.

D25 lists the thresholds that would change the outcome. Once both rows are recorded,
remove this section.

## 5. Scheduled scan with a desktop notification

**Post-1.0.**

**Question.** Should Leteo scan on a schedule and notify the user when space can
be reclaimed?

**Options.**

- A systemd user timer that runs a Scan and sends a desktop notification.
- An autostart entry that does the same at login.
- No scheduled scan; the user opens Leteo when they want one.

**What would decide it.** Either option sits next to the "no background daemon"
exclusion, so it needs an explicit decision to relax it. It would also be the
first new plugin and the first capability change past `core:default`, both
AGENTS.md §6 Gates.

## 6. ZFS and multi-device bcachefs Volumes

**Question.** How should a filesystem without a UUID become a Volume? ZFS
datasets (source `pool/dataset`) and multi-device bcachefs get no UUID from
`findmnt`, so D40's "No UUID, no Volume" drops them ([D41](DECISIONS.md)). A ZFS
root is missing from the picker.

**Options.**

- Key a ZFS Volume by its pool, read from the source or from `zpool`, with
  its datasets as the Volume's mounts, as btrfs subvolumes are.
- Key a UUID-less filesystem by its source, one Volume per source.
- Keep dropping them, and say so in the picker's empty state.

**What would decide it.** Whether a pool or a dataset is the unit whose space
the user reclaims, and whether its sizes come from `findmnt` or need `zpool` or
`bcachefs` as new detection tools. A real capture from a ZFS and a multi-device
bcachefs machine, to become core fixtures.

## 7. Pinning the working directory, environment and config of a tool Step

**For the run engine.** A Step has no working-directory or environment field, so
neither the Plan nor its fingerprint pins them ([D67](DECISIONS.md),
[D112](DECISIONS.md)).

**Question.** How does the Run make sure a tool command removes the tree its Step
shows, when uv, cargo and bun read where that tree is from outside the argv?

- uv reads `cache-dir` from `uv.toml` or `pyproject.toml` `[tool.uv]` in the
  working directory and its ancestors, from `~/.config/uv/uv.toml`, and from
  `UV_CACHE_DIR` and `UV_CONFIG_FILE`. A listed `uv cache clean` names its
  `--cache-dir`, which wins over all of them, but a config file can still change
  how uv behaves.
- cargo reads `build.build-dir`, which `cargo clean` also removes, from
  `.cargo/config.toml` in the working directory and its ancestors, from
  `$CARGO_HOME/config.toml`, and from `CARGO_BUILD_BUILD_DIR`. The argv cannot pin it
  without admitting `--config`, which D64 refused.
- npm reads `cache` from `~/.npmrc`, a project `.npmrc` and `NPM_CONFIG_CACHE`. They
  don't matter: a listed `npm cache clean --force` names its `--cache`, which wins
  over all of them.
- pnpm reads `store-dir` from its rc file and `.npmrc`, and yarn v1 reads
  `cache-folder` from `.yarnrc` and `YARN_CACHE_FOLDER`. Both are pinned the same
  way: a listed `pnpm store prune` names its `--store-dir`, and a listed
  `yarn cache clean` its `--cache-folder`.
- bun reads its cache dir from `BUN_INSTALL_CACHE_DIR` and from `install.cache.dir`
  in `bunfig.toml`, global or in the working directory. `bun pm cache rm` has no
  known flag to pin it, so it is **unpinned**, like cargo's build-dir.

**What is settled.** The Run starts every tool command from a fixed working
directory and with `CARGO_BUILD_BUILD_DIR`, `UV_CACHE_DIR`, `UV_CONFIG_FILE` and
`BUN_INSTALL_CACHE_DIR` removed from its environment. That directory is outside
any project, so no project `.npmrc`, `bunfig.toml`, `.cargo/config.toml` or
`packageManager` field applies.

**A hard prerequisite of the Run engine.** `bun pm cache rm` names no tree
([D112](DECISIONS.md)), so the scrubbed environment and the fixed working
directory are the only things keeping it on the `~/.bun/install/cache` the Step
shows (AGENTS §2). The Run ticket must not run a tool Step until it enforces
both, and it must refuse the bun Step, not run it, whenever it cannot. If that
proves impractical, bun switches to the pinned `RemoveTree` that is already its
fallback.

**yarn berry and Corepack.** `--cache-folder` is a yarn v1 flag. Under yarn 2
or later, installed globally or picked by Corepack from a `packageManager` field
in the working directory, `yarn cache clean --cache-folder <root>` fails before
it removes anything. That fails safe, but the Step shows as failed. The fixed
working directory above keeps Corepack from choosing berry; a global berry still
fails. Either the host probe records yarn's major version and the detector falls
back to `RemoveTree` for 2 and later, or the Run reports the failure as it is.

**What is open.** The user's and the project's config files still apply:
`~/.config/uv/uv.toml`, `$CARGO_HOME/config.toml`, any `.cargo/config.toml` in
the manifest's directory or above it, and the global `bunfig.toml`. Any of them can
move the removed tree. The Run preflight has to account for them.

**Options.**

- Read those files in the preflight and refuse the Step, or show the extra tree, when
  one sets `cache-dir`, `build.build-dir` or `install.cache.dir`.
- Run uv with `--no-config` and cargo with its build-dir pinned to the target dir,
  which adds them to the allowlist rows and changes the shown argv.
- Accept the gap and say in the Step's detail that a config file can widen it.

**What would decide it.** Whether the preflight may read config files outside the
Scan, and how the Reconciliation reports a tree that was not shown.

**Not yet written, and owed as a follow-up ticket: the `pnpm store path` and
`yarn cache dir` probes.** Until
`src-tauri` runs them and fills `HostContext::tool_paths` (`PNPM_STORE`,
`YARN_CACHE`), the pnpm and yarn detectors claim only their default paths
([D111](DECISIONS.md)). A store or cache that a config moved elsewhere is not found,
and so never shown or removed. The probes need the same bounded runner as the
Scan's other probes, and a decision on what a failed or slow probe means for the
Scan.

## 8. Docker data outside /var/lib/docker

**For the Containers screen.** `docker` claims `/var/lib/docker`, and its probe
runs only on the Volume whose walk claimed that path ([D105](DECISIONS.md)).

**Question.** How should Leteo show Docker data that does not live in a
directory at `/var/lib/docker`?

- A custom `data-root` in `/etc/docker/daemon.json` puts it elsewhere.
- A symlinked `/var/lib/docker` points elsewhere, and the walk never follows a
  symlink ([D108](DECISIONS.md)).
- Rootless Docker keeps it in `~/.local/share/docker` behind
  `$XDG_RUNTIME_DIR/docker.sock`, which the pinned rootful socket does not
  reach ([D107](DECISIONS.md)).

**What is settled.** In all three, the walk claims nothing, D105 keeps the probe
from running on any Volume, and Docker shows nothing.

**What is open.** A Category D105 kept from probing is indistinguishable from one
where Docker has nothing to free: no Items, no error, no `denied`, no readings.
The user cannot tell "not probed on this Volume" from "nothing to free".

**Options.**

- Resolve the `/var/lib/docker` symlink's target in the host context and claim
  that path, on the Volume that holds it.
- Read `DockerRootDir` from `docker info` and claim that path, which also covers
  a custom `data-root`.
- Add a Category signal for "probe not run on this Volume", so the screen can
  say "Docker data lives on another Volume" instead of an empty state.

**What would decide it.** Whether the host context may resolve a symlink or run
`docker info` before the walk, and how often relocated or rootless Docker shows
up on the machines Leteo targets.
