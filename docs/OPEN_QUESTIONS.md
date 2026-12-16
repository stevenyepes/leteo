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
new plugin and a capability change past `core:default` and the `steam://`
opener scope, both AGENTS.md §6 Gates.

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

**For the run engine's preflight.** A Step has no working-directory or environment
field, so neither the Plan nor its fingerprint pins them ([D67](DECISIONS.md),
[D112](DECISIONS.md)). The Run pins them instead ([D133](DECISIONS.md)); config
files are what is left.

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

**What is settled.** The Run ([D133](DECISIONS.md)) spawns every Step with `/` as
its working directory, `PATH=/usr/bin`, and `BUN_INSTALL_CACHE_DIR`,
`CARGO_BUILD_BUILD_DIR`, `UV_CACHE_DIR` and `UV_CONFIG_FILE` removed from its
environment; the rest of the environment, `HOME` included, is kept. So no project
`.npmrc`, `bunfig.toml`, `.cargo/config.toml` or `packageManager` field applies, no
config file above the app's own working directory applies, no variable moves the
removed tree, and a bare program name resolves under `/usr/bin` without the shown
argv changing.

**bun.** `bun pm cache rm` names no tree ([D112](DECISIONS.md)), so the scrubbed
environment and the fixed working directory are the only things keeping it on the
`~/.bun/install/cache` the Step shows (AGENTS §2). The Run must refuse the bun Step,
not run it, whenever it cannot enforce both. If that proves impractical, bun switches
to the pinned `RemoveTree` that is already its fallback.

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
move the removed tree. The Run's preflight does not read them yet; closing the gap
means accounting for them there.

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

## 9. Process working directories in other mount namespaces

**For the Run's in-use check.** A Step is held `in-use` when a process's
`/proc/<pid>/cwd` lies inside one of its Items or project roots
([D136](DECISIONS.md)).

**Question.** How should the check read the cwd of a process that runs in
another mount namespace, such as a Flatpak app or a container?

**What is settled.** The check reads every cwd as a host path. A Step's project
roots leave out a linked worktree's main repository, and the Scan's home and its
ancestors, so a terminal in the main repository or a dotfiles repository at home
does not hold every Step.

**What is open.** In another mount namespace the same path can name a different
directory. The check can then hold a Step that no process is using, or miss a
process that is. This is accepted for now: a false hold fails safe, and a Flatpak
or container process rarely works inside a build tree or cache on the host.

**Options.**

- Compare `/proc/<pid>/ns/mnt` with Leteo's own and skip, or flag, a process in
  another namespace.
- Resolve the cwd through `/proc/<pid>/root` and compare device and inode
  instead of the path.
- Keep the host-path reading and say in the Step's detail that it can be wrong
  for sandboxed apps.

**What would decide it.** How often a false hold or a missed process shows up
on the machines Leteo targets, and whether reading another namespace's root is
allowed for the user's own processes.

## 10. The window between a user-level Step's preflight and its tool's walk

**For user-level Steps only.** Each user-level Step is preflighted again just
before it is spawned ([D132](DECISIONS.md)), then runs as an argv whose tool
resolves its operands by name ([D131](DECISIONS.md)).

**Answered for gated Steps** ([D178](DECISIONS.md)): the window does not reach
root. A helper op carries no path ([D12](DECISIONS.md)); the helper hard-codes the
locations it acts on and re-checks its operands as root, and the preflight looks at
a Gate's paths only to refuse one the user protects ([D180](DECISIONS.md)). Nothing
the user-side preflight resolved is handed to root, so a path swapped for a symlink
cannot steer what root deletes. What follows is about user-level Steps alone.

**Question.** How should a user-level Step make sure the tree its tool walks is the
one its preflight checked, when the tool resolves the path again after the
preflight?

**What is settled.** Just before each spawn, the preflight re-checks the leaf for
a symlink, the path's resolution through its ancestors
(`resolves-elsewhere`), the Item's `st_dev` against the Scan's ([D130](DECISIONS.md)),
the floor, and the live mount table. Once it runs, `rm --one-file-system` and
`find -xdev`, which never follows a symlink by default (`-P`), keep any damage on
the operand's own filesystem and never descend into a symlinked operand's target.

**What is open.** The milliseconds between `preflight_step` and the tool
resolving its operand. An ancestor swapped for a symlink in that gap is followed,
and the tool walks the tree it now points at, on that tree's filesystem. This is
accepted for user-level M2: the user's own processes would have to race the Run,
and a user-level Step can delete only what the user could delete anyway.

**Options.**

- Delete in process with `openat` / `unlinkat` from a directory fd opened and
  checked at preflight, so no name is resolved again. The Step is then no longer
  an argv the user is shown verbatim.
- A privileged helper that does the same, taking the checked fd or re-checking
  each component with `O_NOFOLLOW` as it walks.
- Keep the argv and accept the window, saying so in the Step's detail.

**What would decide it.** No longer the root path, which D178 settles. A
user-level Step can delete only what the user could delete anyway, so this stays
open until a user-level tool is added that walks a tree the user's own processes
are likely to rewrite during a Run, or a report shows the race happening. Whether a
Step shown as an exact argv may become an in-process deletion is part of that
answer. A future privileged op that carries a path would reopen it for root, since
D178 rests on ops naming none.

## 11. Reading the Reconciliation on screen

**For the Reconciliation screen's work.** The Run report carries the
Reconciliation ([D137](DECISIONS.md), [D138](DECISIONS.md)); no screen shows it
yet. Its numbers are literal, and three of their edge cases would put the wrong
cause in front of the user if shown as they are. The UI copy (AGENTS.md §2,
[D20](DECISIONS.md)) puts any gap between deleted and gained down to btrfs
snapshots or space still settling.

**Question 1: on a nearly full ext4 Volume, avail under-reports what was freed,
and the gap is reported as "not yet returned".** `df --output=avail` is
`f_bavail`, which ext4 computes as `f_bfree` minus the reserved blocks, clamped
at 0. When root processes have eaten into the reserve, the before reading is 0,
and deleting X bytes raises avail by less than X, or not at all. The difference
lands in `notYetReturnedBytes`, and the copy would blame btrfs or settling on a
filesystem that has neither. A full disk is exactly when a disk cleaner is run.

**Options.**

- Measure gained from used, `f_blocks − f_bfree`, which is not clamped:
  `df -B1 --output=avail,used`, with the parser taking two columns, and gained as
  used before minus used after. This departs from the brief's
  `gained = avail_after − avail_before`.
- Keep avail, and have the UI explain a before reading of 0: the Volume was
  inside its reserved blocks, so the space freed may not show as available.

**Question 2: the btrfs flag is set on Runs that freed nothing** (spec OQ2). A
btrfs Run whose `deletedBytes` is 0, because every Step failed or the Run was
stopped before its first Step, is still flagged `mayStillBeSettling`. The data
is harmless; copy saying space may still be on its way would not be.

**Options.**

- The UI shows the settling note only when `deletedBytes` is above 0.
- `may_still_be_settling` also takes the deleted bytes and is false at 0.

**Answered by [D275](DECISIONS.md)**, along the second option: a Run that
deleted nothing does not wait for btrfs to settle, and its `mayStillBeSettling`
is false. The flag is now true only when a Stop cut the settle wait short, or
skipped it, on a btrfs Run that deleted something. Records written before D275
keep their stored true.

**Question 3: a negative gained inflates not-yet-returned** (spec OQ1). When
something else writes during the Run, gained is negative, and not-yet-returned,
deleted minus the unclamped gained, exceeds deleted: deleted 100 and gained −10
give 110. D137 keeps that as specified.

**Options.**

- The UI clamps gained at 0 and computes not-yet-returned from the clamped value,
  so it never exceeds deleted.
- The UI shows the negative gained and says other writes outweighed what was
  freed, rather than calling the excess not yet returned.

**What would decide it.** The Reconciliation screen's ticket, before it shows any
of these numbers: which wording it can defend for each case, and whether
Question 1's used-based gained is worth departing from the brief. Whatever is
chosen goes into DECISIONS.md, and this section is removed.

## 12. Run history growth and concurrent appenders

**For the History screen's later work.** Every finished Run appends one line to
`<app_data_dir>/history/runs.jsonl` ([D148](DECISIONS.md), [D149](DECISIONS.md)),
and nothing ever trims it ([D153](DECISIONS.md)).

**Question 1: how should the history stop growing without bound?** A line holds
every Step's result, and each `failed` Step carries its last 20 stderr lines, each
up to 4 KiB, so one Run of many failing Steps can add hundreds of KiB.
`list_runs` reads and parses the whole file each time History opens, and sends
every record to the webview.

**Options.**

- Rotate like the helper's audit log: past a size, rename to `runs.jsonl.1`,
  keeping one old copy, and decide whether History reads it.
- Cap the number of Runs kept, rewriting the file when the cap is passed.
- Trim the stderr tail before a record is written, keeping the full tail only in
  the Run's own report.
- Read the file from its end and return only the newest N Runs, with paging.

**Question 2: two app instances appending at once.** No lock is taken. Each
record is one `write_all` to a file opened with `O_APPEND`, which on local
filesystems keeps a single write whole for typical sizes, but that is not
guaranteed for every size or filesystem. A record that does interleave breaks
two lines, which the reader skips.

**Options.**

- Keep it: a second instance running a Run at the same moment is rare, and the
  cost is lost lines, not a corrupt history.
- `flock` the file around the append, which needs `libc`, an AGENTS.md §6 Gate.
  Approving `libc` would also let `run_history::append` open the file with
  `openat` on a directory handle and `O_NOFOLLOW`, closing the two swaps its
  module doc lists as not covered.
- One app instance only, through a single-instance plugin, also a new dependency
  and a §6 Gate.

**What would decide it.** A measured history size from real use, and whether
History's later work (the trend chart, a per-Volume view) needs every Run or
only recent ones. Whatever is chosen goes into DECISIONS.md, and this section is
removed.

## 13. Build leftover never appears on a real Scan

**For the Build artifacts screen.** The screen renders a **Build leftover** badge
([D167](DECISIONS.md)), and core's `Owner::of` gives that owner when
`ProjectContext.pkgbuild_dir` is set ([D86](DECISIONS.md)). Nothing in
`src-tauri/src/adapters/scan/` sets it: `child_context` and `project_at` build
every context with `pkgbuild_dir` left at its default, `None`. The badge is
tested against a mocked Scan only, so on a real Scan, output under a PKGBUILD's
`src/` shows as a Repo or with no owner at all.

**Question.** Should the scan adapter find the PKGBUILD directory, and how?

**Options.**

- Set `pkgbuild_dir` to the nearest ancestor holding a regular file named
  `PKGBUILD`, read from the evidence the walk already gathers, with a test
  beside `src-tauri/src/adapters/scan/tests.rs`. Scans stay read-only.
- Leave it, and stop offering the badge until the adapter sets it.

**What would decide it.** Whether makepkg leftovers are common enough on the
machines Leteo targets to deserve their own owner rather than falling under
Repo or none. Whatever is chosen goes into DECISIONS.md, and this section is
removed.

## 14. Copy in the WebKitGTK webview

**Unverified in the real app.** The recurrence tip's Copy calls
`navigator.clipboard.writeText` ([D171](DECISIONS.md)). The tests run in jsdom
with the API stubbed. Tauri creates the window without
`enable_clipboard_access()`, so wry leaves WebKit's
`javascript-can-access-clipboard` off, and `writeText` may reject in the app
even on a click.

**What is settled.** If it rejects, the tip says copying is unavailable, and the
snippet stays selectable, so the user can still copy it by hand.

**Question.** Does Copy work in `npm run tauri dev` on WebKitGTK as shipped?

**Options.**

- It works: record it in DECISIONS.md and remove this section.
- It fails, and the fallback is enough: record that Copy is expected to report
  unavailable, or drop the button.
- It fails, and Copy must work: call `enable_clipboard_access()` on the
  webview, which widens what page script may do. That is a security-surface
  change for the user to approve, as AGENTS.md §6 Gates are.

**What would decide it.** A manual check of Copy in `npm run tauri dev`, on the
WebKitGTK version Leteo targets.

## 15. A launched Gate has no time limit

**Question.** Should a Run be able to leave a launched helper that never exits,
or a polkit dialog left open, without quitting the app?

**What is settled.** A Gate that waits on the user is bounded. With the helper
installed it waits for **Skip** or **Authenticate** for at most
`GATE_WAIT_TIMEOUT`, 10 minutes on the monotonic clock, then ends `gate-skipped`
with the reason `timed-out`: nothing is launched, it is drawn slate, never ruby,
and its detail reads "timed out waiting for your answer; nothing ran". The Run
then goes on to its next Step. The Gate card says how long it waits, from the
`gate-waiting` event's `timeoutSecs`. Stop run while a Gate waits ends it at once
as `gate-skipped` (`stopped`), "Run stopped while waiting for your answer;
nothing ran", and the Steps after it `not-run`. Silence is still never taken for
an answer that runs anything (amends [D176](DECISIONS.md)). A Gate whose helper
is missing never waits ([D187](DECISIONS.md)), and a Run whose Gates were all
approved on the Review sheet opens no wait ([D285](DECISIONS.md)).

Once Authenticate launches the helper, a Stop never signals it, since it runs as
root ([D174](DECISIONS.md)): only dismissing the polkit dialog, or the helper
exiting, ends it. Until then the Run holds the Run and Scan busy slots.

**What is open.** A helper hung as root, after the dialog was answered, holds the
slots until the app quits, with Stop unable to end it. A polkit dialog left open
after Authenticate does the same: `pkexec` does not exit until it is answered or
dismissed, and the wait's timeout no longer applies once the launch started.

Each waiting Gate times out on its own, so a Plan with three gated Steps left
unattended can hold the slots for up to 30 minutes. Skipping the later Gates of
a Run at once after one times out would shorten that, but would skip Gates the
user never saw.

A snapshot listing ([D243](DECISIONS.md)) is a launched Gate from its start: it
holds both slots while its polkit dialog is open and until the helper exits, and
nothing in the app can end it. Stop run and Cancel return `false` for it. A
Scan, rescan or Run refused meanwhile says "Snapshots are being listed; answer or
dismiss the polkit dialog first.", and the listing panel says no Scan or Run can
start until the dialog is answered or dismissed. A dialog left open therefore
blocks Scans and Runs for as long as it stays open. The helper's own deadlines
for `snapper` and `btrfs` bound a hang after the dialog is answered; nothing
bounds the dialog.

**Options.**

- Keep a launched Gate untimed and say so on the screen, as the Stop copy already
  does.
- Give the helper its own time limit for each op, enforced as root by the
  helper, since the Run cannot signal it.
- Let Stop cancel a launched `pkexec`. The app cannot signal the root helper, but
  `pkexec` itself runs setuid and the app's user may not be able to signal it
  either once it has switched credentials; a cancel would need either a polkit
  agent API to withdraw the pending authentication, or a helper op that reads a
  cancel request (a pipe the helper polls) and exits cleanly. Either is a new
  root code path, an AGENTS.md §6 Gate.

**What would decide it.** Whether any helper op is seen to hang in practice, and
whether users leave a polkit dialog open long enough to be surprised that Scan is
unavailable.

## 16. What the Python detectors leave to the shell and to later tiers

**For the Python detectors** ([D231](DECISIONS.md)–[D234](DECISIONS.md)). Core
describes the venv, `__pycache__`, uv and pip Items and runs nothing. These
follow-ups need the shell, a walker change or a decision core cannot make. Each
one that is settled goes into DECISIONS.md and leaves this list.

- **Nothing fills `UV_CACHE` or `PIP_CACHE`.** Until the shell fills them, from
  `UV_CACHE_DIR` and `PIP_CACHE_DIR` or by running `uv cache dir` and
  `pip cache dir`, the detectors claim only `~/.cache/uv` and `~/.cache/pip`. A
  cache moved by config or environment is not found. This is the same gap as the
  `pnpm store path` and `yarn cache dir` probes in §7, and needs the same bounded
  runner and the same decision on a failed or slow probe.
- **Nothing fills `GO_BUILD_CACHE` or `GO_MOD_CACHE`** ([D280](DECISIONS.md)).
  `adapters::go_env::path` parses `go env GOCACHE` and `go env GOMODCACHE`, but
  nothing runs them. Until the shell does, the Go detectors claim only
  `~/.cache/go-build` and `~/go/pkg/mod`, and `go clean -cache` or
  `go clean -modcache` is never chosen: the build cache falls back to `rm -rf`
  and the module cache to `chmod -R u+w` then `rm -rf`. Once a probe fills them,
  `go clean` re-resolves its cache at Run time, the pinning gap of §7, so the
  runner should probe again before the Step and refuse it when the path moved.
- **Nothing fills `NUGET_PACKAGES` or `CCACHE_DIR`** ([D282](DECISIONS.md)).
  `adapters::nuget_locals::global_packages` and `adapters::ccache::cache_dir` parse
  `dotnet nuget locals global-packages --list` and `ccache -k cache_dir`, but
  nothing runs them. Until the shell does, the detectors claim only
  `~/.nuget/packages` and `~/.cache/ccache`, and `dotnet nuget locals
  global-packages --clear` or `ccache -C` is never chosen: both fall back to
  `rm -rf`. Once a probe fills them, both re-resolve their folder at Run time, the
  same pinning gap as `go clean` above. The probe fixtures are hand-written; check
  them against the real tools then.
- **Nothing fills `GEM_USER_DIR`, `COMPOSER_CACHE` or `PUB_CACHE`**
  ([D281](DECISIONS.md)). Until a probe runs `gem env user_gemhome`, reads
  Composer's cache dir and reads `PUB_CACHE`, `gem cleanup --user-install`,
  `composer clear-cache` and `dart pub cache clean -f` are never chosen and every
  Item falls back to `rm -rf`. A pub cache moved by `PUB_CACHE`, a Composer cache
  moved by `COMPOSER_CACHE_DIR` or config, and the legacy `~/.composer/cache` are
  not found. `~/.gem/jruby/*` and `~/.gem/truffleruby/*` are not claimed either.
  Once a probe fills them, each tool re-resolves its directory at Run time, the
  pinning gap of §7.
- **Nothing reads the Zig, Haskell or Elixir roots** ([D283](DECISIONS.md)).
  `ZIG_GLOBAL_CACHE_DIR`, `STACK_ROOT`, `STACK_XDG` (`~/.local/share/stack`),
  `CABAL_DIR`, `MIX_HOME`, `MIX_XDG` and `HEX_HOME` move those tools' caches, and
  only the shell can read the environment. Until it does, the detectors claim only
  the default paths, and a moved cache is not found. A cache moved under `~/.cache`
  still shows as part of the `~/.cache` remainder. Each package's own `.stack-work/`
  in a multi-package Stack project sits beside the package's `package.yaml` or
  `*.cabal`, not beside `stack.yaml`, so it is not claimed either; a rule reading
  `stack.yaml` from `Candidate::grandparent` would close that.
- **Nothing reads `PIPX_HOME` or `UV_TOOL_DIR`.** Neither venv detector claims a
  direct child of `~/.local/share/pipx/venvs`, the legacy `~/.local/pipx/venvs`
  or `~/.local/share/uv/tools`, because removing an installed tool's venv breaks
  its command. `PIPX_HOME` and `UV_TOOL_DIR` move those roots, and only the shell
  can read the environment. A tool venv under a moved root is claimed as an
  ordinary venv, amber by `python-venv-unmanaged` unless a manifest sits beside
  it. Removing it breaks the command. Fixing it needs a tool-path key per root, filled by the
  shell the same way as `UV_CACHE` and `PIP_CACHE`.
- **A `uv` or `pip` outside `/usr/bin`.** The Run spawns every Step with
  `PATH=/usr/bin` ([D133](DECISIONS.md)). A uv installed by its own script in
  `~/.local/bin`, or a pip only in an activated venv, is on the app's `PATH`, so
  the Scan's host context lists it and the Item gets the tool command. It is not
  on the Run's `PATH`, so the Step fails to start. Nothing is removed, but the Step
  shows as failed. Every tool Step has this failure today. Either the host probe
  records where the program lives and the detector falls back to `RemoveTree` when
  it is not in `/usr/bin`, or the Run reports the failure as it is.
- **What pip reads besides `--cache-dir`.** pip reads `pip.conf` files,
  `PIP_CONFIG_FILE`, `PIP_CACHE_DIR` and `PIP_NO_CACHE_DIR`, and the Run removes
  none of these variables ([D133](DECISIONS.md)). It was not checked here that
  `--cache-dir` on the argv wins over every one of them, nor what `pip cache purge`
  does when `PIP_NO_CACHE_DIR` or a config disables the cache. The likely outcome,
  pip refusing to purge, fails safe. Settling it means checking pip's option
  precedence and either removing the variables in the Run, as it does for uv, or
  listing pip beside uv in §7.
- **The exact staleness of a venv.** A venv's staleness is the newest mtime of
  `pyvenv.cfg` and its child directories ([D231](DECISIONS.md)). The signal the
  brief asked for, the newest entry in `lib/python*/site-packages`, needs the walk
  to record mtimes below a claimed directory under a pattern, not a fixed name. That
  is a walker and evidence change.
- **Very large `__pycache__` Items.** A repository's folded Item lists every
  `__pycache__` path in its argv ([D233](DECISIONS.md)). Past about 2 MiB of argv
  and environment, `execve` fails and the Step does not start. Splitting one
  repository's Item into several past a byte budget is deferred until a real
  repository comes near it.
- **`.tox` and `.nox` venvs are amber.** They have no manifest beside them, so
  `python-venv-unmanaged` claims them as the user's call, although tox or nox
  rebuilds them. They are never wrongly pre-selected; they wait for Tier 2, which
  can recognise them by the tool's config in the directory above.

## 17. What the Snapshots screen leaves open

**For the Snapshots screen** ([D242](DECISIONS.md)–[D250](DECISIONS.md)). D240
named OQ-2 and OQ-6 for its queries; the screen settles part of each. Each one
that is settled goes into DECISIONS.md and leaves this list.

- **OQ-2, joining a qgroup to a snapper snapshot.** Qgroups are per
  filesystem and keyed by subvolume id; snapper's CSV carries neither. **What is
  settled:** a size is attributed only when the join is unambiguous, and never
  guessed ([D246](DECISIONS.md)). Exactly one qgroup entry across every
  filesystem must carry the snapshot's `<N>/snapshot` number and, with several
  configs, every config must have listed and only one may hold that number.
  **What is open:** a `root` and a `home` config that both hold 412 give 412
  no size in either, though btrfs knows both. Sizing them needs each config's
  subvolume, from the config file or snapper's `subvolume` column, which
  changes `SNAPPER_LIST_COLUMNS` (an AGENTS.md §6 change, unverified against the
  installed snapper), or the `Path` column newer btrfs-progs print.
- **OQ-6, the first call prompts.** **What is settled:** the helper's action
  stays `auth_admin_keep` ([D11](DECISIONS.md)), and the screen calls the
  helper only when the user answers the List snapshots Gate with
  Authenticate, never on navigation or at startup; the screen says the
  helper reads as root and that nothing is read until then
  ([D242](DECISIONS.md)). **What is open:** whether the `qgroup-show` launch
  that follows prompts a second time ([D243](DECISIONS.md)); under
  `auth_admin_keep` it should not, but this is unverified (see below). A
  read-only action with its own, softer polkit default would need a policy
  change, an AGENTS.md §6 Gate.
- **The Overview's Snapshots card.** Once snapshots are listed, the report
  holds a Snapshots Category, so the Overview draws an all-amber Snapshots card,
  and selected exclusive sizes count toward "Selected to reclaim". Exclusive
  sizes over-state what deleting several snapshots frees, since they can share
  extents, and with quotas off the card reads `≥ 0 B`. Nothing is special-cased
  today: the Reconciliation reports what was actually freed. Should the
  Overview leave Snapshots out, or caveat them?
- **The Reconciliation mount for a snapshot Step.** **Settled**
  ([D251](DECISIONS.md)). A snapshot Item's path, `snapper:<config>/<n>`
  ([D247](DECISIONS.md)), names no mount, so `touched_mounts` falls back to the
  scanned Volume's first mount. A snapshot is selectable only when its config's
  `SUBVOLUME` is mounted from the scanned Volume and that Volume is btrfs, so a
  deletable snapshot is always on the scanned Volume and its first mount
  measures the right filesystem. A `home` config on another Volume, every
  config when the scanned Volume is not btrfs, and a config whose Volume is not
  known are listed but unavailable.
- **Listing after a cached Scan.** **Settled** (maintainer default, Milestone 2).
  The Gate is offered on a cached report too. The listing's Volume is read fresh
  through findmnt, as `list_volumes` reads it, never from the cached report, and a
  snapper listing is stored as a stand-in Scan holding the listed snapshots alone,
  so they may enter a Plan while no cached Item does ([D128](DECISIONS.md)). What
  still needs a full Scan is planning the rest of the Volume: the screen says so in
  one line beside a **Scan** button, and **Review N snapshots** reviews the
  selected snapshots alone. **What is open:** the Plan tray's **Review plan** on a
  cached report still sends the cached selection, which `build_plan` refuses as
  not in the Scan; leaving cached Items out of it is the review host's call.
- **Real-tool behaviour is unverified.** No Arch machine with snapper and
  btrfs-progs was at hand. Untested: snapper's CSV, `btrfs subvolume
  get-default` output, the snapper D-Bus path inside the helper's cleared
  environment, and whether `auth_admin_keep` spares the second prompt.
  `npm run checks` cannot evidence any of them; settling them is a manual check
  on a real machine.

## 18. What a Move leaves open

A Move Step copies a VM image or an unclaimed large file to another Volume, then runs
`sync` and `cmp` and removes the source with `rm --`, each command only after the one
before it exits 0 ([D261](DECISIONS.md)–[D267](DECISIONS.md)). These questions
remain:

- **A partial destination after a failure or a Stop.** **What is settled:** a copy,
  sync or verify that fails, or a Stop during the move, leaves the source in place
  and the destination where it is. Leteo never deletes the destination. `move-failed`
  and `move-stopped` carry its path, and the Run screen shows it as "source kept;
  copy left at `<destination>`" ([D267](DECISIONS.md)), or, at `remove`, as "the
  source may already be removed; copy left at `<destination>`"
  ([D269](DECISIONS.md)). **What is open:** that file
  may be a partial copy as large as the source, on a Volume the user picked for its
  free space, and a retry of the same move is then skipped as `destination-exists`.
  The user must find and remove it by hand. Removing it from inside Leteo would be a
  new deletion path, an AGENTS.md §6 Gate, on a file that, after a race, may not be
  the copy Leteo wrote. Should the Run offer it as a Step of its own, shown with its
  exact `rm`, or only say more clearly where it is?
- **`cmp` may read the page cache.** **What is settled:** `sync --data -- <dst>`
  flushes the copy before `cmp --silent` compares it with the source
  ([D264](DECISIONS.md)). **What is open:** after the sync, the kernel can still serve
  the destination's pages from the page cache. So `cmp` proves the copy the kernel
  holds, not what a later read from the device returns. A bad block or a USB bridge
  that lies about flushes would go unseen until the source is gone. Dropping caches
  needs root (`/proc/sys/vm/drop_caches`), and `O_DIRECT` reads need a tool other
  than `cmp`. Accepted for now: the verify catches a short or altered copy, not a
  lying device.
- **A VM started between preflight and `rm`.** **What is settled:** the Step's
  preflight refuses the move as `open-by` when another process has the source open
  in `/proc/<pid>/fd`. A running VM holds its disk image that way. **What is open:**
  that check runs once, just before the Step. A VM started during a long `cp`
  writes to a source that is then compared and, if `cmp` still passes, removed while
  the VM has it open. In practice a write after the copy makes `cmp` fail, so the
  `rm` does not run, but a VM that only reads goes unseen. Re-checking `/proc`
  between the commands needs a hook inside the Move Step in `exec.rs`. Would that be
  enough, or should the Step take a lock the VM manager respects?
- **A swap between the last check and `rm`.** **What is settled:** `cp --no-clobber`
  skips a destination planted after preflight. A symlink there pointing at the source
  would let `cmp` compare the source with itself. So Leteo `lstat`s the destination
  after `cp` and again after `cmp`, without following it. It must be the same regular
  file each time, a different file from the source and on another filesystem, and the
  source must still be the file it was before `cp`. Otherwise the Step fails and `rm`
  never runs ([D268](DECISIONS.md)). **What is open:** a process with write access to
  the target folder could still swap the destination between that last `lstat` and
  `rm`. The verified copy is then still on disk, renamed or replaced, not lost with
  the source. The source path itself could be swapped in the same window, and `rm --`
  would remove whatever is then at it. Closing it needs a verify that cannot pass
  through a path at all, such as reading the copy through a no-follow file descriptor,
  which changes D264's pinned argvs.
- **Known VM-manager folders stay movable.** **What is settled:** the libvirt images
  directories, the session's and the system's, are not listed at all
  ([D258](DECISIONS.md)), and a root-owned image cannot be moved
  ([D263](DECISIONS.md)). **What is open:** images under
  `~/.local/share/gnome-boxes/images` and `~/VirtualBox VMs` are listed and can be
  moved. Moving one breaks the VM definition that names its path. Only the Item's
  note warns of this: it names virt-manager, GNOME Boxes and VirtualBox and says the
  VM must be shut down first. Should these folders be left out of Move, or out of the
  listing, like libvirt's?
- **Rescan after a move.** **What is settled:** a Run never changes the stored Scan.
  After a `done` move the Item is still listed until the next Scan, as after any Run.
  When the Run ends, the move of each Move Step that ended `done` leaves the queue, so
  the row offers "Move…" again and a second Review does not re-add it; a move whose
  Step failed, stopped or was skipped stays queued. If the user queues the moved Item
  again, its preflight fails with `missing`, so it never runs twice. An ended Run offers
  "Rescan now", which scans the Run's Volume, and Items whose removal Steps ended `done`
  are marked removed in last Run until then. **What is open:** whether a `done` move's
  source should be marked the same way, or dropped from the shown report; today only
  the rescan clears it.
- **Real-tool behaviour is unverified.** The flags were chosen to work with both
  coreutils 9.7, on the machine that built this, and 8.32, on CI's `ubuntu-22.04`
  runner ([D264](DECISIONS.md)). `npm run checks` runs the real commands, but on one
  device of the build machine only. Untested: a move to a real second Volume,
  `--preserve=timestamps` on an exFAT or vfat target, and a running VM holding its
  image. `--no-clobber`'s exit status on a skipped file no longer decides whether the
  source is kept ([D268](DECISIONS.md)). A test pins that it is kept on the build
  machine's coreutils. Settling them is a manual check on a real
  machine.
