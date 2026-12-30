# Decisions

A dated log of the decisions that shape Leteo, each with the reason it was taken.

**This file is append-only.** Never edit or delete a past entry. To change a
decision, add a new dated entry at the bottom that names the one it supersedes.

## 2026-09-30 — The name Leteo

Leteo is the Spanish form of Lethe, the river of forgetting in the Greek
underworld. The app's job is to help a machine forget what it no longer needs.

## 2026-09-30 — Nothing that needs judgement is pre-selected

Games, VM images, models and the user's own files are never ticked by default.
Only items that are safe to remove without thinking (caches, build output) may
start selected. Everything else waits for an explicit choice from the user.

## 2026-09-30 — Report space deleted and space actually freed

Every run reports both numbers, separately. On btrfs, snapshots can still pin
the deleted data, so the space freed can be much smaller than the space deleted,
and claiming otherwise would mislead the user.

## 2026-09-30 — Privileged steps are polkit-gated steps in the plan

A step that needs root is shown in the plan as a polkit-gated step and runs
through `pkexec`. It is not a `sudo` failure to recover from. Leteo never asks
for, stores or pipes a sudo password.

## 2026-09-30 — Tauri v2, React and the Demeteo design system

The app is a Tauri v2 shell with a React UI, styled with the Demeteo design
system. Its tokens are copied into `src/styles/tokens.css`, not pulled in as a
package dependency, so Leteo can evolve them without coupling the two repos.

## 2026-09-30 — D1: the default branch is `main`, not `master`

The brief said `master`, inherited from Demeteo, but this repo's only branch and
its `origin/HEAD` are `main`. Workflows, push targets and `CHECKS_BASE` all use
`main`, because anything bound to `master` would never run.

## 2026-09-30 — D2: plain CSS on custom properties, no Tailwind

Styles are plain CSS reading custom properties from `tokens.css`. Neither
Tailwind nor `@fontsource/*` is in the pre-approved dependency set.

## 2026-09-30 — D3: fonts are bundled locally

The `.woff2` files are copied from Demeteo into `src/assets/fonts/`, with
hand-written `@font-face` rules and the SIL OFL 1.1 licence alongside. No CDN and
no new dependency.

## 2026-09-30 — D4: no `.cargo/config.toml`

The Cargo target dir is the default `target/` at the repo root, and every
workflow path and cache key uses it. One layout means no split between the cache
path and the upload path.

## 2026-09-30 — D5: `leteo-core` adapters are pure only

`crates/leteo-core/src/adapters/` holds only pure adapters such as parsers and
formatters. Adapters that do I/O will live in `src-tauri/src/adapters/` or in a
later crate, which keeps the core free of I/O.

## 2026-09-30 — D6: the initial version is `0.1.0`

`package.json`, the workspace `Cargo.toml` and `tauri.conf.json` all start at
`0.1.0`. This is a scaffold, so it is pre-1.0.

## 2026-09-30 — D7: tagged builds upload artifacts, no GitHub Release

`build.yml` uploads the bundles as workflow artifacts on `v*.*.*` tags only, and
publishes no GitHub Release. The brief asks for upload on tags and does not ask
for releases.

> **Superseded by D19** (2026-10-02): tagged builds now also publish a GitHub
> Release; build.yml implements it as of D228.

## 2026-09-30 — D8: the Tauri identifier is `com.stvcloud.leteo`

It mirrors Demeteo's `com.stvcloud.demeteo`.

## 2026-09-30 — D9: `0.x` semver, and the first release ships the manifest version

Promote Release used to bump the first release like any other. With no tag, the
range covered all of history, so `0.1.0` (D6) could never be cut: the first tag
would have been at least `0.1.1`, and `0.2.0` given the existing `feat` commits.
A breaking change below 1.0 also jumped straight to `1.0.0`, and any body that
mentioned "BREAKING CHANGE" counted as breaking.

- **First release.** With no `vX.Y.Z` tag and `auto`, the release ships the
  manifest version unchanged, so the first tag is `v0.1.0`. An explicit
  override still applies.
- **Below 1.0.0, breaking bumps minor.** Semver puts no stability promise on
  `0.x`, and a scaffold breaks often. Leaving `0.x` is a deliberate `major`
  override, not a side effect of one commit's footer.
- **Breaking means `!` or a footer.** Only a line starting `BREAKING CHANGE: `
  or `BREAKING-CHANGE: ` counts, as the Conventional Commits spec defines the
  footer. The phrase in prose does not.

The policy lives in `scripts/release-version.mjs`, pinned by its Vitest test,
rather than inline in the workflow, where nothing ran it before a real release.

## 2026-10-02 — D10: privileged Steps run through a separate `leteo-helper` (OPEN_QUESTIONS §3)

Root work goes through a small separate `leteo-helper` binary, with no Tauri and
no webview. It reads one typed op as JSON on stdin and builds the command itself.
It is installed at `/usr/lib/leteo/leteo-helper`, with a polkit action
`com.stvcloud.leteo.helper` whose `org.freedesktop.policykit.exec.path`
annotation points there. The AUR, deb and rpm packages ship the helper, the
`.policy` file and a tmpfiles.d entry.

The AppImage degrades: gated Steps show "needs the installed package", and
user-level Steps still run.

Rejected:

- **Dropping the AppImage.** It loses a built target and the chance to try Leteo
  before installing it.
- **AppImage falling back to plain `pkexec <command>`.** The app would then build
  what root runs, and every Step would get a generic password-every-time prompt.

## 2026-10-02 — D11: one helper launch per gated Step, under `auth_admin_keep`

Each gated Step launches the helper once. The polkit action uses
`auth_admin_keep`, so a Run with several gated Steps asks once in a while, not
every time. A dismissed or denied polkit dialog maps to *skipped*, not *failed*,
because the user chose not to run it.

Rejected:

- **One batched authentication per Run.** It keeps root alive for the whole Run
  and needs a redesigned Gate.
- **`auth_admin` on every Step.** Too many dialogs.

## 2026-10-02 — D12: the helper never takes a path

Each op wraps a tool or a system directory that the helper hard-codes. The v1
allowlist is closed, seven ops:

- `paccache-trim{keep, keep_uninstalled}`
- `journal-vacuum{max_size}`
- `remove-orphans{packages}`, re-checked against `pacman -Qdtq`
- `flatpak-uninstall-unused{}`, on the system installation
- `coredump-clean{}`
- `snapper-delete{config, ids}`, which refuses 0, the running snapshot and the
  default
- `docker-prune{all}`, only when the Docker socket is root-only

M4 adds `snapshot-list{}` and `qgroup-show{}` (D18). A root-owned Item under
`$HOME` shows as "permission denied", with the command for the user to run
themselves.

Rejected:

- **Paths under fixed system prefixes.** That is a generic root deletion op.
- **Prefixes plus the invoking user's home.** Also a generic root deletion op,
  and one step short of breaking the AGENTS.md §2 invariant that nothing is
  deleted unless it was first shown with its exact command or path.

## 2026-10-02 — D13: the helper writes its own audit log

The helper appends JSON lines to `/var/log/leteo/audit.jsonl`, root-owned with
mode 0644 and capped by the helper itself. History reads it without root.

Rejected: **the systemd journal**, because Leteo's own `journal-vacuum` op could
erase it.

## 2026-10-02 — D14: an 8th rail entry, "System & apps"

The rail gains an 8th entry, "System & apps", for the Categories the helper ops
cover.

Rejected:

- **Widening "Package caches".** The label would no longer be honest.
- **Renaming it "Caches".** That makes a grab-bag screen.

## 2026-10-02 — D15: unused toolchain versions come from a pin index

The Scan builds a pin index from `.tool-versions`, `mise.toml`, `.nvmrc`,
`.python-version`, `rust-toolchain.toml` and `.sdkmanrc`. A version that no
project pins and that is not the global default is flagged "no project pins
this". It stays amber and is never pre-selected. Access time is not evidence,
because `/` and `/home` are commonly mounted `noatime`.

Rejected: **sizes only**, which gives the user no signal for which version is
safe to drop.

## 2026-10-02 — D16: only orphaned or stale emerald Items start ticked

An emerald Item starts ticked only if it is orphaned or stale. Stale means its
staleness signal is older than a threshold set in Settings, 14 days by default.
Unknown staleness means not pre-selected. Amber is never pre-selected (AGENTS.md
§2).

Rejected:

- **Every emerald Item, as the mockup draws it.** It pre-selects active projects
  for a full rebuild.
- **Nothing pre-selected.** It wastes the "free after plan" stat.

## 2026-10-02 — D17: Leteo moves VM images and large files; Steam moves its own games

Leteo moves VM images and unclaimed large files itself, as user-level
copy-verify-remove Steps, and these are an AGENTS.md §6 Gate. Steam games get
"Move in Steam" through a `steam://` link, opened with `tauri-plugin-opener` and
a capability scoped to `steam://` only. Leteo never edits Steam's library files.

Rejected:

- **No moves in v1.** The user would have to leave Leteo for the most common
  fix for a large Item they want to keep.
- **Leteo rewriting `libraryfolders.vdf` itself.** That edits another app's
  state behind its back.

## 2026-10-02 — D18: snapshots are listed through the helper (OPEN_QUESTIONS §2)

`snapshot-list{}` always goes through the helper, because on typical snapper
setups `ALLOW_USERS` and `ALLOW_GROUPS` are empty and `/.snapshots` is
`drwxr-x--- root`. Raw `btrfs subvolume list` is the fallback when snapper is
absent. `qgroup-show{}` is used only when quotas are already enabled, to show
each snapshot's exclusive size. Without quotas, the panel shows the
not-yet-returned total and lists candidate snapshots as "may pin this". Leteo
never enables quotas.

Rejected: **offering `quota-enable`**, which changes filesystem config, slows
writes and needs a long rescan.

## 2026-10-02 — D19: `leteo-bin` repackages the release `.deb` (OPEN_QUESTIONS §4)

The AUR package is `leteo-bin`, which repackages the release `.deb`. This
supersedes D7: Promote Release will publish a GitHub Release with the deb, rpm,
AppImage and checksums. The release-assets ticket implements that.

Rejected:

- **A source package.** It needs webkit2gtk, Rust and Node, and takes minutes per
  update.
- **Both.** Two PKGBUILDs for one maintainer.

## 2026-10-02 — D20: Reconciliation ships with the first Run (M2)

Reconciliation ships with the first Run in M2, not with snapshots in M4, because
AGENTS.md §2 requires every Run to report space deleted and space freed.

Rejected: **waiting for M4**, which would ship Runs that break the invariant.

## 2026-10-02 — D21: the recurrence tip is Copy only

The mockup's "Add to ~/.zshenv" button is dropped, and the tip offers Copy only,
because Leteo never edits shell config.

Rejected: **the "Add to ~/.zshenv" button**, which writes to a file the user
owns and Leteo does not.

## 2026-10-02 — D22: the "Demeteo cache" badge becomes "Agent checkout"

The owner badge is a generic "Agent checkout". Its roots are configurable, with
the default `~/Projects/Agentic/projects/*/repos/*`.

Rejected: **a Demeteo-specific badge**, which names one tool where any agent's
checkouts look the same.

## 2026-10-02 — D23: when a worktree is stale

A worktree is stale when git would report it prunable (its gitdir points at a
missing path), or when nothing has been committed or built in it for 14 days.

Rejected: **prunable only**, which misses abandoned worktrees whose gitdir still
exists.

## 2026-10-02 — D24: going to 1.0.0 is a deliberate `major` override

Leaving `0.x` is a deliberate `major` override of Promote Release (D9), and the
user's call.

Rejected: **letting a breaking commit bump to 1.0.0**, which D9 already ruled
out, because one commit's footer should not decide the stability promise.

## 2026-10-05 — D25: OQ1: scanner implementation

**Provisional.** Leteo's Scan engine is the hand-rolled parallel walker on
`std::fs`, `std::thread` and `std::sync::mpsc` (`crates/leteo-bench`,
`walk_std`). It matched `du -sx` exactly, ran in about 0.13–0.14× du's wall time,
and peaked at 14 MB. `jwalk` was not measured, and neither were the cold rows (see
below), so the verdict holds until they are.

The rules, fixed in discovery:

> - Totals must match du exactly, hard links counted once. A contestant that mismatches is disqualified.
> - The in-process walker wins unless du is more than 1.5x faster, or the walker's peak RSS exceeds 300 MB. Progress streaming and cancel come free in-process, which is why it gets the margin.
> - jwalk ships only if it beats the std walker by more than 20%. Otherwise the std walker ships, and jwalk and rayon never become app dependencies.

How they were read (pre-registered): rule 1 first, then rule 3, then rule 2.
"Match" means apparent `== du -sxb` and on-disk `== du -sxB1`. "du more than 1.5x
faster" means `median(walker) > 1.5 × median(du -sxb)`. "Exceeds 300 MB" means
`VmHWM > 292 969 kB`. "jwalk beats std by more than 20%" means
`median(jwalk) < 0.8 × median(std)`. Exactness and memory are hard limits on any
row. A challenger (jwalk over std, du over the walker) must win on every row.

Results: btrfs `/` and `$HOME`, 16 threads, kernel 7.2. Warm means one discarded
warm-up pass, then N = 5 rotating rounds. Wall time is the median of the whole
process, including start-up for every contestant.

| Row | std median | du -sxb median | du -sxB1 median | std / du -sxb | std peak RSS | Exact (apparent, on-disk) |
|---|---|---|---|---|---|---|
| `/` warm | 224 ms | 1 588 ms | 1 595 ms | 0.141 | 7 040 kB | ✓ ✓ |
| `$HOME` warm | 580 ms | 4 475 ms | 4 442 ms | 0.130 | 14 036 kB | ✓ ✓ |
| `/` cold | pending user run | | | | | |
| `$HOME` cold | pending user run | | | | | |

`jwalk` was not run. It is not in the offline cargo cache, and the spike had no
network. Its column is pending, and so is the third required test (std and jwalk
agree on a fixture). du's peak RSS reads n/a because `/usr/bin/time` is not installed;
no rule reads it. The `du -sxB1` timing does not change the verdict.

Exactness used a du → walker → du sandwich, once per measure. On `$HOME` the on-disk
sandwich needed a second attempt because the live tree moved between the two du
runs.

Bench fix (one line): GNU du gives directories and special files 0 apparent bytes
(`usable_st_size`), so the walker counts `st_size` only for regular files and
symlinks, not for every directory inode as the hypothesis stated.

What would flip a pending row:

- **jwalk** ships only if its median is under 0.8 × std on every row. Warm, that is
  under 179.5 ms on `/` and under 463.8 ms on `$HOME`, and it must also match du
  exactly.
- **A cold row** gives du the win only if the std walker's cold median is more than
  1.5 × `du -sxb`'s cold median on every row, or if its peak goes over 292 969 kB on
  any row.

Caveat: the bench sums totals only. A scanner that keeps a size per Item or per
directory will use more memory than these figures.

Rejected, provisionally: **shelling out to `du`**, which is 7–8× slower here
because it walks on one thread, and which streams no progress.

## 2026-10-05 — D26: OQ1 is settled without jwalk

Supersedes the provisional status of D25. The std walker is Leteo's Scan engine.

The evaluation found D25 inconclusive under its own rules. The std walker passed every
criterion that was measured. However, the third rule (jwalk ships only if it is more
than 20% faster) and its agreement test were never run, because `jwalk` could not be
fetched offline. It recommended a narrow pivot to measure jwalk, or else an explicit
waiver. At the evaluation gate, the user approved hardening the std walker
instead. That approval is the waiver: **rule 3 and the jwalk agreement test are waived
for OQ1**, and jwalk was never measured. Rules 1 and 2 and their thresholds stand as
written in D25.

Why the waiver costs little: on warm btrfs, the std walker already runs in 0.13–0.14×
du's wall time, and the evaluation found the walk bound by the kernel's directory
listing and `lstat` calls, not by the queue. jwalk would have to finish `/` in under
179.5 ms and `$HOME` in under 463.8 ms to ship. If a later profile shows the queue
matters, adding jwalk to the app is a §6 Gate request of its own.

Two protocol readings are now fixed:

- **Directory apparent size.** Apparent size counts `st_size` of regular files and
  symlinks only (du's `usable_st_size`). On-disk size counts `st_blocks × 512` of every
  entry, directories included. This replaces the hypothesis's "every directory inode's
  own `st_size`", which du does not do.
- **One sandwich per measure.** Exactness uses du → walker → du once for `-sxb` and
  once for `-sxB1`. "The same round" is read per measure.

The cold rows are still pending a user run (OPEN_QUESTIONS §1). They can only change
the outcome if the walker's cold median exceeds 1.5 × `du -sxb`'s on every row, or its
peak goes over 292 969 kB on any row.

Hardening in `crates/leteo-bench`, which the app's Scan adapter should keep:

- A worker that panics now stops the walk, which returns an error. Before, the
  other workers waited forever.
- A cancel flag is checked before each directory and returns `Interrupted`.
- A thread cap is available, for background Scans; the walker's total CPU is about
  1.6× du's.
- A progress callback runs on the coordinator after each directory.
- The bench caps each contestant run at 10 minutes with coreutils `timeout`. A
  capped run is recorded as a lower bound and never reads as a pass.

Still to do, and owned by the Scan feature, not this spike:

- a pure Scan port and types in `leteo-core`, with the disk adapter in `src-tauri`
  (D5);
- per-Item aggregation, with its memory checked again against the 300 MB ceiling.

## 2026-10-05 — D27: `commands()` is the single source for what is shown and run

`PrivilegedOp::commands()` returns every argv the helper runs, in order, and
`CleanMethod::commands()` wraps it. The Step's displayed command is rendered
from that list and nothing else, so what is shown is what runs (AGENTS.md §2).
`PaccacheTrim` is two passes, because `paccache` cannot apply `keep` and
`keep_uninstalled` in one call: `/usr/bin/paccache -r -k <keep>`, then
`/usr/bin/paccache -r -u -k <keep_uninstalled>`, displayed joined with `&&`.
`command()` is the first argv of `commands()`. D12's field list stays.

Rejected: **running only `command()` and dropping `keep_uninstalled` from v1**,
which loses the canvas's `paccache -rk1 && paccache -ruk0`.

## 2026-10-05 — D28: `CoredumpClean` is a hard-coded `find`

`CoredumpClean` runs `/usr/bin/find /var/lib/systemd/coredump -xdev -mindepth 1
-maxdepth 1 -type f -name 'core.*' -delete`. The directory is hard-coded inside
`commands()`, so the op still carries no path (D12). It matches the canvas's
`rm /var/lib/systemd/coredump/core.*` and stays on one filesystem.

Rejected: **`coredumpctl`**, which has no subcommand that deletes stored dumps.

## 2026-10-05 — D29: detector specificity, and ties go to registry order

When several detectors match one directory, the most specific `Signature` wins:
`KnownPath` (3) > `MarkerBeside` (2) > `CacheDirTag` (1) > `Probe` (0). A tie
goes to the detector listed first in `REGISTRY`. A known path names exactly one
directory, and a marker names its owner, so both beat a tag that only says
"cache".

Rejected: **ranking only marker > CACHEDIR.TAG > generic**, which leaves
`KnownPath` unordered against a marker.

## 2026-10-05 — D30: time is `i64` Unix seconds, and "now" is a parameter

Every timestamp in `leteo-core` (mtimes, parsed timestamps, `last_commit_at`)
is `i64` Unix seconds. "Now" is always passed in, never read, so the core stays
free of I/O and every staleness rule is testable with plain numbers. An age is
computed saturating: a timestamp ahead of now is age 0.

Rejected: **`std::time::SystemTime`**, which the core would have to read from
the clock.

## 2026-10-05 — D31: the generic CACHEDIR.TAG detector has Unknown staleness

The generic CACHEDIR.TAG detector reports `Staleness::Unknown` and is never
orphaned, so its Items are never pre-selected (D16); the user opts in. The tag's
mtime dates when the cache was created, not when it was last used, so it would
make a cache in daily use look stale. A more specific detector on the same
directory wins over it (D29) and can bring a real signal.

Rejected: **the tag's mtime as the staleness signal**, as the ticket's research
suggested.

## 2026-10-05 — D32: a snapper config name may not start with `-`

`SnapperDelete` rejects a `config` that is empty, has a character outside
`[A-Za-z0-9_-]`, or starts with `-`. The leading-`-` rule is stricter than the
character class alone, so a config name can never be read as an option by
`snapper`. Package names for `RemoveOrphans` follow the same rule.

Rejected: **the character class alone**, which lets `--help` or `-c` through as
a config name.

## 2026-10-05 — D33: `PaccacheTrim` requires `keep_uninstalled <= keep` (amends D27)

`PrivilegedOp::validate()` rejects a `PaccacheTrim` whose `keep_uninstalled` is
above `keep`, with `OpError::KeepUninstalledAboveKeep`. D27's first pass,
`paccache -r -k <keep>`, has no `-u`, so it trims every cached package to
`keep`, uninstalled ones included. The second pass can only trim further, so
`{keep: 1, keep_uninstalled: 3}` would leave one version of each uninstalled
package while the op claims three. The range check runs first, so a count of
`10` still reports `KeepOutOfRange`.

Rejected: **swapping the order of the passes**, which does not help, because
the pass without `-u` trims uninstalled packages too, whichever runs second.

## 2026-10-05 — D34: a `PrivilegedOp` validates itself, and runs only what it lists (amends D27)

Deserialising a `PrivilegedOp` validates it. It goes through a private
`RawPrivilegedOp` with `deny_unknown_fields`, then `validate()`, so the helper
cannot hold `snapper delete 0` or a package named `-Rdd` even if it forgets to
call `validate()`, and a stray field is an error, not silently dropped. The
serialised shape D27 pinned is unchanged. The field-less ops are empty struct
variants in the raw mirror, because serde ignores `deny_unknown_fields` on the
unit variant of an internally tagged enum.

`command()` is preview only and `#[doc(hidden)]`: it is the first argv, and
`PaccacheTrim` has two. Whatever executes an op runs every argv of
`commands()`.

`RemoveOrphans` runs `/usr/bin/pacman -Rn --noconfirm -- <pkgs>`, not `-Rns`.
With `-s`, pacman also removes the dependencies the listed packages leave
orphaned, so the list the user approved would not be the whole removal set.
The next Scan lists the new orphans for the user to choose. `validate()` checks
only the names' syntax, so the helper must re-check the list against
`pacman -Qdtq` before running it. A package name may not start with `.`, as
pacman requires, which also rules out `.` and `..`.

`RemoveTree`'s bare `rm` is deliberate: it runs unprivileged, as the user, so
`PATH` is the user's own. Every privileged argv starts with an absolute
`/usr/bin/…` path. Change neither without the other.

Rejected: **showing the recursive `-Rns` set**, which needs a pacman query at
plan time for a list the next Scan produces anyway. **`#[deprecated]` on
`command()`**, which makes every remaining call site, tests included, need an
`allow`.

## 2026-10-05 — D35: a CACHEDIR.TAG never claims a protected root (amends D31)

`Signature::CacheDirTag` refuses a directory, whatever its tag says, when it is:

- the scan root (it has no parent);
- a Volume root (its device differs from its parent's);
- the home directory or an ancestor of it;
- a repository root: it holds `.git`, as a directory or as the file a linked
  worktree has, or it equals `ProjectContext::repo_root`.

A tag is just a file. A tool can drop one by mistake, and a cloned repository
can commit one, so a third party could plant it. Claimed, such a directory
became one emerald "Cache directory" Item with `rm -rf --one-file-system --
/home/<user>`: a false safety claim under AGENTS §4. And because a claim stops
descent, every other Item under it vanished. The refusal lives in the
signature, not in the one detector, so every future `CacheDirTag` detector
inherits it. `MarkerBeside` and `KnownPath` are unaffected.

Rejected: **downgrading such a claim to `YourCall`**. It would still claim the
directory, so the subtree would stay hidden and the user would see one amber
`rm` of `$HOME`. Refusing lets the walk descend and find the real caches inside.
**A `.git`-only check**, which still lets a tag claim `$HOME`, the scan root or a
mount point.

## 2026-10-05 — D36: serde names are kebab-case, field names camelCase

The JSON the frontend reads uses one convention. Enum variant names, and the
tag values of internally tagged enums, are kebab-case. Field names, whether on
structs or inside enum variants, are camelCase. It covers:

- `Category` and `Safety`, whose variant names are kebab-case strings;
- `PrivilegedOp`, tag `op`, whose shape D27 and D34 pinned;
- `CleanMethod`, tag `kind`: `tool-command`, `remove-tree`, `privileged`;
- `Staleness`, tag `kind`: `evidence-mtime`, `explicit`, `unknown`;
- the camelCase fields of `Item`, `RecurrenceTip`, `Settings` (`staleAfterDays`,
  `agentCheckoutRoots`) and `AppInfo`.

This changes the `CleanMethod` and `Staleness` tags, which were camelCase
(`toolCommand`, `removeTree`, `evidenceMtime`). Nothing under `src/` read them
yet. A tagged enum spells it out as
`#[serde(tag = "…", rename_all = "kebab-case", rename_all_fields = "camelCase")]`,
and each type has a test pinning its JSON.

Rejected: **camelCase tags everywhere**, which would rename `Category`, already
pinned to the rail's `NavId` values in `src/nav.ts`, and `PrivilegedOp`, pinned
by the helper contract.

## 2026-10-06 — D37: `PathPattern`, where `*` matches one component, at specificity 3

`Signature::PathPattern { patterns }` matches a directory whose path equals any
one of its patterns, after a leading `~` expands to home. A pattern component
that is exactly `*` matches any one name: one level, never zero and never two.
Matching compares whole components, so `*` never matches part of a name, and a
literal with a space (`Code - OSS`) is compared as it is. Its specificity is 3,
the same as `KnownPath`: both name the exact place a tool keeps its cache, so a
tie goes to registry order (D29). It lets one detector name several builds
(VS Code's 9 paths) or one directory per profile or IDE version (Firefox,
Chromium, JetBrains) without claiming the parent.

Rejected: **glob syntax (`?`, `[…]`, `**`)**, which no detector needs and which
makes "exactly which directories" hard to read off the pattern. **One
`KnownPath` detector per path**, which multiplies ids for one kind of cache and
cannot express a profile name.

## 2026-10-06 — D38: the `~/.cache` remainder is a post-pass, not a detector

`detectors::cache_remainder::remainder(home, entries, claimed)` runs after the
walk, over the directories directly inside `~/.cache` (`CacheEntry`: path and
measured size) and every Item the walk claimed. It is not in `REGISTRY`: which
entries are left depends on what other detectors claimed and on measured sizes,
and the small entries are grouped into one Item, which no rule over a single
directory can express. A registry claim at `~/.cache/mozilla` would also stop the
walk before it reached `cache2`.

An entry is left out when it holds a claimed Item or lies inside one (component
prefix, either way), so `mozilla/` around a claimed `cache2` and a claimed `uv/`
are left out, and everything is when `~/.cache` itself was claimed. An entry not
directly inside `~/.cache`, or whose path is not valid UTF-8 or holds an unsafe
display character, is left out too, as `classify_with` refuses it. Loose files
directly in `~/.cache` are ignored.

Each remaining entry over 50 MiB (`THRESHOLD_BYTES`; exactly 50 MiB is not over)
becomes its own amber "Cache entry" Item with `RemoveTree`. The rest become one
emerald "Other cache entries" Item at `~/.cache`, sized as their sum, whose clean
method is a `ToolCommand` `rm -rf --one-file-system -- <each path, sorted>`, so
the Step shows every path it removes (AGENTS §2). Every remainder Item has
Unknown staleness, so none is pre-selected (D16).

Rejected: **a new `CleanMethod::RemoveTrees` variant** for the aggregate, which is
serde and display churn for what a `ToolCommand` already shows exactly.
**Reporting the leftover bytes of `mozilla/`, `JetBrains/` or `chromium/`** as
Items that overlap the claimed ones, which would count the same bytes twice.

## 2026-10-06 — D39: the Trash's clean method is chosen from `HostContext`

`HostContext { commands }` is plain data: the commands found on `PATH`, which
`src-tauri` fills once per Scan. The core never reads `PATH`, and `Candidate`
carries it so a detector's `clean` can depend on the host.

The Trash detector empties with `gio trash --empty` when the host has `gio`, so
the desktop's own Trash does it. Otherwise it runs `find <Trash>/files
<Trash>/info -xdev -mindepth 1 -delete`, in D28's style, listing only the
subdirectories present. With neither present it falls back to `RemoveTree` of
the Trash directory: a `find` with no starting path defaults to `.`. The Item is
amber and sized as the whole Trash, including `expunged/` and
`directorysizes`, which the `find` form leaves. Per-volume `.Trash-$uid`
directories are out of scope.

Rejected: **always `find`**, which bypasses the desktop's Trash bookkeeping when
`gio` is there. **A `Trash` field on `Candidate`, or a probe of `gio` in the
core**, the first too narrow for the helper ops that will need the same, the
second I/O.

## 2026-10-06 — D40: a Volume is one filesystem, found by UUID

A Volume is one filesystem, identified by its UUID. The btrfs subvolume mounts
of one UUID, such as `/` and `/home`, are one Volume that lists its mounts.
Each mount carries its target, its fsroot, its subvolume (the `subvol=` option,
falling back to the fsroot; btrfs only) and its options.

Detection runs `findmnt -P -b -o TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS,UUID,SIZE,USED,AVAIL`
and `lsblk -P -b -s -o NAME,KNAME,PKNAME,TYPE,PATH` in `src-tauri`, read-only
and without a shell, and hands both texts to `leteo-core` unparsed. Core drops
every mount that is not a Volume:

- a pseudo or virtual filesystem on the denylist in `domain/volume.rs`: `proc`,
  `sysfs`, `tmpfs`, `devtmpfs`, `devpts`, `cgroup`, `cgroup2`, `overlay`,
  `squashfs`, `efivarfs`, `autofs`, bare `fuse` and the like, plus every
  `fuse.*` type, `fuse.portal` included. `fuseblk` is kept: it is a real block
  device, such as NTFS through FUSE;
- a mount without a UUID. No UUID, no Volume.

A Scan walks each mount point of a Volume, not just the first, never crossing
filesystems (`-xdev`) and never following symlinks (AGENTS §2). Two mounts of
one Volume can show the same tree, as a bind mount does; the fsroot kept per
mount lets a later Scan see that and walk it once.

Both tools emit `-P` key/value pairs. Their `-J` JSON would need a JSON parser,
and `leteo-core` may depend on `serde` alone (AGENTS §2), so core tokenizes the
pairs itself.

Encryption is judged from the mounted source device: the Volume is LUKS when
that device's `lsblk -s` chain, walked through `PKNAME`, reaches a
`TYPE="crypt"` device. The columns are named explicitly because `-P` flattens
the inverse tree, and `PKNAME` is the only link left between its rows. A source
lsblk does not list is reported unencrypted; a block filesystem with a UUID
should always be listed.

If either tool fails to start, exits non-zero, prints output that is not UTF-8
or prints a line core cannot parse, the whole detection fails and the picker shows its error state. A
Volume is never reported `encrypted: false` because lsblk was unavailable.

`containsHome` flags the Volume that owns the longest mount target that is an
ancestor of, or equal to, `$HOME`, compared component by component. `src-tauri`
reads `$HOME` and passes it into core, which stays free of I/O.

The command has no process timeout yet. It runs off the main thread, so a hung
tool leaves the picker loading rather than freezing the window; a timeout is a
follow-up.

Rejected: **`encrypted: Option<bool>`**, "unknown" when lsblk fails, which adds
a third state to the picker for a failure that should not happen. **A Volume
per mount point**, which would list one btrfs filesystem two or more times and
count its space each time. **Parsing `-J`** in `src-tauri`, which would move
the parsing out of the pure core and its fixture tests, and add a direct JSON
dependency there.

## 2026-10-06 — D41: volume detection is bounded, and its known gaps (amends D40)

Detection can no longer hang. This supersedes D40's "no process timeout yet":

- `findmnt` runs with `-t no…`, excluding network and automount types (`nfs`,
  `nfs4`, `cifs`, `smb3`, `9p`, `autofs`, `fuse.sshfs` and the like). Its size
  columns make it `statvfs()` every mount it prints, and on a hard NFS mount
  whose server is gone, or a dead sshfs connection, that call can block
  forever. None of these types can become a Volume, so `findmnt` never touches
  them. The core denylist still applies to whatever gets through.
- Each tool has a 10-second deadline. A tool that misses it is killed, and
  detection fails with a timeout error naming the tool, which the picker shows
  in its error state with Retry. Nothing waits on a process stuck in
  uninterruptible sleep.

`src-tauri` canonicalises `$HOME` before core matches it, so a home reached
through a symlink (`/home` → `/var/home`) finds the mount that really holds it.
A path that does not resolve is passed on verbatim.

Known gaps in D40's definition, left as they are for now:

- **Same-UUID clones merge.** Volumes are grouped by UUID alone, so a
  `dd`-cloned USB disk or an LVM snapshot mounted beside its origin becomes
  one Volume. Its sizes and its encrypted flag come from whichever mount comes
  first. The key stays the UUID; grouping non-btrfs filesystems by
  `(uuid, source)` is the candidate fix.
- **UUID-less real filesystems vanish.** ZFS datasets (source `pool/dataset`)
  and multi-device bcachefs get no UUID from `findmnt`, so "No UUID, no Volume"
  drops them. A ZFS root is missing from the picker. How they should
  become Volumes is an open question (OPEN_QUESTIONS §6).
- **A non-UTF-8 `findmnt` row drops its mount.** Leteo shows exact paths, never
  lossy ones, so the row is skipped. If it was the Volume's only mount, the
  Volume disappears; a btrfs Volume quietly loses that mount, and a Scan then
  does not walk it.

D40's bind-mount note holds only for identical fsroots. A bind of a
subdirectory (fsroot `/@home/ana/share` beside a mount of `/@home`) shows a
tree that is already inside another mount. A Scan therefore skips a mount
whose fsroot lies under, or equals, the fsroot of another walked mount of the
same Volume: ancestor de-duplication, not equality.

Rejected: **grouping by `(uuid, source)` now**, which would split nothing on a
normal machine and has no fixture or report to test it against yet. **A
deadline alone, without the type exclusion**, which would turn every stale
network mount into a failed detection instead of a skipped mount.

## 2026-10-06 — D42: the helper's exit codes are its own, 0 to 9

`leteo-helper` exits with one of ten codes, each an `Exit` variant. The table,
with what each code means to the caller, is in the crate docs of
`crates/leteo-helper/src/lib.rs`:

| Code | Variant | Audited as |
|---|---|---|
| 0 | `Ok` | `ok` |
| 1 | `OpFailed` | `failed` |
| 2 | `BadInput` | `refused` |
| 3 | `NotRoot` | not audited |
| 4 | `NoCaller` | not audited |
| 5 | `Rejected` | `refused` |
| 6 | `ProbeFailed` | `refused` |
| 7 | `ToolMissing` | `failed` |
| 8 | `AuditFailed` | not audited |
| 9 | `AuditIncomplete` | line missing |

Every code is below 126, which keeps clear of four that already mean something
to whoever reads the exit status:

- 126 and 127, which pkexec returns when its dialog is dismissed or the user is
  not authorised. D11 maps those to *skipped*, so the app must tell them from a
  helper failure by the code alone.
- 101, which a Rust panic exits with, so a panic never reads as a defined
  outcome.
- 128 and above, which a shell reports as death by a signal (128 + N).

A child's exit code is never forwarded. Its real status goes to stderr and to
the audit line's `statuses`, and the helper exits `OpFailed` (1) whether the
child exited 1, 2, 126 or 127 or was killed by a signal. A forwarded 126 or 127
would read as a polkit refusal, and a forwarded 2 or 5 as one of the helper's
own refusals. `ToolMissing` is only for an argv that could not be spawned.
`Exit::code()` is a `match` without a wildcard, `Exit::ALL` lists every
variant, and `main` returns `ExitCode::from(exit.code())`, never
`process::exit`.

Rejected:

- **Forwarding the child's code**, for the collisions above.
- **`sysexits.h` codes (64–78)**, which have no slot for a root-side re-check
  or an incomplete audit, so their meanings would be bent to fit.
- **One failure code, with the reason only on stderr**, which leaves the Run
  parsing text to tell refused from failed.

## 2026-10-06 — D43: the audit log gates the op before it runs, and records it after

D13's log is written in two phases around the op. "One line per op, with its
exit status and duration" and "if the audit write fails, the op does not run"
cannot both hold for a single write. This is the default the helper spec's OQ2
proposed, and the OQ numbers in D43–D47 are that spec's open questions, each
settled at its default.

- **Before the op, preparation.** After the privilege checks and before stdin
  is read, the helper creates or checks `/var/log/leteo`, rotates the file if
  it is due and opens `audit.jsonl` for appending. If any of that fails, the
  exit is `AuditFailed`: nothing is read, probed or run, and no line is
  written.
- **After the op, one line.** The helper appends one compact JSON line with a
  single `write_all`. If an op ran, whatever its result, and its line cannot be
  written, the exit becomes `AuditIncomplete`, and stderr says what the op did.
  A refusal whose line cannot be written keeps its own exit: nothing ran, and
  that is what the caller most needs to know.
- **What is recorded.** Every run that gets past preparation writes a line: an
  op that ran (`ok` or `failed`), and a refusal from the arguments, the input
  or the re-check (`refused`, with `"argv": null` and empty `statuses`).
  `NotRoot` and `NoCaller` come before the log is touched, and `AuditFailed`
  has no log to write to, so those three write nothing.
- **Rotation.** When `audit.jsonl` holds 5 MiB or more (`AUDIT_MAX_BYTES`) at
  preparation, it is renamed over `audit.jsonl.1`. One old copy is kept, and
  the one before it is deleted. Rotating and opening, and later appending,
  happen under an exclusive `flock` on the directory, so two helpers never
  rotate the same file twice or interleave their lines.
- **Disk full.** Preparation has no bypass, so it fails closed. If the
  directory or the file has to be created, or the rename fails, the op does
  not run. If the file already exists, opening it needs no space, so the op
  runs and a full disk shows up at the line's write as `AuditIncomplete`.
- **Keys.** `timestamp` (Unix seconds, D30), `pkexecUid`, `op`, `args`,
  `argv`, `statuses`, `result`, `exit`, `durationMs` and `reason`: camelCase
  keys, the kebab-case op name, and `args` as core serialises the op, per D36.
  The line is built with `serde_json::json!`, because a derived struct would
  need a direct `serde` dependency.

Residual gaps, accepted:

- A helper killed while its op runs leaves no line.
- Preparation opens the file and drops the lock before the op runs. If a
  concurrent helper rotates the file in that window, the first helper's line
  lands at the end of `audit.jsonl.1`, not in `audit.jsonl`. It is not lost.

Rejected:

- **A two-line format, a start line before the op and an end line after it**
  (OQ2). It closes the killed-mid-op gap, but breaks "one line per op" and
  makes History pair lines. It needs the user's say-so.
- **The systemd journal as the trail**, which D13 already rejected: Leteo's own
  `journal-vacuum` can erase it.
- **Running the op without a log when preparation fails**, even on a full
  disk. An unaudited root run is what the log exists to rule out.
- **Holding the directory lock while the op runs**, which closes the `.1` gap
  but makes a second helper wait on an op that can take minutes.

## 2026-10-06 — D44: snapper's protected ids are snapper numbers, refused in every config

`snapper-delete` refuses snapshot 0, the snapshot mounted as `/` and the one
that is the btrfs default subvolume (D12). The helper's `recheck.rs` checks, as
root and before any command is built, in this order:

1. Snapshot 0 is refused, before any lookup. `validate()` refuses it on input
   too (D34); the re-check also covers an op built as a value.
2. The config must exist: `/etc/snapper/configs/<config>` must be a regular
   file, read without following a symlink. A name holding `/`, or `.` or `..`,
   never matches. An unknown config is `Rejected`.
3. The running snapshot comes from `findmnt -no FSROOT /`. Each line whose path
   ends in `.snapshots/<N>/snapshot` gives `N`, so a booted
   `/@/.snapshots/42/snapshot` protects 42, and `/@` protects nothing.
4. The default comes from `btrfs subvolume get-default /`. The path after
   ` path ` is matched the same way. `ID 5 (FS_TREE)`, and a plain subvolume
   such as `@`, protect nothing.

A snapshot is always compared by its snapper number, never by its btrfs
subvolume ID. In `ID 270 gen 1234 top level 258 path @/.snapshots/7/snapshot`,
snapper calls the snapshot 7, and `snapper delete` takes 7. Comparing 270 would
protect a number snapper may not even have, and let 7 through.

The running and default ids are refused in every config (OQ4), not only in the
config whose subvolume is `/`. Finding that config would mean reading config
files as root. Refusing everywhere over-refuses only when another config has a
snapshot with the same number, and over-refusing is the safe direction.

Every probe fails closed. A tool that cannot start, exits non-zero, misses its
10 s deadline (as D41), prints non-UTF-8 or prints output the parser does not
recognise refuses the op with `ProbeFailed`. That includes a non-btrfs `/`
(OQ3): `btrfs subvolume get-default /` fails there, so on an ext4 `/` with a
btrfs `/home` config, `snapper-delete` is always `ProbeFailed`.

Rejected:

- **The btrfs subvolume ID as the snapshot's number**, for the reason above.
- **Scoping the rule to the root config** by reading its `SUBVOLUME`, which is
  more root-side parsing to relax a refusal that is already safe.
- **Skipping get-default on a non-btrfs `/`**, through
  `findmnt -no FSTYPE,FSROOT /` (OQ3). It changes the decided probe and needs
  approval. Until then, that layout cannot delete snapshots through Leteo.

## 2026-10-06 — D45: `pacman -Qdtq` exiting 1 with no output means no orphans

`remove-orphans` may name only packages that `pacman -Qdtq` lists when the
helper runs (D34). pacman exits 1 when a query matches nothing, so with no
orphan installed it prints nothing and exits 1. `system::orphan_output` judges
the exit: 0 gives the output, and 1 with a blank output gives an empty list.
Anything else is `ProbeFailed`: exit 1 with names printed, any other code, or
death by a signal. An empty list refuses every package as not an orphan
(`Rejected`).

Rejected:

- **Every non-zero exit as a failure**, which turns "there is nothing to
  remove" into a probe error.
- **Exit 1 as "no orphans", whatever was printed.** Names printed with exit 1
  are not pacman's empty answer, so the helper fails closed rather than guess.

## 2026-10-06 — D46: how the helper is hardened

- **The euid comes from `/proc`.** The helper reads its effective uid from the
  second field of the `Uid:` line in `/proc/self/status`, ASCII digits only.
  A file it cannot read or parse is `NotRoot`. It is checked first, before
  stdin is read.
- **`PKEXEC_UID` is attribution, not authentication.** It must be a decimal
  `u32` in ASCII digits only, or the exit is `NoCaller`, and the audit line
  records it. Anyone already root can run the helper directly with any value,
  so polkit decides who runs it, never this variable.
- **Children start from an empty environment.** Every child, op or probe, runs
  by an absolute `/usr/bin/…` path with no shell. It gets `env_clear()`, then
  `PATH=/usr/bin:/usr/sbin` and `LC_ALL=C`, a null stdin and `/` as its working
  directory. Op children also get `HOME=/root`, because the Docker CLI reads
  its config from `$HOME/.docker`. pkexec passes some of the caller's variables
  through, and `LC_ALL=C` keeps tool output in the shape the parsers expect. An
  op argv whose program is not an absolute path is refused before it spawns.
- **Intent only, and bounded.** The helper takes no command-line arguments, and
  any argument is `BadInput`. stdin is read through `take(STDIN_MAX_BYTES + 1)`,
  so input over the 64 KiB cap is refused however long it is. It must hold one
  JSON object and nothing after it but whitespace. serde would also accept the
  array form of a tagged enum, `["coredump-clean"]`, so that is refused.
  `validate()` runs again after deserialising, although D34 already runs it
  there, so the root side checks the op itself. No environment variable,
  argument or cargo feature moves the audit directory. Only the crate's
  `#[cfg(test)]` `AuditLocation::at` points it elsewhere.
- **The audit directory and file are checked, never repaired.** The directory,
  read without following a symlink, must be a real directory owned by root with
  no group or other write bit. An existing one that is not is refused, and
  never chmod-ed. The file must be absent or a regular file before it is
  opened. The open handle must be a regular file owned by root with one link.
  A symlink or hard link planted there cannot make root append to another
  file.
- **Modes are set after create, because of umask.** `DirBuilder::mode(0o755)`
  and `OpenOptions::mode(0o644)` are masked by the umask, which pkexec does not
  reset. So the directory gets `set_permissions(0o755)` when it is created, and
  the file gets `set_permissions(0o644)` on every open. Otherwise a umask of
  077 would hide the log from History.
- **No `unsafe`, and no output that panics.** `#![forbid(unsafe_code)]`, no
  printing macros, which panic on a closed pipe, and no `process::exit`. stderr
  goes through a passed writer, and its errors are ignored.

Rejected:

- **`libc::geteuid`, `nix` or `rustix`**, each a dependency Gate (AGENTS §6).
  `libc::geteuid` is also an `unsafe` call, which `#![forbid(unsafe_code)]`
  rules out.
- **Inheriting pkexec's environment in children**, which lets the caller's
  locale and display variables reach root's tools.
- **`O_NOFOLLOW` through `custom_flags`**, whose constant needs `libc` or a
  per-architecture number. The checks before and after the open cover it, and
  only root can write in the directory between them.
- **Repairing an unsafe directory** with `chmod` or `chown`, which would hide
  tampering. The packaging's tmpfiles.d entry (D10) creates it right.
- **Letting `PKEXEC_UID` decide anything.** It only says who asked.

## 2026-10-06 — D47: the helper runs core's flatpak argv, `--noninteractive`

The M3 ticket said the helper runs flatpak with `-y`. Core's `commands()`
renders `/usr/bin/flatpak uninstall --system --unused --noninteractive`, and
that is what the helper runs (OQ5). `commands()` is the single source of what
is shown and what runs (D27, D34), so the helper never adds, drops or rewrites
a flag. `--noninteractive` asks no questions, as `-y` would, and prints less.
The same holds for the wire names: `journal-vacuum` takes `maxSizeBytes` (D36),
not the ticket's `max_size`.

Rejected:

- **Rewriting the argv to `-y` in the helper**, which would run something other
  than the command the Step showed (AGENTS §2).
- **Changing core to `-y` in this feature.** It changes a pinned argv and what
  every flatpak Step shows, and needs its own ticket if it is wanted.

## 2026-10-06 — D48: the probe parsers live in `leteo-core`, the protected-id rule in the helper

The text the helper's probes print is parsed in `leteo-core`, by pure adapters
(D5): `adapters::pacman::orphans` for `pacman -Qdtq`, and
`adapters::snapshots::{running_snapshots, default_snapshot}` for
`findmnt -no FSROOT /` and `btrfs subvolume get-default /`. They use std alone,
have fixture tests and sit under the core-purity gate. The probes themselves do
I/O, so they live in the helper's `system.rs`, behind its own `System` port:
`crates/leteo-helper` is the later crate D5 named. The bounded probe runner is
copied from `src-tauri`'s `adapters/volumes.rs` (D41), not shared, because the
helper never depends on `src-tauri`.

The rule that uses the parsers, what an op may not touch (snapshot 0, the
running and default snapshots, an unknown config, a package that is not an
orphan), stays in the helper's `recheck.rs` until M4's Snapshots screen needs
it too. AGENTS §3 adds domain types only once a feature needs them, and the
same holds for this rule.

Rejected:

- **Parsing in the helper**, outside the purity gate, where M4's Snapshots
  screen could not reuse it.
- **The protected-id rule in core now**, with one caller.
- **A `System` port in `leteo-core`'s `ports/`**, when the rule that calls it
  is in the helper.
- **Sharing `src-tauri`'s runner**, which would make the helper depend on
  `src-tauri`, and so on Tauri.

## 2026-10-06 — D49: any `<N>/snapshot` tail is a snapper snapshot, whatever its parent

Supersedes the matching rule in D44, steps 3 and 4. D44 read `N` only from a path
ending in `.snapshots/<N>/snapshot`. That is snapper's nested layout,
`@/.snapshots/N/snapshot`. Arch's usual layouts put snapshots in a top-level
subvolume instead: the Arch Wiki's `@snapshots` and archinstall's `@.snapshots`,
each mounted at `/.snapshots`. A snapshot booted through grub-btrfs then shows up in
`findmnt -no FSROOT /` as `/@snapshots/42/snapshot`. D44's rule read that as
no snapshot, so `snapper-delete` let 42 through while the system ran from it. The
guard failed open on the distribution Leteo targets.

`adapters::snapshots` now reads `N` from any path whose last two components are
`<N>/snapshot`, with `N` in ASCII digits only. The component before it is not
checked. The same rule applies to `btrfs subvolume get-default /`'s path. A
subvolume that is not a snapper snapshot but happens to end in `<N>/snapshot`
protects snapper number `N`. That over-refuses, which is the safe direction, as in
OQ4.

Rejected:

- **An allowlist of parents** (`.snapshots`, `@snapshots`, `@.snapshots`). A
  layout nobody listed would fail open again.
- **Reading snapper's configs for the real snapshot subvolume**, which is more
  root-side parsing to narrow a refusal that is already safe.

## 2026-10-06 — D50: the audit log, as built: only preparation gates the op, and fields are bounded

This clarifies D43, and supersedes D46's reasoning for going without `O_NOFOLLOW`.

- **Only preparation gates the op.** D43 calls preparation fail-closed. It is,
  but the ticket's "if the audit write fails, the op does not run" holds only for
  preparation. On a full disk where `audit.jsonl` already exists, preparation
  succeeds and the op runs. Only the line's write then fails, as
  `AuditIncomplete`, and stderr alone says what the op did. The user accepted this,
  keeping OQ2's one line per op. A pre-op start line remains the rejected
  alternative in D43.
- **A partial write is cut back.** A write that fails part way, on ENOSPC say, is
  cut back to the file's length before it, under the directory lock. Otherwise a
  fragment with no `\n` would glue the next record onto it, and History could
  parse neither.
- **Caller-sized text is bounded.** `reason`, and a refusal's `args`, are cut to
  1 KiB (`AUDIT_FIELD_MAX_BYTES`) and end in `…(truncated)`. A cut `args` becomes
  a string holding the start of its JSON. Without the bound, each refused run
  could append about 64 KiB: about 160 refused runs would push every earlier line
  out of `audit.jsonl.1`, and with cached polkit authorisation that takes seconds.
  An op that ran keeps its `args` whole, because the re-check matched them
  against the system.
- **The open cannot be redirected.** D46 said the checks before and after the
  open made up for the missing `O_NOFOLLOW`. They did not: a symlink to
  `/etc/shadow`, swapped in between them, passed every post-open check and got
  `chmod 0644`. Now an absent file is created with `O_CREAT | O_EXCL`
  (`create_new`), which never follows a symlink. An existing file is opened
  without `O_CREAT`, and the open handle must have the same device and inode as
  the `symlink_metadata` taken before it. The directory handle is checked against
  its own `symlink_metadata` the same way.

Rejected:

- **Truncating the `args` of an op that ran**, which would hide what root
  actually did.
- **`O_NOFOLLOW` via `libc`**, still a dependency Gate.

## 2026-10-06 — D51: an op child's output goes through pipes the helper owns

Supersedes D46 and the crate docs where they say an op child inherits the
helper's stdout and stderr. pkexec execs the helper, so an inherited stdout is
the app's own pipe. If the app crashed, was killed or closed that pipe, the
child's next write got `SIGPIPE`, which `Command` restores to its default in the
child. That kills `pacman -Rn` or `snapper delete` part way through, and can
leave `db.lck` and a half-removed package set behind.

Each op child now gets two `std::io::pipe()`s. A thread per pipe relays it to the
helper's stdout or stderr and flushes after each read, so the output still
streams live. After the first failed write, the relay keeps reading and drops
what it reads, so the child never writes to a closed pipe. The helper itself
ignores `SIGPIPE`, as every Rust program does. Both relay threads start before the
child does, so a thread that cannot be created stops the argv before it runs, as
`ToolMissing`. Once the child exits, the relays get 2 s (`RELAY_GRACE`) to pass on
what is left. A process the tool left behind may hold a pipe open indefinitely,
so the helper stops waiting after that. `ToolMissing` now also covers a failure
to create the process, its pipes or its relays, and its docs say so.

The probe drain threads use `thread::Builder` too, so a failure to create a
thread is a `ProbeError`, not a panic: a panic would end a prepared run with no
audit line.

Rejected:

- **Keeping the inherited pipes and recording the risk.** The Run ticket would
  have to keep a pipe open across every crash, which it cannot promise.
- **Merging stdout and stderr into one pipe**, which needs no thread but breaks
  the process contract's two streams.

## 2026-10-06 — D52: the helper's residual risks, accepted for now

- **Children inherit the caller's umask.** pkexec does not reset it, and setting
  it needs `unsafe` or `libc`. A root tool that creates files, flatpak under
  `/var/lib/flatpak` in particular, gets whatever the caller set, `000`
  included. The audit log does not depend on it (D46). The packaging ticket's
  polkit policy must account for it.
- **Reading stdin has no deadline.** A caller that never closes stdin leaves a
  root helper blocked. It holds no lock, so nothing else waits on it. The crate
  docs now require the caller to close stdin once it has written the op, and the
  Run ticket must do so.
- **The version tooling does not follow `leteo-helper`.** `check-versions.mjs`
  and the Promote workflow do not track its `Cargo.lock` entry (OQ7). That
  belongs to the packaging ticket.

## 2026-10-06 — D53: a Step runs one argv or one validated op, never a shell string

`StepKind` has two kinds. `UserCommand { argv }` runs one argv as the user,
without a shell. `Privileged { op }` runs a `PrivilegedOp` as root through
polkit: a Gate. There is deliberately no kind that holds a shell string, and no
field of `Step` is ever run as one. `display` is the exact command line shown to
the user (`CleanMethod::display()`, D27) and is never executed.

The argv comes only from `CleanMethod::commands()`, and is never rewritten after
the Step is built. `needs_root` is derived from the kind alone: it is true
exactly for `Privileged`. A user-level argv cannot escalate, because the shell
rule refuses `sudo`, `pkexec`, `doas` and `su` (D56).

A Step also carries its Category, the ids and paths of the Items it covers,
their summed size (saturating) and a title made of their distinct labels.
`depends_on` exists in the shape but is empty today; when filled, a Step depends
only on earlier ones, and a user-level Step never on a gated one. `Plan`, `Step`
and `StepKind` are `Serialize` only.

Rejected: **a `Shell` or `Script` kind** for commands that want pipes or `&&`,
which would put a string the core cannot check one step from `sh -c`. A
multi-pass op such as `PaccacheTrim` stays one `Privileged` Step and its passes
are listed by `PrivilegedOp::commands()`. **`needs_root` as a free field**, which
could disagree with the kind.

## 2026-10-06 — D54: Items merge by `(Category, commands())`; tree removals never merge

Two selected Items share one Step when they have the same Category and the same
`CleanMethod::commands()`, compared exactly. A command that clears a whole cache
for a tool, such as `uv cache clean` or `gio trash --empty`, then runs once,
however many Items found it.

A `RemoveTree`, and a `ToolCommand` whose program is `rm`, `find` or `cargo`,
never merges. Each removes one tree, and merging would hide which. Two such
Items with the same commands mean one tree would be counted twice, so
`from_selection` refuses them with `DuplicateCommand`, naming both ids.

Rejected: **merging by command alone, across Categories**, which would put one
Step under two rails. **Merging by `display`**, which is a rendering of the
argv, not the argv. **Silently dropping a duplicate**, which would hide a
detector bug and over-report the size.

## 2026-10-06 — D55: Steps run user-level first, in a total order

The user-level Steps run first, then the gated ones, so a Run does everything it
can before the first polkit prompt. Inside each group, Steps sort
by:

1. Category, in rail order (`Category` derives `Ord`, test-pinned);
2. expected bytes, largest first;
3. `display`;
4. the first Item id the Step covers.

The last key breaks every tie, so the key is a total order: the same selection
of the same Scan always gives the same Steps in the same order, and so the same
fingerprint. Steps are numbered from 1 in that order. No `HashMap`, `HashSet` or
`DefaultHasher` is used, so nothing depends on iteration order.

Rejected: **interleaving gated Steps by Category**, which would interrupt the
Run with a polkit prompt between user-level Steps. **A stable sort on a partial
key**, which would let the input order leak into the Plan and its fingerprint.

## 2026-10-06 — D56: a Plan refuses the whole selection on any unsafe Item

`from_selection` checks every selected Item in id order, and the first failure
refuses the whole selection. It does not skip the Item and plan the rest: the
user reviews exactly the Plan that runs, or none.

- **Shell rule.** Every argv, privileged ones included, is refused
  (`ShellString`) when it is empty (`EmptyArgv`), runs a shell (`sh`, `bash`,
  `zsh`, `busybox`, …) or a command wrapper (`env`, `xargs`, `sudo`, `doas`,
  `su`, `pkexec`, `nohup`, `timeout`, `chroot`, …), runs `find` with `-exec`,
  `-execdir`, `-ok` or `-okdir`, has whitespace or a shell character in its
  program name, or has an argument holding `$(`, `` ` ``, `${`, `&&`, `||`, `;`,
  `|`, `>` or `<`. Programs are matched by basename.
- **Remove-path rule**, for user-level Items. Every operand of `rm` (each
  argument after `--`, or every non-option without one) and every starting
  point of `find` must be absolute, valid UTF-8 and free of `..`, and must not
  be `/`, home, an ancestor of home or a mount point. Paths compare component by
  component. A `rm` or `find` with no operand is refused, since it would act on
  the working directory. Privileged ops are checked by `PrivilegedOp::validate`
  instead (D34).
- An Item path that is not UTF-8 is refused: it cannot be shown exactly.

**Names with shell metacharacters become unplannable.** The argument rule also
catches a real path, such as a directory named `a;b`, even though argv is never
shell-parsed. Such a name is rare, and refusing it fails safe. The user sees the
error naming the Item and can deselect it.

**Ancestors of home are refused** (`HomeAncestor`), not just home itself.
`rm -rf --one-file-system /home` deletes home whenever `/home` is on the same
filesystem, which `--one-file-system` does not prevent.

Mount points come from the `ScanResult`, which the caller fills with every
mount target of every detected Volume (D40). None of this checks the disk;
preflight (missing, in use, permission denied) is the run engine's.

Rejected: **exempting path operands from the argument rule**, since argv never
reaches a shell. It is the better UX, but the rule would then rest on knowing
which arguments are paths for every program; revisit if a real name trips it.
**Skipping a refused Item** and planning the rest, which would run a Plan the
user did not see in full. **Refusing only `$HOME` itself**, which leaves
`/home` deletable.

## 2026-10-06 — D57: the Plan fingerprint is FNV-1a 64 over a length-prefixed encoding

`Plan::fingerprint()` digests the ordered Steps the user reviewed. The encoding
starts with the version tag `leteo-plan-v1` and the Step count, then, per Step:
the kind (0 user, 1 privileged), every argv the kind runs, `needs_root`, the
Category's rail id (spelled out, so a serde rename cannot change it), `display`,
the Item paths, the expected bytes and `depends_on`. Every string and list is
prefixed with its length as a little-endian `u64`, so adjacent values cannot run
into each other (`["ab", "c"]` and `["a", "bc"]` differ). Titles are cosmetic
and Item ids are Scan-scoped (D58), so neither is hashed. Bump the version tag
whenever the encoding changes.

The hash is FNV-1a 64, written in `domain/fingerprint.rs` and checked against
the reference vectors. It shows and serialises as 16 lower-case hex characters,
never a JSON number, which would lose precision above 2^53 in JavaScript.

It detects drift; it is not a tamper seal. FNV is not cryptographic, and nothing
is signed. Its job is to tell the run engine that the Plan it rebuilt from its
own `ScanResult` is not the one the user reviewed, because the Scan changed or
the selection did. The run engine never accepts a Plan from the webview: it
rebuilds the Plan and calls `check_fingerprint(reviewed)`, which returns
`FingerprintMismatch` on any difference. The webview cannot add a command by
editing a Plan, because it never sends one.

Rejected: **SHA-256 or another cryptographic hash**, which needs a dependency in
`leteo-core` (serde only, AGENTS §2) and would guard against an attacker the
design already excludes by never accepting a Plan. **`std`'s `DefaultHasher`**,
whose output is not stable across Rust releases. **Hashing the serialised
JSON**, which would tie the fingerprint to serde's field order and spelling.

## 2026-10-06 — D58: an `ItemId` is a position in one `ScanResult`

`ScanResult` holds what one Scan found: its Items in Scan order, the home
directory, and every mount point of every detected Volume. An `ItemId` is the
Item's position in that list. `Item` itself gets no id field.

An id is scoped to the `ScanResult` it came from. Ids are not stable across
Scans: the same path may get another id next time, and an id from an old Scan
may name a different Item, or none (`UnknownItem`). A selection is therefore
only meaningful against the Scan it was made on, and the fingerprint (D57),
which hashes paths and commands but not ids, is what catches a Plan built
against a different one.

Rejected: **an id derived from the path**, a hash or the path itself, which
would look stable while the Item behind it changed size or method. **An `id`
field on `Item`**, which every detector would have to fill and none can know.

## 2026-10-06 — D59: user-level argvs pass a closed allowlist (amends D56)

D56's shell rule is a denylist: it refuses an argv whose program, by basename,
is a known shell or wrapper. A denylist misses whatever it does not name.
`watch "rm -rf ~"` and `script -qc "rm -rf ~"` hand a string to `sh -c`;
`systemd-run rm -rf /home/ana` runs another argv, past the remove-path rule, and
without `--user` asks polkit for root from a user-level Step; `python3 -c`,
`perl -e` and `awk` run inline code that holds none of the shell substrings.

Every user-level argv comes from an in-tree detector, so the set is known. It
now has to match a row of `USER_PROGRAMS`: a program and the leading arguments
it must start with, such as `("cargo", &["clean"])` or
`("uv", &["cache", "clean"])`. Anything else is `UnlistedProgram`. The program
must be the bare name or `/usr/bin/<name>`; `~/.local/bin/rm` is not `rm`. A
detector that adds a tool command adds its row in the same change.

**Basename alone is not enough.** `cargo` and `uv` are tools we run, but
`cargo run`, `cargo install` and `uv run python -c …` run arbitrary code. The
row pins the subcommand too.

**The denylist stays, as the first layer.** It runs before the allowlist, so a
shell or wrapper still reports `ShellString`, which says more than
`UnlistedProgram`, and it gains `watch`, `script`, `systemd-run`, `nsenter`,
`unshare`, `flatpak-spawn`, `bwrap`, `setpriv`, `chrt`, `taskset` and the
interpreters (`python`, `perl`, `node`, `ruby`, `php`, `lua`, the `awk`s,
`tclsh`). It is also the only argv-level layer for privileged Steps.

**Privileged argvs are not allowlisted here.** They come from
`PrivilegedOp::commands()`, already closed by the op enum and
`PrivilegedOp::validate` (D34). A second list would only have to be kept in step
with the first.

Rejected: **extending the denylist alone**, which would stay one missing name
away from a shell. **An allowlist by basename only**, which admits `cargo run`.
**Dropping the denylist**, which would make the error for `sh -c` less clear and
leave privileged argvs with no argv-level check.

## 2026-10-06 — D60: the plan builder fails closed on an unusable scan context

The remove-path rule (D56) compares operands with the `ScanResult`'s home and
mount list. A bad context turns those refusals off without a word: with an empty
home (`HOME` unset) or a relative one, no absolute operand equals home or holds
it, so `Home` and `HomeAncestor` never fire; with no mount points, `MountRoot`
never does. A safety check that fails open on bad context is the wrong default.

`from_selection` now checks the context first, before the selection is read, and
refuses with `InvalidScanContext` when home is not absolute (an empty path is
not), is `/` or has a `..` component, when the mount list is empty (there is
always at least `/`), or when a mount point is relative. The error is the same
whatever is selected.

Rejected: **making `ScanResult::new` fallible**, which would move the rule away
from the checks it protects and make every test fixture handle a `Result`; the
builder is the one place a context is trusted, so it is the place that checks it.
**Skipping only the context-dependent refusals**, which would plan a selection
whose safety the user cannot see was reduced.

## 2026-10-06 — D61: the tree a tool command removes is path-checked (amends D56)

The remove-path rule (D56) only read operands from `rm` and `find`. Every other
allowed program passed unchecked, yet `cargo clean` deletes its whole
`--target-dir`, so `cargo clean --manifest-path /home/ana/p/Cargo.toml --target-dir
/home/ana` planned and would delete home. `uv cache clean --cache-dir <p>` is the
same shape.

The rule now reads those flags too, as `--flag <v>` or `--flag=<v>`, through one
helper. Every `--target-dir` of `cargo clean` and every `--cache-dir` of `uv` goes
through the same checks as a `rm` operand; every value is checked, not only the one
the tool keeps, so a harmless later flag cannot hide a dangerous earlier one.

**`cargo clean` must name `--target-dir`.** Without it cargo picks the tree from
the manifest's workspace or the working directory, which no Step shows, so the rule
refuses it as `MissingOperand`. A flag left without its value is refused the same
way.

**`--manifest-path` must be absolute and hold no `..`.** It decides which project
is cleaned, so it must be shown exactly, but it is not removed, so it is not checked
against home or the mount list.

**`uv` without `--cache-dir` passes.** It then cleans uv's own cache, which is what
the detector shows; refusing it would break plain `uv cache clean`.

Rejected: **refusing `cargo` outright and falling back to `rm -rf` of the target
dir**, which loses cargo's knowledge of what it built. **A per-tool operand table**,
which is more machinery than two arms need today; a detector that adds a tool that
removes a tree adds its arm to `check_remove_paths`.

## 2026-10-06 — D62: a removed path must be written in canonical form (amends D56)

The remove-path rule (D56) compares each operand as a `Path`, which drops a
trailing `/`, a `//` and a `.` component, so `/home/ana/` is still caught as home.
But the argv keeps the raw string, and the difference matters when it runs:
`rm -rf --one-file-system -- /home/ana/.cache/link/`, with `link -> /home/ana`,
reads as a child of home and passed every check, yet the trailing `/` makes rm's
fts resolve the symlink and delete home's contents; without the `/` only the link
goes. A `find` start point with a trailing `/` follows the link the same way.

Every removed path — a `RemoveTree` path, a `rm` operand, a `find` start point, a
`--target-dir` or `--cache-dir` (D61) — that passes the other checks must now have
no trailing `/` (other than `/` itself), no `//` and no `.` component, or it is
refused as `NotCanonical`. The check runs last, so a path refused for what it names
keeps that reason: `/home/ana/` is still `Home`, `/mnt/data/` still `MountRoot`.
Walkers never produce such paths, so no real Item is refused.

The check is lexical because `leteo-core` does no I/O. It closes the cases a string
alone reveals; a symlinked operand written canonically is still the Run's preflight
to resolve.

Rejected: **normalising the operand before it runs**, which would make the Step
show one string and run another; the user approves the exact command (§2).

## 2026-10-06 — D63: a removal never crosses a filesystem (amends D56)

§2 bounds every Scan to one filesystem, and every in-tree removal mirrors it:
`RemoveTree` renders `--one-file-system`, the cache remainder passes it, and the
Trash `find` passes `-xdev`. The plan builder enforced none of it for a tool command.
`rm -rf -- /home/ana/.cache/x` and `find /home/ana/.cache/x -mindepth 1 -delete`
both planned, and a bind mount or another Volume below the operand would be deleted
into. The `MountRoot` refusal only caught an operand equal to a mount point, not one
holding it.

Two layers now close it:

- **`HoldsMountPoint`.** A removed path of which some `scan.mount_points()` entry is
  a strict descendant is refused, for `RemoveTree`, `rm`, `find`, `--target-dir` and
  `--cache-dir` alike. The flags below would only skip the mount, so the Step would
  show a removal that silently does less than it says.
- **`CrossesFilesystems`.** A `rm` whose options lack `--one-file-system`, and a
  `find` without `-xdev` or its synonym `-mount`, are refused. This covers a mount
  made after the Scan, which the list cannot know. For `rm`, only arguments before
  `--` count as options, so a `--one-file-system` operand does not satisfy it.

The flag check runs after every path check, so an argv refused for its path keeps
that reason. No real clean method is refused: each already passes the flag.

Rejected: **adding the flag to the argv** when it is missing, which would make the
Step run something other than what the detector produced and the fingerprint
pinned. **The mount check alone**, which trusts a list taken at Scan time.

## 2026-10-06 — D64: an allowlist row pins the whole argv (amends D59, D61)

D59's rows pinned only the leading arguments, so the rest of each argv was open,
and D61's path check reads only the flags it knows. A trailing argument could move
or widen the removed tree past that check: `cargo clean … --config
build.build-dir=/home/ana` (cargo also removes the build-dir), `uv cache clean
--config-file /tmp/uv.toml` or `--directory /home/ana/evil` (a uv config can set
`cache-dir`, so D61's "uv without `--cache-dir` cleans its own cache" did not hold),
and `cargo clean --target-dir …` with no `--manifest-path` (the Run's working
directory picks the workspace). `gio trash <path>` and `npm cache clean --cache
<path>` had no `check_remove_paths` arm at all, so `gio trash /home/ana/Documents`
planned; a Trash Step in the same Plan would then make it permanent.

Each row of `USER_PROGRAMS` now describes the argv's whole shape:

- **`gio trash --empty`**, exactly, and nothing more — the Trash detector's argv.
- **`cargo clean`** followed only by `--manifest-path` and `--target-dir`, each at
  most once, in either order, as `--f v` or `--f=v`. `--manifest-path` is required.
- **`uv cache clean`** followed by nothing or one `--cache-dir`.
- **`rm` and `find`** keep an open tail: every operand is already path-checked, and
  D63's flag check and the `find` exec-action denylist still apply.

Any other argument, including a repeated flag, is `UnlistedProgram`. The shape check
accepts a missing `--target-dir` or a flag left without its value, so D61 still
reports those as `MissingOperand`. A repeated `--target-dir` no longer reaches D61's
every-value check; the allowlist refuses it first.

**The `npm cache clean` and `uv cache prune` rows are dropped.** No detector produces
them, and D59's rule is that a detector adding a tool command adds its row in the same
change. `check_remove_paths`' fall-through now covers only `gio trash --empty`, which
takes no operand.

Rejected: **adding `check_remove_paths` arms for `gio` and `npm`**, which would
path-check the operands those tools name but leave every unknown flag open, on them
and on `cargo` and `uv` alike.

## 2026-10-06 — D65: the `rm` row is closed (amends D64)

D64 left `rm` with an open tail on the grounds that every operand is path-checked. It
was not: with a `--`, the check read only the arguments after it. GNU `rm` permutes
its arguments, so a non-option before `--` is removed too. `rm -rf --one-file-system
/home/ana -- /home/ana/.cache/x` planned and would have removed the home directory,
and the same held for a mount root or a relative path in that slot.

The `rm` row of `USER_PROGRAMS` now admits exactly `rm -rf --one-file-system --`
followed by one or more operands (`Tail::Operands`), and every argument after that
prefix is path-checked. It is the shape both in-tree producers emit:
`CleanMethod::RemoveTree` and the cache-remainder detector. Any other `rm` —
an operand before `--`, no `--`, other flags, or no operand — is `UnlistedProgram`.
The program may still be `/usr/bin/rm`.

The prefix carries `--one-file-system`, so D63's flag check for `rm` and its option
parser are deleted rather than kept as a second check: no listed `rm` can fail them.
D63's `-xdev` check for `find` stays.

Rejected: **parsing `rm`'s options the way GNU `rm` does**, which would keep the tail
open but leave the check one getopt quirk away from a bypass.

## 2026-10-06 — D66: the `find` row is closed and `Tail::Open` is gone (amends D64, D65)

D64 left `find` with an open tail, guarded by the starting-point path check, D63's
`-xdev` check and the exec-action denylist. That guarded removal through the starting
points and nothing else. `find` also follows symlinks (`-follow`, `-L`, `-H`), reads
its starting points from a file (`-files0-from`) and writes files (`-fprint`,
`-fprint0`, `-fprintf`, `-fls`). `find <start> -xdev -follow -mindepth 1 -delete`
planned and deleted a file outside its starting point, and `find <start> -xdev
-fprint /home/ana/.bashrc` planned and would have overwritten a file nobody was shown.
A denylist cannot close this: on some Arch hosts `find` is bfs, which adds its own
actions, so an open tail would have to track two vocabularies.

The `find` row of `USER_PROGRAMS` now admits exactly `find <start>… -xdev -mindepth 1
-delete`: one or more starting points, then those four arguments last
(`Tail::StartPointsThen`, with the suffix in `FIND_SUFFIX`). It is the shape the Trash
detector emits. A starting point may not start with `-` or be `(`, `)`, `!` or `,`, so
`find -L <start> …` is refused and the starting points the path check reads are
exactly everything before the suffix. Any other `find` — another action, `-mount` for
`-xdev`, an extra test, or no starting point — is `UnlistedProgram`. The privileged
coredump `find` is closed by `PrivilegedOp` and unchanged.

With `rm` (D65) and `find` closed, no row has an open tail, so `Tail::Open` is deleted.

**The exec-action denylist and the `find` filesystem check stay, as defence in
depth.** No listed argv can fail either, but both are a line of matching with no
parser to get wrong — unlike `rm`'s option parser, which D65 deleted. The denylist
also runs before the allowlist and on privileged argvs, and the filesystem check
catches a later row that loosens the suffix.

Rejected: **extending the denylist with `-follow`, `-L`, `-H`, `-fprint*`, `-fls` and
`-files0-from`**, which leaves the next GNU or bfs action open by default.

## 2026-10-06 — D67: `uv cache clean` must name its `--cache-dir` (amends D61, D64)

D64 admitted `uv cache clean` followed by nothing or one `--cache-dir`, and the
remove-path rule let a bare one pass because, with `--config-file` and `--directory`
refused, no config could move that cache. That was wrong. Dropping those flags closed
the argv route only. uv still reads `cache-dir` from `uv.toml` or `pyproject.toml`
`[tool.uv]` in the working directory and its ancestors, from `~/.config/uv/uv.toml`,
and from `UV_CACHE_DIR` and `UV_CONFIG_FILE`. A Step has no working-directory or
environment field, so neither the Plan nor its fingerprint pins any of them, and a
bare `uv cache clean` could remove a tree nobody was shown.

The `uv` row of `USER_PROGRAMS` now requires exactly one `--cache-dir`, so a bare
`uv cache clean` is `UnlistedProgram`. The tree uv cleans is always the one shown, and
the path check covers it. `check_remove_paths` no longer lets a `uv` with no
`--cache-dir` pass; it would be `MissingOperand` if the row ever let one through. No
in-tree detector emits a bare `uv cache clean`.

**cargo has the same gap and stays open.** `cargo clean` also removes
`build.build-dir`, which cargo reads from `.cargo/config.toml` upward, from
`$CARGO_HOME/config.toml` and from `CARGO_BUILD_BUILD_DIR`. The argv cannot pin it
without admitting `--config`, which D64 refused. The Run has to start tool commands
from a fixed working directory with `CARGO_BUILD_BUILD_DIR`, `UV_CACHE_DIR` and
`UV_CONFIG_FILE` removed, and its preflight has to account for the user and project
config files that can still move the removed tree. That is recorded for the run
engine in [OPEN_QUESTIONS.md §7](OPEN_QUESTIONS.md).

Rejected: **adding `--cache-dir` to the argv when it is missing**, for D61's reason:
the Step would run something other than what the detector produced.

## 2026-10-06 — D68: a merged Step must remove every Item it covers (amends D54)

D54 merges Items on `(Category, commands())` alone, and the Step lists every merged
Item's path and adds up its size. Since D67 a `uv` Step is `uv cache clean
--cache-dir <one tree>`, so it removes exactly that tree — yet an Item at
`~/.local/share/uv` with the same argv as one under `~/.cache/uv` merged into it.
The review screen would have shown `~/.local/share/uv` as removed, and the
Reconciliation would have blamed the missing bytes on something like a btrfs
snapshot when the Plan itself over-claimed. The Plan deleted less than it said,
never more, but "shows the user exactly what would be removed" did not hold.

`from_selection` now checks every Step that covers more than one Item: each covered
Item's path must lie, component by component, under one of the trees the Step's
command removes — the same operands the remove-path rule reads (`removed_trees` in
`domain/plan.rs`, shared with `check_remove_paths`). A miss is `ItemOutsideStep`,
naming the Item and the Step's `display`.

- **Refuse, not split.** Consistent with D56: the user reviews the Plan that runs,
  or none. Splitting would give two Steps running the same command, one of which
  frees nothing.
- **`gio trash --empty` is exempt.** It names no tree: it empties the desktop's
  Trash through `gio` (D39), not a path the Plan can compare an Item against.
- **Single-Item Steps are exempt.** The `~/.cache` remainder's "Other cache
  entries" Item has the path `~/.cache`, while its `rm` names the children it
  removes, so "the Item lies under a removed tree" does not hold for it. Only a
  merged Step can claim an Item by sharing a command, which is what this closes.

Rejected: **silently leaving the outside Item unmerged**, which would plan a second
Step that removes nothing. **Checking single-Item Steps too**, which would also
catch a detector pairing a path with an unrelated argv, but needs the `~/.cache`
remainder special-cased first.

## 2026-10-06 — D69: user-level Steps may not repeat a command or nest their trees (amends D54, D68)

D54 refused a repeated command only between Items that never merge, and the
spec's §4.3 note let Items with the same argv in different Categories become two
Steps. Two holes stayed open. Two `gio trash --empty` Items on different rails
ran the same command twice: the second run freed nothing, and its bytes were
counted as expected anyway. And two Steps with different commands could remove
the same tree: a `RemoveTree ~/.cache` beside `uv cache clean --cache-dir
~/.cache/uv`, or a `RemoveTree /p/target` beside the `cargo clean --target-dir
/p/target` for the same project. Both planned cleanly, the inner tree's bytes
were counted twice, and the later Step ran on a tree already gone. The
Reconciliation would then have reported a gap between deleted and freed that was
the Plan's own double count, the same reason D54 gives for `DuplicateCommand`.

After grouping, and after D68's check on merged Steps, `from_selection` compares
every pair of user-level Steps by their lead Item ids:

- Two Steps with the same `commands()` are `DuplicateCommand`, whichever rail
  they sit on and whether or not they merge. It names the two lead Item ids,
  lower first. The never-merge check moved here from grouping, so there is one
  place that refuses a repeated command.
- Otherwise, when a tree one Step removes equals or holds, component by
  component (`Path::starts_with`), a tree another Step removes, the selection is
  `OverlappingRemoval { outer, inner }`, naming both lead Items. The trees are
  the ones `removed_trees` reads, as in D68: a `RemoveTree` path, the `rm`
  operands, the `find` starting points, the `cargo clean` `--target-dir` and the
  `uv` `--cache-dir`. When two trees are equal, the lower lead id is `outer`.

The pairs are checked in lead-id order and the first failing pair wins, like
every other refusal of `from_selection`. A command that names no tree — `gio
trash --empty` — is checked for duplicates only, so it plans beside a Trash
`find`. Gated Steps are out of scope: a `PrivilegedOp` names no tree the Plan
can compare, and identical ops in one Category already merge. A shared name
prefix is not nesting: `/p/target` and `/p/target-old` both plan.

Rejected, as in D54: **silently dropping the repeated or inner Step**, which
hides a detector bug, and would make the Plan shown differ from the selection
the user made. **Merging equal commands across Categories**, which would put
one Step under two rails. **Checking overlaps inside one Step**, such as a `rm`
naming a tree and its child: no detector emits one, and this decision is about
Steps that count the same bytes twice.

## 2026-10-06 — D70: on NVIDIA, turn off explicit sync before the webview starts

On the NVIDIA proprietary driver under Wayland (seen on Hyprland), the dev app
died at webview creation with `Error 71 (Protocol error) dispatching to Wayland
display`: WebKitGTK's DMA-BUF renderer and NVIDIA's explicit sync
(`linux-drm-syncobj-v1`) disagree. Upstream: tauri-apps/tauri#10702, #14924.

`gpu_env::configure()` runs first in `run()`, before any thread exists. When
`/proc/driver/nvidia/version` exists it sets `__NV_DISABLE_EXPLICIT_SYNC=1`,
`GBM_BACKEND=nvidia-drm` and `__GLX_VENDOR_LIBRARY_NAME=nvidia`, each only if
the user has not set it. `LETEO_DISABLE_GPU=1` forces software rendering
(`WEBKIT_DISABLE_DMABUF_RENDERER`, `WEBKIT_DISABLE_COMPOSITING_MODE`) on any
host. Mesa (AMD, Intel, nouveau) keeps WebKitGTK's defaults. Same approach as
Demeteo.

Rejected:

- **Disabling the DMA-BUF renderer everywhere.** It fixes the crash, but costs
  GPU rendering on every host, including the ones that never crashed.
- **Leaving it to the user's environment.** The crash kills the app at launch,
  with nothing pointing at the cause.

## 2026-10-06 — D71: the std walker ships; jwalk does not (S1)

D71 to D80 record the decisions of the Scan engine, `start_scan`, `cancel_scan`
and `rescan_category`. Its code comments cite them as S1 to S10, in that order.

D25 let jwalk ship only if it beat the std walker by more than 20%. D26 waived
that rule because jwalk was never measured, so jwalk did not win, and the std
walker is the Scan's walker. It is **copied** from `crates/leteo-bench/src/lib.rs`
into `src-tauri/src/adapters/scan/walker.rs`, with D26's hardening kept: a worker
panic stops the walk, a cancel flag is checked before each directory, and a
thread cap applies (at most 8 workers, never more than the available cores). The
copy adds owners, so it counts bytes per Item rather than one total, and a skip
set (D77). `src-tauri` gains no dependency on `leteo-bench`, `jwalk` or `rayon`.

Rejected: **depending on `leteo-bench`**, which the crate table forbids: the bench
is never an app dependency. **Adding jwalk now**, which would need a measurement
D26 waived and is a §6 Gate request of its own.

## 2026-10-06 — D72: a Scan reports one result per detector, keyed by its id (S2)

A `ScanReport` holds one `CategoryResult` per detector in the registry, in
registry order and present even when it found nothing, then one for the
`~/.cache` remainder (D38). Its `id` is the `Detector::id`, or `cache-remainder`.
`rescan_category(categoryId)` takes that id; any other id fails with
`unknown Category: <id>`. The coarse `domain::Category`, the rail screen, stays a
field of each result, so the UI can still group results by screen.

Every current detector is `SystemApps`, so per screen there would be one result.
"A probe failure becomes that Category's error" and "a rescan re-runs only the
named detector" only make sense per detector.

Rejected: **one result per `domain::Category`**, which would put every detector's
Items and errors in one bucket and make a rescan re-run all of them.

## 2026-10-06 — D73: one read bound, `MAX_READ_BYTES`, is 64 KiB (S3)

`leteo_core::domain::MAX_READ_BYTES` goes from 4 KiB to 65 536 bytes. It bounds
both reads the Scan makes: the head of each `files_to_read` file and the tail of
a linked worktree's `<gitdir>/logs/HEAD`, from which the last commit time is
parsed. `src-tauri` defines no second bound; it only converts this one to a
`u64`. A file is read only when its lstat says it is a regular file, checked
again once it is open, and its bytes are decoded lossily.

The Scan ticket asked for reads "up to 64 KiB", and core stays the single source
of the number. The cost is up to 64 KiB per matching file, held only until the
directory is classified.

Rejected: **keeping 4 KiB**, which contradicts the ticket and cuts a reflog tail
short more often. **A separate bound for `logs/HEAD` in `src-tauri`**, a second
number to keep in step.

## 2026-10-06 — D74: an unreadable directory is offered, then an Item or denied (S4)

When a directory cannot be listed, the engine still offers it to the registry,
with no entries:

- claimed by a detector, it becomes an Item: `sizeBytes` is what could be
  measured, at least its own inode, and `sizeComplete` is `false`. It is **not**
  listed as denied;
- unclaimed, it becomes a `DeniedPath` in `report.denied`, with reason
  `permission-denied` or, for any other error, `unreadable`, plus its owner uid
  and mode bits when an `lstat` still gives them. Its path is decoded lossily,
  so the report always serialises.

An unreadable directory inside a claimed Item is never listed as denied; it only
sets that Item's `sizeComplete` to `false`. One inside a `~/.cache` entry is
denied and also marks the remainder Item that holds the entry incomplete, so a
lower bound is never shown as exact. A directory that vanished during the walk
(`NotFound`) is ignored.

This is how a path such as `/var/lib/docker` shows without root: a detector that
knows the path claims it even though it cannot look inside. A size from a probe
such as `docker system df` needs a Probe detector, which does not exist yet.

Rejected: **listing every unreadable directory as denied**, which would hide an
Item the user could still act on through a gated Step. **Leaving it out**, which
would make the report look complete when it is not.

## 2026-10-06 — D75: probe readings are not Items (S5)

A `Signature::Probe` detector runs its argv after the walk: an absolute program,
no shell, stdin closed, a 10 s deadline (`PROBE_TIMEOUT`) and the Scan's cancel
flag. A probe that succeeds adds `ProbeReading`s (label and size) to its
`CategoryResult.readings`, and they count towards its `totalBytes`. They have no
path and no clean method, so they are never pre-selected and can never be
removed. They are **not** subtracted from `unclaimedBytes` (D79): a probe can
measure space the walk never counted.

A probe failure — an empty argv, a relative program, a spawn error, a non-zero
exit, a timeout or output that is not UTF-8 — sets that `CategoryResult.error`,
and the Scan still completes. A cancel while a probe runs kills it, and the Scan
is `cancelled`. `ProbeReading` moved from `detectors` to `domain` so the report
can serialise it; `detectors` re-exports it under its old path.

`REGISTRY` has no Probe detector yet. Whether a reading should become an Item,
with a clean method of its own, is left to the first Probe detector's ticket.

Rejected: **an Item per reading now**, which needs a clean method for each, and
no detector to say what it is.

## 2026-10-06 — D76: a hard link counts once per Scan; the first owner wins (S6)

One `(dev, ino)` set spans the whole Scan: every walked mount and every owner.
A non-directory with more than one link is counted once, for whichever owner
(an Item, a `~/.cache` entry or the unclaimed rest) the coordinator absorbs it
under first. A rescan keeps one such set across its own roots.

"Counted once" is the invariant. In a parallel walk the order in which two
owners reach the same inode is not stable, so which of them gets a shared link
can change between Scans. Saying so is the honest option.

Rejected: **splitting a shared link's bytes between its owners**, which shows
fractional bytes nothing frees. **Counting it under every owner**, which counts
it twice.

## 2026-10-06 — D77: which mounts a Scan walks, and the paths it skips (S7)

`domain::walk_mounts(&Volume)` is D41's de-duplication as a pure rule. It drops
any mount whose fsroot has another mount's fsroot as a strict ancestor, compared
component by component, and keeps only the first of equal fsroots, in findmnt
order. So `/@` and `/@home` are both walked, while `/@/.snapshots` and a bind
mount of a subdirectory are not. Each kept mount is a root walked on its own
`st_dev`.

Every mount target of every detected Volume goes into a skip set. A directory
whose path is in it is not entered, even when its `st_dev` matches the root's.
That catches a bind mount of the same filesystem, which `-xdev` alone would walk
twice. A root is never skipped itself. The walk matches the skip set by exact
path, since nothing below a directory it does not enter is reached; a rescan,
which starts from paths rather than descending, drops any root at or below a
skipped path. Nested btrfs subvolumes, `/.snapshots` and Docker's among them,
have their own `st_dev` and are left out by the device rule.

How this behaves on a real machine (`/.snapshots` not entered, `walk_mounts` on
its real mount table, cancel latency on a large tree) is a manual check: the
gate runs only on temp-dir fixtures, and proves the rules through pure unit
tests.

Rejected: **walking every mount of the Volume**, which counts a bind mount's tree
twice. **Relying on `st_dev` alone**, which a bind mount of the same filesystem
passes.

## 2026-10-06 — D78: no Scan port; D26's port item is closed (S8)

The engine is an adapter in `src-tauri/src/adapters/scan/` that calls pure core
functions: `walk_mounts`, `walk::visit_with` and `may_enter`, the evidence
unions, the git parsers, `cache_remainder::remainder` and
`detectors::scan::report`. No domain rule calls back into the walker, so
`ports/` stays empty, and D26's "a pure Scan port and types in `leteo-core`" is
closed as not needed: the types are in core, the port is not. ARCHITECTURE's
rule stands: add a port only when a domain rule needs one.

D26's other open item, per-Item aggregation with its memory checked again
against the 300 MB ceiling, is built but not measured. `npm run checks` cannot
run a Scan of `/`, so no test asserts it. A manual `VmHWM` reading on `/` and
`$HOME` is due before release.

Rejected: **a `Walker` trait in `ports/` now**, an abstraction with one
implementation and no caller in the core.

## 2026-10-06 — D79: what `unclaimedBytes` means (S9)

`unclaimedBytes` is the on-disk bytes the walk counted minus the `sizeBytes` of
every Item in the report, `cache-remainder` Items included, saturating at 0.
Probe readings are not subtracted (D75). After a rescan, the new result replaces
the old one and `unclaimedBytes` is recomputed against the original walk's
count, which is not redone. Space the rescan finds that the walk never counted
lowers `unclaimedBytes` rather than raising the total.

One definition, computed in core, is what the UI can rely on.

Rejected: **subtracting readings**, which would subtract space the walk may
never have seen.

## 2026-10-06 — D80: a rescan needs a previous Scan in this app session (S10)

`rescan_category` starts from the paths the Category claimed last time, plus
its detector's known roots, so it needs the last report. The session keeps the
last completed Scan, with its Volume, roots, skip set and home, in memory only.
Without one, the rescan fails with `no Scan has run yet`; a restart of the app
loses it. A cancelled or failed Scan does not replace the one kept.

A Scan and a rescan share one busy slot, so only one runs at a time; a second
gets `a Scan is already running`. The rescan's roots must still be directories,
under a walked root, on its device and outside the skip set and every other
Category's Items. Each is classified against the whole registry and kept only if
the named detector still wins it, so a rescan never claims what a full Scan
would not.

Rejected: **a rescan with no previous Scan, from known roots alone**, which has
no Volume to bound it and no report to merge into. **Persisting the last Scan**
across restarts, which would rescan against a disk that may have changed
underneath it.

## 2026-10-07 — D81: on btrfs, only the same subvolume covers a mount; snapshot containers are never walked

Amends D77's mount rule. D77 dropped a mount whenever another mount's fsroot was a
strict ancestor of its own. On btrfs that is wrong: an ancestor fsroot does not
cover a different subvolume, because the walk stops at its `st_dev`. With the top
level mounted (fsroot `/`, as the snapper rollback layout and timeshift's
`/run/timeshift/…/backup` do), D77 kept only that mount. Its walk could not enter
`@` or `@home`, so the Scan completed and reported almost nothing. D77 also kept
snapshots out only as a side effect: the flat layout's `/@snapshots`, mounted at
`/.snapshots`, has no ancestor and was walked. A snapshot booted as `/`
(`/@snapshots/42/snapshot`, D49) was dropped because `/@snapshots` is its
ancestor.

`walk_mounts` now applies two rules:

- **Ancestor covering needs the same subvolume.** A mount is dropped when another
  mount on the same `subvolume` has a strictly ancestral fsroot. A bind mount of a
  subdirectory inside one subvolume (`/@home/ana/share`, subvolume `/@home`) is
  still dropped beside `/@home`. The top level, and any subvolume nested under a
  mounted one, are each walked as their own root. Non-btrfs mounts have no
  subvolume, so D77's rule holds for them unchanged, as does keeping the first of
  equal fsroots.
- **Snapshot containers are excluded on purpose.** A btrfs mount whose fsroot ends
  in `.snapshots`, `@snapshots` or `@.snapshots`, the layouts D49 names, is never
  walked. A snapshot booted as `/` (fsroot ending `<N>/snapshot`) is walked, since
  it is the running system.

The accepted fail direction: a snapshot container with a name not on that list is
walked, and its contents are shown as Items or unclaimed space. Nothing is deleted
without being shown first, so an unlisted layout over-reports and never deletes
unseen. That is the opposite trade to D49's guard, which must fail closed because
it gates a deletion.

Rejected: **keeping D77's rule and recording the top-level case as an open
question**, which leaves a common Arch layout with an empty Scan. **Reading
snapper's configs to find the snapshot subvolume**, which needs root-side parsing
for a rule that only decides what is measured.

## 2026-10-07 — D82: a rescan leaves `unclaimedBytes` as the Scan measured it

Amends D79. D79 recomputed `unclaimedBytes` after a rescan as the original walk's
count minus every Item's size. That count is frozen, so the recomputation moved
Item changes into unclaimed space. An Item that grew by X lowered
`unclaimedBytes` by X, though no unclaimed data changed. An Item a Run removed,
the main reason to rescan, put its whole size back, though those bytes were no
longer on disk. The Reconciliation reads exactly that after-Run report.

The rule replacing D79's rescan sentence: a rescan walks only its Category's
roots and never re-measures unclaimed space, so it does not change it.
`replace_category` swaps the Category in and leaves `unclaimedBytes` as the full
Scan's walk measured it. Only a new full Scan changes it. D79's definition for a
full Scan is unchanged.

A drift remains. A rescan starts a fresh `(dev, ino)` set (D76), so a hard link
the full Scan counted in unclaimed space can be counted again inside the
rescanned Item. That double count is at most the size of such shared links.

Rejected: **keeping the walk's count and recomputing**, which misreports the
after-Run number. **Marking `unclaimedBytes` stale after a rescan and hiding it**,
which hides a number that is still right for the space the rescan did not touch.

## 2026-10-07 — D83: an orphan `target/` needs the name `target` and cargo's tag (amends D35)

cargo writes the same `CACHEDIR.TAG` into `~/.cargo/registry` as into every
`target/`, byte for byte, and anyone can commit a tag. An orphan target is
emerald and starts ticked (D16), so the tag alone must never make one. The
`cargo-target` detector's `Signature::MarkerOrTag` claims a directory only when
it is named `target` and either its parent holds a `Cargo.toml` regular file or
it holds a valid `CACHEDIR.TAG` whose text contains `created by cargo`. The tag
branch refuses a protected root exactly as `CacheDirTag` does: D35's refusal now
covers this signature too, so a `target` holding `.git` is never claimed. The
Item is orphaned when no `Cargo.toml` sits beside it and it is not a configured
shared target dir (D84).

A tagged directory with any other name is left to the generic `cachedir-tag`
detector, which never pre-selects it. That departs from the mockup's orphan row
`~/.cache/stratos-bar-arch-target`, which is now a System & apps cache, not an
Orphan target (OPEN_QUESTIONS).

Rejected:

- **The tag alone.** A cloned repository with cargo's tag text in `docs/` would
  get `docs/` ticked for `rm -rf`, and the registry would be an orphan target.
- **Accepting other names when cargo-shaped content is present**
  (`.rustc_info.json`, a `debug/` or `release/` child). It is weaker evidence
  for an Item that starts ticked; it stays an open question.

## 2026-10-07 — D84: the configured shared target dir is its own detector, cleaned by `RemoveTree` (amends D29)

A target dir set by `build.target-dir` or `CARGO_TARGET_DIR` has no `Cargo.toml`
beside it, but it is live, so it is never an orphan. It gets its own detector,
`cargo-shared-target`, with `Signature::ConfiguredTargetDir`: a directory listed
in `HostContext::cargo_target_dirs` (D89) that holds cargo's tag and is not a
protected root. Its clean method is `RemoveTree`, since `cargo clean` needs a
manifest and this dir has none, and the path shown is the exact path removed.

D29's ranking gains the two new signatures: `ConfiguredTargetDir` is 3, beside
`KnownPath` and `PathPattern`, and `MarkerOrTag` is 2, beside `MarkerBeside`. A
configured dir named `target` matches both and goes to `cargo-shared-target`.
So every non-orphan `cargo-target` Item has a `Cargo.toml` beside it, and its
command is exactly `cargo clean --manifest-path <parent>/Cargo.toml
--target-dir <path>`.

Rejected:

- **`cargo clean --target-dir <dir>` with no manifest**, which fails outside a
  package.
- **One detector for both**, which breaks the rule that every non-orphan
  `cargo-target` command pins its manifest and target dir.
- **Leaving the shared dir to `cachedir-tag`**, which never pre-selects it but
  files the user's live build cache under System & apps.

## 2026-10-07 — D85: `~/.cargo/registry` and `~/.cargo/git` are cleaned by `rm` of their cache subdirs

On the pinned 1.97.0 toolchain `cargo clean gc` exists, but it fails with "the
`cargo clean gc` command is unstable, and only available on the nightly
channel", and every `--max-*` flag is unstable. So `cargo-registry` removes the
present ones of `cache`, `index` and `src`, and `cargo-git` the present ones of
`checkouts` and `db`, in one `rm -rf --one-file-system --` over their sorted
paths. With none present, the directory goes as one tree. The directory itself,
its `CACHEDIR.TAG` and the `.package-cache` lock stay. Both carry the note
"Close running cargo builds first."

Each directory is claimed whole by a `KnownPath` detector (3), so the generic
`cachedir-tag` (1) no longer takes `~/.cargo/registry` by its tag.

Rejected:

- **`cargo clean gc`**, nightly-only on the toolchain Leteo pins.
- **A `PathPattern` on `~/.cargo/registry/*`**, which never fires: the tagged
  parent is claimed first and the walk does not descend into it.
- **`RemoveTree` of the whole directory**, which also drops the tag and the lock
  a running cargo holds.

## 2026-10-07 — D86: owners are computed in `Claim::item`, for Build artifacts only

An Item's `owner` is set generically in `Claim::item` from the
`ProjectContext`, and only for `Category::BuildArtifacts`. The `Detector`
struct gains no field. The kind follows **BuildLeftover > AgentCheckout >
Worktree > Repo**: a path below `<pkgbuild_dir>/src/` is a Build leftover, a
path under an agent root (D22) an Agent checkout, a linked worktree (or one
whose gitdir is missing) a Worktree, and a path in a repository a Repo. The
group key is the PKGBUILD dir for a Build leftover, else `worktree_of`, else
`repo_root`.

An agent checkout that is a linked worktree groups under its main repository.
One that is an independent clone groups on its own, since only the remote URL
could tie it to the repo. "Orphan" is not an owner kind: it stays
`Item::orphaned`.

Rejected:

- **A per-detector owner field**, which every Build detector would repeat.
- **Owners on every Category**, when only Build artifacts group by checkout.
- **An `Orphan` owner kind**, which would duplicate `orphaned` and could
  disagree with it.

## 2026-10-07 — D87: the stale-worktree rule, and its threshold from Settings (amends D23)

`stale_worktree(item, now, settings)` is pure. A worktree is stale when its
gitdir is missing, or when its last activity, the later of its last reflog
commit and the Item's own staleness time, is known and strictly older than
`Settings::stale_after_days`. That defaults to 14, D23's 14 days, which are now
a setting rather than a constant. With no evidence of activity at all, it is
not stale, as `Unknown` is never stale under D16. An Item outside a linked
worktree is never stale here.

The rule only labels the Item. Pre-selection is unchanged: D16 still ticks an
emerald Item only when it is orphaned or its own staleness is old, so a stale
worktree's `target/` does not start ticked for being in a stale worktree.

Rejected:

- **D23's 14 days as a constant**, a second threshold beside the one the user
  already sets.
- **Treating no evidence as stale**, which would label a worktree Leteo knows
  nothing about.
- **Ticking a stale worktree's Items**, which changes D16 and needs the user's
  decision (OPEN_QUESTIONS).

## 2026-10-07 — D88: directory mtimes enter the evidence, read by `NewestMtime`

cargo touches `target/.rustc_info.json` and the profile dirs (`debug`,
`release`, custom profiles, `<triple>/`) on each build, but `DirEvidence` held
file mtimes only. It gains `dir_mtimes`, every child directory's mtime. A new
`StalenessSignal::NewestMtime { files, child_dirs }` reads the newest of the
named files and, when asked, every child directory, from the claimed directory
only, never its parent. A tie goes to the first candidate.

Rejected:

- **A list of well-known profile names**, which misses custom profiles and
  target triples.
- **Falling back to the parent**, as the other signals do, which would read a
  project's own mtimes as its build output's.

## 2026-10-07 — D89: the shared-target-dir set is scan-wide host data; core only parses

The configured target dirs are `HostContext::cargo_target_dirs`, a set, never
per-directory evidence. Core provides only the pure parser
`adapters::cargo_config::target_dir`, a TOML subset that reads `build.target-dir`
and returns `None` for anything it does not support (D5). Later, the engine
fills the set from `~/.cargo/config.toml` (or legacy `~/.cargo/config`), read in
full rather than through the 4 KiB per-dir read, and from the `CARGO_TARGET_DIR`
and `CARGO_BUILD_TARGET_DIR` environment variables. A set is needed because the
recurrence tip (D90) suggests `CARGO_TARGET_DIR`, which no config file shows.

Rejected:

- **`config.toml` in `files_to_read`**, which reads every `config.toml` on the
  Volume and lands `~/.cargo`'s content where no `target/` candidate can see it.
- **One optional path from the config alone**, which flags the dir a user made
  by following Leteo's own tip as an orphan, and pre-selects it.
- **A TOML crate**, a dependency Gate the purity gate also rejects.

## 2026-10-07 — D90: the recurrence tip is scoped by a post-pass

`cargo-target` carries the copy-only tip (D21). After the walk,
`scope_recurrence_tip`, a pure pass like D38's, keeps it only on `cargo-target`
Items whose group holds at least two `cargo-target` Items, one of them a
Worktree or an Agent checkout. Every other `cargo-target` Item loses it,
including one with no owner or no group. The tip's snippet points at
`~/.cache/cargo-target`, a directory not named `target`, so D83 can never flag
it as an orphan.

Rejected:

- **The tip on every target Item**, which tells a lone repo it builds its
  dependencies twice.
- **Deciding per directory during the walk**, where a claim cannot see its
  sibling checkouts.

## 2026-10-07 — D91: a rustup toolchain named with a leading `-` is removed by `RemoveTree`

`rustup-toolchain` claims each `~/.rustup/toolchains/*` (D37) as its own amber
Item and cleans it with `rustup toolchain uninstall <name>`, so rustup updates
its own records. A name starting with `-` would be read as an option, and a
name that is not UTF-8 cannot be passed on, so either is removed as one tree.

Rejected:

- **`--` before the name**, which rustup's parser was not shown to accept.
- **Not claiming such a toolchain**, which hides its space from the user.

## 2026-10-07 — D92: a `target/` is claimed only when it holds cargo's tag (amends D83)

When `--target-dir` is passed, cargo 1.97 checks that directory's `CACHEDIR.TAG`
and refuses to clean without one: "cannot clean `<path>`: missing or invalid
`CACHEDIR.TAG` file". D83 also claimed a tag-less `target/` through the
`Cargo.toml` beside it, so its Item showed a `cargo clean --manifest-path …
--target-dir …` that would fail, was pre-selected when stale (D16), and its Run
would free nothing.

`cargo-target` now does what cargo does. `Signature::MarkerOrTag` is replaced by
`Signature::NamedTag`: a directory named `target` holding a valid `CACHEDIR.TAG`
whose text contains `created by cargo`, whether or not a `Cargo.toml` sits
beside it. A tag-less `target/` is not claimed, and the walk descends into it.
The `Cargo.toml` beside a claimed `target/` still decides its clean method and
whether it is an orphan. The specificity stays 2. Since the tag is now always
read through `valid_tag`, D35's protected-root refusal covers every match: a
`target/` holding `.git`, or that is the project's repo root, is never claimed,
even beside a `Cargo.toml`.

Rejected:

- **Claiming it and removing it with `rm -rf`.** It would pre-select a
  directory that cargo itself will not call its own.
- **Claiming it as `YourCall`.** Safety belongs to a detector, not to an Item,
  and the registry has no per-Item safety to give one `target/` amber.

## 2026-10-07 — D93: `cargo clean` pins `build.build-dir` to the shown path (amends D83, D84)

On the pinned 1.97.0 toolchain `build.build-dir` is stable, and `cargo clean`
removes the build dir as well as the target dir. `--target-dir` does not
override it. With `[build] build-dir = "<dir>"` in a project's, an ancestor's or
`~/.cargo/config.toml`, or with `CARGO_BUILD_BUILD_DIR` set, D84's `cargo clean
--manifest-path <parent>/Cargo.toml --target-dir <path>` also removed `<dir>`:
a directory never shown, possibly a build cache shared by every project, and
not counted in the Item's size. That broke the rule that nothing is deleted
without first being shown.

The command is now `cargo clean --manifest-path <parent>/Cargo.toml
--target-dir <path> --config build.build-dir="<path>"`. A `--config` on the
command line overrides every config file and `CARGO_BUILD_BUILD_DIR`, so the
build dir is the shown path, and cargo deletes only what was shown. The value is
a TOML basic string with `\` and `"` escaped; a claimed path has no control
characters. The argv has no shell, so nothing else is quoted. The Item's size is
unchanged.

Rejected:

- **`rm -rf --one-file-system --` for every `target/`.** It removes only the
  shown path, but loses cargo's own check that the directory holds its tag.

## 2026-10-07 — D94: `NewestMtime` also reads `deps/`, `.fingerprint/` and `incremental/` (amends D88)

D88 read a cargo target dir's staleness from `.rustc_info.json` and the profile
dirs' own mtimes, and said each build touches them. Neither holds.
`.rustc_info.json` is rustc's info cache: cargo rewrites it only when that cache
is stale, after a new rustc or a change of flags or environment. A profile dir's
own mtime changes only when a direct entry is added, removed or renamed, such as
an uplifted binary. `cargo check`, `cargo test`, clippy and rust-analyzer write
only into `<profile>/deps`, `<profile>/.fingerprint` and
`<profile>/incremental`. A library worked on every day without `cargo build`
could therefore look more than 14 days stale and be pre-selected for a full
rebuild (D16), the outcome D16 rejects.

`DirEvidence` gains `nested_dir_mtimes`, keyed `"<child>/<name>"`: for every
child directory on the Scan's device, the `lstat` mtime of each directory inside
it whose name is in `nested_dirs_of_interest()`, a union over `REGISTRY` like
`files_of_interest()`. Only directories count, never a symlink, and only on the
Scan's device. `StalenessSignal::NewestMtime` gains `nested_dirs`. It compares
the files, then the child dirs when `child_dirs` is set, then every nested entry
whose inner name is listed, in key order. The first wins a tie, and a nested
winner is reported as its key, such as `debug/deps`. `cargo-target` and
`cargo-shared-target` list `deps`, `.fingerprint` and `incremental`, and share
one `RUSTC_INFO` constant. A non-profile child such as `doc/` still counts as a
child dir.

Rejected:

- **Profile dirs alone**, D88 as it was, which miss `check`, `test`, clippy and
  rust-analyzer.
- **The newest mtime over the whole tree**, which would cost a full `stat` walk
  of every `target/` for a staleness signal, where three named `lstat`s per
  child directory are enough.

## 2026-10-07 — D95: the tip names `$HOME`, and `~/.cargo/config` wins over `config.toml` (amends D89, D90)

D90's snippet was `export CARGO_TARGET_DIR=~/.cache/cargo-target`. fish expands
`~` only at the start of a token, so there it stores a literal `~`, and cargo
builds into `./~/.cache/cargo-target` inside every project. The obvious cleanup
of that directory is `rm -rf ~`, which a cleaner must not invite. The snippet is
now `export CARGO_TARGET_DIR="$HOME/.cache/cargo-target"`, which bash, zsh and
fish all expand. It still points at a directory not named `target`, so D83 still
cannot flag it as an orphan.

D89 said the engine reads `~/.cargo/config.toml`, or the legacy
`~/.cargo/config` when it is absent. cargo does the opposite: when both exist
it reads the file without the extension. The engine reads `~/.cargo/config`
when it exists, else `~/.cargo/config.toml`. Nothing reads either file yet, so
only the docs change.

Rejected:

- **`${HOME}` or an unquoted `$HOME`**, which work too, but the quoted form
  also survives a home path holding spaces.

## 2026-10-07 — D96: a mixed-safety Category card takes the emerald tone

A CategoryResult can contain both regenerating and user-decision Items. Its
Overview card uses the safe tone when at least one Item regenerates, and its
toggle selects or clears only those emerald Items. The card detail counts its
amber Items as needing the user's call. An all-amber card has no toggle and
opens its Category through **Choose items**. This keeps amber Items opt-in even
when they share a Category with safe output.

## 2026-10-07 — D97: selection is keyed by Item path and reseeded after a Scan

The frontend selection store holds Item paths. On every completed Scan report,
it replaces the selection with precisely the paths of Items that are both
preselected and regenerating. A Rescan therefore loses manual ticks once its
new report lands; navigation between rail entries preserves them until then.
Paths match the concrete Items in the report and need no new frontend ID.

## 2026-10-07 — D98: Capacity divides by used plus available bytes

The Capacity bar divides kept, selected reclaim and free bytes by the Scan
Volume's `usedBytes + availBytes`. Filesystem reserved space may make this sum
different from `sizeBytes`; the three bar segments still fill the bar together.
Selected bytes remain the raw sum shown in the stat, but bar reclaim is clamped
to `usedBytes`, so kept never becomes negative and **Free after plan** cannot
claim more reclaim than the Volume reports as used. A zero denominator gives
zero shares.

## 2026-10-07 — D99: the snapper presence probe is global and read-only

`src-tauri/src/adapters/snapper.rs` checks `/etc/snapper/configs` after a
completed Scan. It accepts a real directory with any readable entry as
configured; it does not parse configs, follow a directory symlink or run
`snapper`. Errors and empty directories return false. This is a machine-wide
presence signal, not proof that snapper has a config for the scanned Volume.
Overview combines it with `fsType === 'btrfs'` to show a cautious warning.

## 2026-10-07 — D100: Capacity widths use a CSSOM custom property

The Capacity bar's CSS reads `--share` for each segment width. Overview sets
that property through `style.setProperty()` in `useLayoutEffect` when shares
change. This gives the segments live widths without a JSX `style=` prop or an
injected stylesheet, and is compatible with production `style-src 'self'`.

## 2026-10-07 — D101: core supplies each Scan Item's display command

`ScanItem.command` is made by `CleanMethod::display()` in `leteo-core` when
the Scan builds an Item. The UI renders that string verbatim. It does not
reconstruct or re-quote a deletion line from the structured method, so the
command the user sees keeps core's quoting and escaping rules.

## 2026-10-07 — D102: a card previews its largest Item's command

Items arrive largest first. An Overview card shows the first Item's command
line, then `and N more` when N other distinct command lines occur in the same
Category. The count is of distinct commands, not of remaining Items, so the
preview stays short while making clear that the card can represent more than
one action. The Category screen is where the individual Items belong.

## 2026-10-07 — D103: Docker is one Probe detector whose probe output becomes Items (amends D75)

The first Probe detector, `docker`, reads `docker system df` into up to five
Containers Items (build cache, dangling images, unused images, stopped
containers, volumes), each with its own `docker … prune` command, and claims
`/var/lib/docker`. The parser is a pure adapter (`adapters/docker.rs`); the
Items, their safety and the failure classification are decided in
`detectors/docker.rs`. The engine only runs the probe and routes its outcome.

**The probe contract: `read(ProbeRun, walked) -> Findings`.** Amends D75.
`Signature::Probe`'s `parse: fn(&str) -> Vec<ProbeReading>` is replaced by
`read: fn(ProbeRun<'_>, Vec<(Item, bool)>) -> Findings`. The engine hands core
what happened (`Printed` with stdout, `Exited` with stderr and the engine's
message, `NotInstalled` for a program that does not exist, or `Failed`) plus
the Items the walk claimed for this detector, and sets the detector's findings
to what `read` returns, nothing else. A probe's output may now become Items
with clean methods of their own; readings stay, for totals-only probes, and
D75's rules for them still hold. A probe whose program is missing finds
nothing rather than setting an error, so a machine without Docker shows an
empty Category. A cancel still cancels the Scan.

Rejected: **keeping `parse` on stdout alone**, which cannot see the stderr that
tells a root-only socket from a daemon that is down, so the permission-denied
path could never fire in production. **Classifying the failure in the engine**,
which puts a Docker rule in `src-tauri` and breaks the hexagon.

**One detector holds the claim, not two.** `Signature::Probe` gains
`claims: Option<&'static str>`, so `docker` both probes and claims
`/var/lib/docker` by known path. A claiming Probe has specificity 3, as
`KnownPath` does; one that claims nothing still never matches. `known_roots`
gives the claim as an exact root, so a rescan finds it. The result is one
Containers `CategoryResult`, and the data root cannot be counted twice. Its
clean method is always the root prune, never `remove_tree`: removing
`/var/lib/docker` under a running daemon would corrupt it.

Rejected: **two registry entries**, a `docker` Probe and a `docker-data`
KnownPath sharing `Category::Containers`, which gives two Categories for one
tool and leaves the walk Item and the probe Items counting the same bytes in
different results.

**The walk Item is dropped on success.** When `system df` parses, its Items
replace the walk's Item at `/var/lib/docker`: they already account for what is
in it, and the walk Item, usually unreadable and so incomplete (D74), would
count the same bytes again.

Rejected: **keeping the walk Item beside the probe Items**, which double-counts
the daemon's data in `totalBytes` and offers a root prune next to the user-level
ones.

**Dangling images are sized 0.** `system df` has one Images row, and its
Reclaimable covers every unused image, dangling ones included. No dangling-only
figure exists in that output. Dangling images is listed, with its command, at
0 bytes and `sizeComplete: false`, with a note that its space is counted in
Unused images. It is listed only when the Images row is reclaimable.

Rejected: **giving both Items the Images figure**, which counts it twice.
**A second probe, `docker images -f dangling=true`**, which sums each image's
shared layers and overstates the size, and adds a second command per Scan.

**Unused images are amber (`YourCall`).** They are pulled again when next
needed, so they are gone offline, and `image prune -a` removes every image no
container uses, not only cache. Build cache and dangling images are emerald
(`Regenerates`); stopped containers and volumes are amber, because they hold
data. No Docker Item is ever pre-selected: their staleness is `Unknown` and
they are never orphaned.

Rejected: **emerald for every image, as the canvas draws it**, which would let
a later staleness rule pre-select a prune that needs the network to undo.

**A group-accessible socket stays user-level; a root-only socket is the Gate.**
When `docker` runs as the user, the socket is open to the `docker` group, and
membership in that group is already root-equivalent. Running the prunes as root
would add nothing, so they are user-level `ToolCommand`s. When the socket is
root-only, the probe's stderr says so (both the Docker ≤27 and the 28+ wording
are matched), and the Category gets one gated Item at `/var/lib/docker`:
`Privileged { DockerPrune { all: true } }`, the `docker-prune{all}` op D12
allows, `YourCall`, sized as the walk measured the data root. It is marked by
a typed `CategoryResult.denied: Some(PermissionDenied)`, separate from `error`,
which stays `None`: the Scan and the Category both complete. Only those socket
wordings map to the denial. A daemon that is down, a context error or a remote
`DOCKER_HOST` stays an `error` and never offers a root prune.

Rejected: **running every prune through polkit**, which adds a password prompt
for what the user can already do. **Overloading `error` with a permission
string**, which makes a state the user can act on look like a failed Scan, and
gives the UI nothing typed to read. **A wide classifier on any "permission
denied"**, which would offer a root prune of the wrong daemon.

**Sizes use decimal units.** Docker prints sizes through go-units `HumanSize`:
`B`, `kB`, `MB`, `GB`, `TB` and `PB`, each ×1000, matched case-sensitively, with
an optional ` (NN%)` on Reclaimable. The mantissa is parsed in integers and
truncated, and any overflow or malformed value is a parse error, which becomes
the Category's `error`.

Rejected: **binary units (×1024)**, which overstate every size by up to 12.6%.
**Parsing through `f64`**, which rounds a value such as `1.234GB` off by bytes.

**A Probe detector's Items are not subtracted from `unclaimedBytes`.** Extends
D79's rule for readings to every Item of a Probe detector: they measure space
the walk may never have counted, such as Docker's btrfs subvolumes, which are on
another device (D77). A walk detector's Items are still subtracted. The rule is
per detector, not per Item, so the gated Item, whose size the walk did measure,
is not subtracted either: what the walk read under `/var/lib/docker`, usually
little because the directory is root-only, stays in `unclaimedBytes`. That
over-report is accepted over a rule that asks each Item where its size came
from.

Rejected: **subtracting them**, which would lower `unclaimedBytes` by space that
was never in it, saturating it at 0 on a host with a large daemon.

**`volume prune` and `builder prune` can free less than shown.** Since Engine 23
`docker volume prune -f` removes only anonymous volumes, while Reclaimable counts
every unused one; `docker builder prune -f` without `--all` keeps some
reclaimable cache. The Volumes Item's note says so, and the Reconciliation will
show the gap between what was shown and what was freed. The commands stay as the
ticket wrote them.

Rejected: **adding `-a` to `volume prune` or `--all` to `builder prune`**, which
widens a deletion the user agreed to in a narrower form. **Shrinking the shown
size by a guess**, which no command output supports.

**The user-level prunes are not yet in `USER_PROGRAMS`.** The five
`docker … prune` rows are a deletion code path, which AGENTS.md §6 gates, so
they are deliberately not added. Until the user approves them, the five Items
are listed with their exact commands, and `Plan::from_selection` refuses them
with `UnlistedProgram`. The gated Item needs no row: `DockerPrune` is already
in D12's op set.

Rejected: **adding the rows with the detector**, which writes a deletion path
without the approval the Gate requires.

## 2026-10-07 — D104: a Docker data root the probe could not account for is kept as a reading

`docker` claims `/var/lib/docker` (D103), and a claimed directory is never listed
as denied (D74). On success the probe's Items replace the walk's Item there, and
a root-only socket turns it into the gated prune. In every other case — output
that does not parse, any other non-zero exit (daemon down, a config-file
permission error), any other failure, and `docker` not installed — `read` used
to drop the walk's Item, so the data root was neither an Item nor a denied path.
A tree left behind after `pacman -R docker`, often tens of GB, vanished from the
report.

In those four cases `read` now returns the walk's Item at the data root as one
`ProbeReading`, sized as the walk measured it and labelled
`Docker data root, /var/lib/docker`, with ` (could not be read in full)`
appended when its size is incomplete. A root-only leftover is measured at 0
bytes, so the label is then the only sign that it exists. The reading counts in
the Category's `totalBytes`. `items` stays empty, `denied` stays `None`, and
`error` is unchanged: `None` when `docker` is not installed, the probe's message
otherwise. With no walked Item there is no reading. Success and the socket
denial are unchanged.

A reading has no clean method, so nothing is plannable. `DockerPrune` is not
offered: with no daemon there is nothing to prune, and removing a leftover tree
as root would be a new deletion path, which AGENTS.md §6 gates.

The reading's bytes are not subtracted from `unclaimedBytes` (D79), so what the
walk counted under the data root is reported twice, the same accepted double
count as the gated Item in D103.

Rejected: **returning the path to the engine's `denied` list**, which breaks
D74's rule that a claimed directory is never denied, and needs a `Findings`
field to carry the uid and mode only the engine knows. **The Category's
`denied`**, which is documented as the probe's reason for not looking, and
whose `error` must stay `None`; a daemon that is down is an error, not a denial.
**Keeping the walked Item**, which carries the root prune as its clean method
and would offer it for a daemon that is not there.

## 2026-10-07 — D105: a Probe that claims a path runs only on the Volume holding it (amends D75, D103)

D75 ran every Probe on every Scan and rescan. With `docker` claiming
`/var/lib/docker` (D103), a Scan of `/home` on its own filesystem listed five
Containers Items at `/var/lib/docker` and added their bytes to its
`totalBytes`, though those bytes are on `/`. Nothing tied the probe's findings
to the Volume being scanned.

A Probe whose `claims` is `Some` now runs only when the walk claimed that path
for it. The walk already binds the claim to the Volume: it is `-xdev`, it skips
the machine's other mount targets, and a rescan keeps a root only if it is under
a walked root on its device. So "the walk produced an Item for this detector"
means "its path is on this Volume". Otherwise the probe is not spawned, and the
Category is empty: no Items, no readings, no `error`, no `denied`. The rule is
`leteo_core::detectors::scan::probe_runs`; the engine only calls it. A Probe
that claims nothing still runs on every Scan, as D75 says.

Docker's Items, its gated prune and D104's leftover reading now appear only on
the Volume holding `/var/lib/docker`, so Reconciliation per Volume can
attribute their bytes. A custom `data-root` or rootless Docker now shows no
Docker Items at all, rather than Items at the wrong path; supporting them stays
out of scope (spec OQ5). Docker's `read` is unchanged and still handles an empty
`walked` as before, as a unit-level contract.

Rejected: **filtering in Docker's `read`**, which still spawns the probe on
every Volume and keeps a 10 s timeout risk there. **A prefix check of the claim
against the Scan's roots in the engine**, which is business logic in
`src-tauri`, and ignores the skip set and btrfs subvolumes, where a path under
a root can still be on another filesystem.

## 2026-10-07 — D106: the five user-level Docker prunes are allowlist rows (amends D103)

D103 held the five `docker … prune` commands out of `USER_PROGRAMS`, so
`Plan::from_selection` refused every user-level Docker Item with
`UnlistedProgram`. On the common setup, a user in the `docker` group, the
Containers Category was display-only. Adding them is a deletion code path,
which AGENTS.md §6 gates. On 2026-10-07 the user approved it as their answer to
spec OQ1, in the rework direction that addressed the critic's findings.

`USER_PROGRAMS` now has exactly five `docker` rows, one per Item:
`builder prune -f`, `image prune -f`, `image prune -a -f`, `container prune -f`
and `volume prune -f`. D103's line that the five Items are refused with
`UnlistedProgram` no longer holds; the gated `DockerPrune` is unchanged.

**Each row is `Tail::Empty`.** The argv must be exactly the row, in that order,
with nothing after it. A prune's reach is set by its flags: `-a` on `volume
prune` adds named volumes, `--all` on `builder prune` adds all cache, and
`--filter` changes what any prune selects. With an empty tail none of them can
be appended, and `system prune`, which spans every kind, matches no row. A
reordered argv (`volume prune -a -f`), a missing `-f` or a program at any path
other than `docker` or `/usr/bin/docker` is `UnlistedProgram`. The prunes name
no tree, so the remove-path rule has nothing to check, as for
`gio trash --empty`.

**The prunes run bare `docker`; the probe runs `/usr/bin/docker`.** The
detector's argvs keep the ticket's commands, so the Run resolves `docker`
through `PATH` while the Scan's probe pinned `/usr/bin/docker`. A different
`docker` earlier in `PATH` could run the prune. This is the critic's Minor 7,
accepted with `gio trash --empty` as the precedent: the allowlist takes the
bare name or `/usr/bin/<name>` and nothing else, and the Run pinning its
environment is OPEN_QUESTIONS §7's concern, not a per-row one.

Rejected: **one `docker` row with a `Tail::Flags` tail**, which lets an allowed
flag such as `-a` or `--all` widen a prune past what the user was shown.
**Switching the detector's argvs to `/usr/bin/docker`**, which departs from the
commands the ticket wrote and the canvas shows.

## 2026-10-07 — D107: the Docker probe and prunes pin `/usr/bin/docker --host unix:///var/run/docker.sock` (amends D103, D106)

D106 made the five user-level prunes plannable, but they ran bare `docker`, and
the probe ran `/usr/bin/docker` with no endpoint. Both inherit the user's
environment, so `DOCKER_HOST`, `DOCKER_CONTEXT` and `currentContext` in
`~/.docker/config.json` choose the daemon. With a remote context active, the
probe measured that daemon, `read` listed its numbers as Items at the local
`/var/lib/docker`, and a Run of `docker volume prune -f` would have pruned the
remote daemon. The user saw the exact command, but not its target, and
Reconciliation would have found nothing freed locally.

The probe and every prune now name both the binary and the daemon in the argv.
The probe is:

    /usr/bin/docker --host unix:///var/run/docker.sock system df --format {{.Type}}\t{{.TotalCount}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}

with real tabs and no shell. The five prunes, and the only five `docker` rows
`USER_PROGRAMS` lists, are exactly:

- `/usr/bin/docker --host unix:///var/run/docker.sock builder prune -f`
- `/usr/bin/docker --host unix:///var/run/docker.sock image prune -f`
- `/usr/bin/docker --host unix:///var/run/docker.sock image prune -a -f`
- `/usr/bin/docker --host unix:///var/run/docker.sock container prune -f`
- `/usr/bin/docker --host unix:///var/run/docker.sock volume prune -f`

Each row is still `Tail::Empty`, and the program matcher still takes `docker`
or `/usr/bin/docker`. D106's unpinned rows are gone. Any other spelling is
`UnlistedProgram`: the endpoint as `-H` or as one word `--host=…`, another
endpoint (`tcp://…`, `ssh://…`), `--context`, `--host` after the subcommand, a
second `--host`, and a pinned prune with `-a`, `--all` or `--filter` added.
These rows change a code path that deletes files, which AGENTS.md §6 gates. The
user approved exactly these five rows and the probe argv at the gate review of
this rework's ticket list, which also makes D106's approval explicit.

That socket is the rootful daemon, whose data root is `/var/lib/docker`, the
path the Items are listed at and the one D105 checks against the Volume. The
docker CLI resolves its endpoint with `--host` first: a `--host` selects the
default context, ahead of `DOCKER_HOST`, `DOCKER_CONTEXT` and `currentContext`.
So the user-level path no longer follows a remote or non-default endpoint, in
the Scan or in a Run. If the environment makes the pinned command fail instead,
the probe's failure is the Category's error (D104), never a prune of another
daemon. The privileged `DockerPrune` was already safe: `leteo-helper` clears
its environment, so it always reaches the root socket. The socket-permission
stderr names the same socket with `--host`, so `classify_failure` is unchanged.

Rootless Docker (`$XDG_RUNTIME_DIR/docker.sock`, `~/.local/share/docker`)
stays out of scope, as in spec OQ5. Pinning the rootful socket means a
rootless daemon selected by `DOCKER_HOST` or a context is no longer measured
and labelled as `/var/lib/docker`; its data is never shown.

Still unchecked, like spec OQ6: how the real CLI behaves with `--host` while
`DOCKER_CONTEXT` is set, and while `DOCKER_TLS_VERIFY` (or `DOCKER_CERT_PATH`)
is set for a unix socket. Both need a manual check on a machine with Docker.
The Run's environment as a whole stays with OPEN_QUESTIONS §7.

This reverses D106's rejection of **switching the detector's argvs to
`/usr/bin/docker`**: the Run must resolve the same binary the Scan probed, and a
bare `docker` resolved through `PATH` could run a different one. It also closes
D106's note that the prunes run bare `docker` while the probe runs
`/usr/bin/docker`. The rendered rows now depart from the canvas, which writes
bare `docker … prune`.

Rejected: **having the host context detect a non-default endpoint and `read`
emit no plannable Items**, which still leaves the Run's environment free to
differ from the Scan's, and hides the target from the shown command. **Clearing
the environment in `process::run`**, which is OPEN_QUESTIONS §7's decision for
every tool command, not Docker's alone. **`-H` instead of `--host`**, which is
the same flag but harder to read in a shown command.

## 2026-10-07 — D108: a symlinked Docker data root is not followed; a root-only leftover keeps its own blocks (amends D104, D105)

**A symlinked `/var/lib/docker` shows nothing.** Moving Docker to another disk
by making `/var/lib/docker` a symlink to it is common. The walk never follows a
symlink (AGENTS.md §2), so it never claims the link, and on the target's Volume
the target is an ordinary directory that `docker` does not claim. With no walked
Item, D105 keeps the probe from running on any Volume, so the Containers Category
is empty everywhere: no Items, no readings, no `error`, no `denied`. This is the
same outcome as a custom `data-root` in D105, and is accepted for the same
reason: supporting either stays out of scope (spec OQ5, OPEN_QUESTIONS §8). The
target, typically root-only `0710`, can still show as a denied path on its own
Volume. `a_symlinked_data_root_is_not_claimed_so_the_probe_does_not_run` in
`detectors/docker.rs` pins it.

**D104's "measured at 0 bytes" is imprecise.** A root-only leftover is measured
at the directory's own blocks only, because the walk cannot enter it: 4096
bytes on ext4, 0 only where a directory reports no blocks, such as btrfs. The
lower-bound label is unchanged and still the only sign that the size is
incomplete. The `leftover` doc comment says the same.

Rejected: **following the `/var/lib/docker` link alone**, which breaks the
§2 invariant that a Scan never follows symlinks, and could leave the Volume.

## 2026-10-07 — D109: `node_modules` is claimed by `DirNamed`, only where a project lives (S1, S2)

D109 to D113 record the decisions of the Node.js detectors: `node-modules`, `npm`,
`pnpm`, `yarn` and `bun`. Their code comments cite them as S1 to S7: D109 is S1 and
S2, D110 is S3, D111 is S4, D112 is S5 and S6, and D113 is S7.

One `node-modules` detector claims each project's `node_modules` as one Item, a
`BuildArtifacts` Item that `Regenerates`, removed as one tree. The walk does not
enter a claimed directory, so a `node_modules` nested inside it, such as pnpm's
`.pnpm/*/node_modules`, is part of that Item and never one of its own.

It is built on a new `Signature::DirNamed { dir_name, accept }`, specificity 2: a
directory with that exact name for which `accept` holds, whatever sits beside it.
`MarkerBeside` could not do this, as it claims a directory only when its marker
is there, so it never offers an orphan. With `DirNamed`, a `node_modules` with no
`package.json` beside it is claimed too, and the detector's `orphaned` says so. A
`package.json` that is a directory or a symlink does not count. `DirNamed` gives
no rescan roots, as `MarkerBeside` gives none. At specificity 2 it beats
`CacheDirTag`, so a `node_modules` holding a valid `CACHEDIR.TAG` is a
`node-modules` Item.

**The scope guard.** An orphaned or stale emerald Item starts ticked (D16), and
installed software keeps `node_modules` too: `/usr/lib/node_modules`, a version
manager's `~/.nvm/versions/node/*/lib/node_modules`, `~/.local/lib/node_modules`,
an editor extension's under `~/.vscode/extensions`, npx's `~/.npm/_npx`, and an
app bundle's under `/opt/<app>`. Nothing reinstalls those. `accept` is
`in_a_project`, which:

- never claims a `node_modules` whose parent is named `lib`, where global
  installs live, not even inside a repository;
- otherwise claims one inside a repository (`repo_root`), under an agent
  checkout, or under home but not under a dot-directory of home (the first
  component below home starts with `.`).

Everything else is left alone, such as `/srv/www/app` or `/tmp/x` outside a
repository, or a `node_modules` in `~/.config/<x>` that is not a repository. A
missed Item costs space; a wrong one breaks installed software.

Rejected: **`MarkerBeside` with `package.json`**, which never reports an orphan.
**Any `node_modules` beside a `package.json`**, which would tick an editor
extension or an app bundle for deletion. **A second detector for orphans**, a
second rule over the same directory name, with a tie to break.

## 2026-10-07 — D110: `FirstMtime` reads a list of files in the directory, then a list beside it (S3)

A new `StalenessSignal::FirstMtime { in_dir, in_parent }` gives the mtime of the
first file in `in_dir` that the directory has one for, else of the first file in
`in_parent` that the parent has one for. A hit is `Staleness::EvidenceMtime`,
naming the file it found; a miss is `Unknown`, so the Item is not pre-selected.

`node-modules` uses it with `in_dir` holding `.package-lock.json`, which npm
rewrites inside `node_modules` on each install, and `in_parent` holding the
lockfiles a project keeps beside it, in this order: `package-lock.json`,
`npm-shrinkwrap.json`, `pnpm-lock.yaml`, `yarn.lock`, `bun.lock`, `bun.lockb`.
Every one of them is in `files_of_interest`, so the walker records their mtimes.

Rejected: **`EvidenceMtime`**, which looks for one name in both places, while
the file in the directory and the files beside it have different names.
**Changing `EvidenceMtime` to take a list**, which would touch every detector
that uses it for a rule only one detector needs.

## 2026-10-07 — D111: a tool's own path is host data, matched by `ToolPath`; the core still runs nothing (S4)

pnpm and yarn can say where their store or cache is (`pnpm store path`,
`yarn cache dir`), and a config can move it from the default. The core cannot
run them (AGENTS §2), so `HostContext` gains `tool_paths`, a map from a key to a
path the host resolved, with the lookup `tool_path(key)`. The keys are the
constants `PNPM_STORE` (`"pnpm-store"`) and `YARN_CACHE` (`"yarn-cache"`). Like
`commands` (D39), it is plain data the engine fills; the core only reads it.

A new `Signature::ToolPath { key, default }`, specificity 3 like `KnownPath`,
matches the host's path when the host supplied a usable one, else `default`.
Only one of the two is ever matched. Matching both would claim the default
first, and the walk would never reach a resolved path inside it, such as
`~/.local/share/pnpm/store/v10`. A host path is usable when it is absolute,
valid UTF-8, has no `..` component and is neither `/`, home nor an ancestor of
home. Otherwise the default is used, silently. `known_roots` takes the
`HostContext` too, so a rescan starts from the path the full Scan matched.

What a tool reports is its versioned store, such as `store/v10` or
`yarn/v6`, while its clean flag names the directory that holds it. `store_root`
gives the parent when the last component is `v` followed by one or more ASCII
digits, else the path itself. The Item's path stays the directory it measures;
only the argv uses the root (D112).

**No probe is written yet.** Nothing in `src-tauri` runs `pnpm store path` or
`yarn cache dir`, so `tool_paths` is empty in production and both detectors
claim their defaults, `~/.local/share/pnpm/store` and `~/.cache/yarn`. The probes
are recorded in [OPEN_QUESTIONS.md §7](OPEN_QUESTIONS.md).

Rejected: **a `Signature::Probe` detector**, which yields size readings, never a
directory to claim (D75). **Two `KnownPath`s**, one for the default and one for
a common override, which claim a tree the tool may not be using. **Reading the
tools' config files in the core**, which is I/O.

## 2026-10-07 — D112: npm, pnpm and yarn clean the tree shown; bun cannot be pinned (S5, S6; amends D64, D67)

Each Node.js cache is a `PackageCaches` Item that `Regenerates`. When the host
has the tool (D39), the Item is cleaned by the tool's own command, with the tree
**pinned in the argv**, so what is shown is what is cleaned (AGENTS §2):

| Item | Argv |
|---|---|
| `~/.npm/_cacache` | `npm cache clean --force --cache ~/.npm` |
| the pnpm store | `pnpm store prune --store-dir <store root>` |
| the yarn cache | `yarn cache clean --cache-folder <cache root>` |
| `~/.bun/install/cache` | `bun pm cache rm` |

npm keeps `_cacache` inside the directory `--cache` names, so its argv names the
Item's parent. Without the tool, each Item is `RemoveTree` of the path shown.
The pnpm Item's note says the command removes only packages no project
references; what it frees is reported by the Reconciliation.

D67's argument applies to each of them. npm reads `cache` from `~/.npmrc` and
`NPM_CONFIG_CACHE`; pnpm reads `store-dir` from its rc and `.npmrc`; yarn v1
reads `cache-folder` from `.yarnrc` and `YARN_CACHE_FOLDER`. A bare clean command
could remove a tree nobody was shown. The flag wins over all of them.

`USER_PROGRAMS` gains four rows, D59's rule being that a detector adding a tool
command adds its row in the same change:

- **`npm cache clean --force`** followed by exactly one `--cache`;
- **`pnpm store prune`** followed by exactly one `--store-dir`;
- **`yarn cache clean`** followed by exactly one `--cache-folder`;
- **`bun pm cache rm`**, exactly, and nothing more.

The pinning flag is required, as D67 made `--cache-dir` for uv, so a bare npm,
pnpm or yarn clean command is `UnlistedProgram`, and so is any other flag
(`--global`, `--userconfig`, `--config`, `--dir`). `removed_trees` reads the
pinned value, so D61's path check and D69's overlap check apply to it: a pin
that is home, `/` or relative is `UnsafeRemovePath`, and an npm Item planned
beside a `RemoveTree` of `~/.npm/_cacache` is `OverlappingRemoval`.
That amends D64, which dropped the `npm cache clean` row because no detector
produced it.

**bun stays bare.** No known `bun pm cache rm` flag names the cache dir, and
`BUN_INSTALL_CACHE_DIR` or `install.cache.dir` in `bunfig.toml` can move what it
removes. That is the gap D67 left open for cargo. Like `gio trash --empty`, it
names no tree, so it is checked for duplicates only (D69). The Run has to start
it from a fixed working directory with that variable removed
([OPEN_QUESTIONS.md §7](OPEN_QUESTIONS.md)).

Rejected: **the bare commands the ticket and the mock show**, which clean
whatever the user's config says. **Adding the pin when it is missing**, for
D61's reason. **Always `RemoveTree` for bun**, which is pinned but not bun's own
command; it stays the fallback when bun is absent.

## 2026-10-07 — D113: an Item carries the checkout it sits in, as `project` (S7)

The design groups Items by owner, with badges for Repo, Worktree, Agent checkout
and Orphan. The `ProjectContext` that knows the checkout is gone once a `Claim`
becomes an Item, so `Item` gains `project: Option<ProjectGroup>`, set by
`Claim::item` for every detector from the candidate's project:

- `agent-checkout`, with its `repoRoot` when inside a repository, if the
  directory is under an agent checkout root;
- else `worktree`, with `repoRoot` and `worktreeOf`, in a linked worktree;
- else `repo`, with `repoRoot`, in a main repository;
- else `null`.

That order is `ProjectGroup::of`. Orphan is not a group: it is `orphaned`. The
`~/.cache` remainder's Items have no project. In the IPC JSON it is `"project"`,
a tagged object such as
`{"kind":"worktree","repoRoot":"/p/wt","worktreeOf":"/p/main"}`, and
`src/lib/scan.ts` mirrors it. Grouping is this key; no function groups Items and
no component reads it yet. It is not part of the Plan fingerprint or of Step
merging, which depend only on what a Step runs.

Rejected: **grouping by `repo_root` alone**, which cannot tell a worktree or an
agent checkout from a main repository. **Putting the whole `ProjectContext` on
the Item**, which would send the worktree's prunable flag and commit times over
IPC for no reader.

## 2026-10-07 — D114: the node_modules guard refuses one nested in another node_modules, and a repo spanning a home dot-directory does not override it (amends D109)

D109's `in_a_project` refused a `node_modules` only when its parent was named
`lib`, then claimed it whenever it had a `repo_root`. The walk enters a refused
`node_modules`, and every directory below a `.git` gets that repository's
`repo_root`. nvm is installed as a git clone into `~/.nvm`, so
`~/.nvm/versions/node/*/lib/node_modules/npm/node_modules`, npm's own bundled
dependencies, became an emerald, regenerating, non-orphan Item, and so did every
global CLI's. Such a package often ships an `npm-shrinkwrap.json` or `yarn.lock`
whose tarball mtime is 1985, so the Item was stale and pre-selected (D16).
Nothing reinstalls it, and removing it breaks `npm`. The same override let a
dotfiles repo at `$HOME` claim `~/.vscode/extensions/<ext>/node_modules` and
`~/.npm/_npx/<hash>/node_modules`, and a `~/.config` repo claim
`~/.config/coc/extensions/node_modules`. A user npm prefix such as
`~/npm-global/lib/node_modules/<pkg>/node_modules` was claimed with no repository
at all.

`in_a_project` now:

- never claims a `node_modules` with an ancestor named `node_modules`. A
  project's outer `node_modules` is claimed first and never walked into, so this
  only drops the ones below a `node_modules` the guard already refused: a global
  or installed package's own dependencies. It costs no project Item;
- never claims one whose parent is named `lib`, as before;
- under a dot-directory of home `D` (the first component below home starts with
  `.`), claims one only under an agent checkout or in a repository rooted
  strictly below `D`. A repository at home, above home or at `D` itself does not
  count, so `~/.config/nvim` as a repository still has its `node_modules`
  claimed, and a `~/.config` dotfiles repository does not open up the rest of
  `~/.config`;
- elsewhere under home, claims one; outside home, claims one only in a
  repository or under an agent checkout, as before.

Rejected: **keeping `repo_root.is_some()` as an unconditional override**. A
repository says the directory is under version control, not that the
`node_modules` is a project's: nvm, dotfiles at home and `~/.config` repositories
are all common, and each turned installed software into a ticked emerald Item.

## 2026-10-07 — D115: the node_modules guard refuses Electron apps and plugin-manager clones, and claims a monorepo's `lib` package (amends D109, D113, D114)

D114 still let three shapes through, or kept one out:

- **An Electron app's code.** `~/Downloads/VSCode-linux-x64/resources/app/node_modules`,
  an `~/Applications/<App>/resources/app` or an extracted AppImage's
  `squashfs-root/resources/app` reached the "under home, not a dot-directory"
  arm. `resources/app/package.json` sits beside each, so it was a non-orphan,
  emerald `Regenerates` Item. Nothing reinstalls it, and removing it breaks the
  app. `in_a_project` now never claims a `node_modules` whose parent is `app` or
  `app.asar.unpacked` inside a directory named `resources`, not even in a
  repository.
- **A plugin manager's clone under a dot-directory.** lazy.nvim's
  `~/.local/share/nvim/lazy/<plugin>`, vim-plug's `plugged/<plugin>`, Vundle's
  and pathogen's `bundle/<plugin>`, and a native package's
  `pack/<name>/{start,opt}/<plugin>` are repositories rooted strictly below their
  dot-directory, so D114 claimed their `node_modules`, pre-selected once stale.
  The dependencies come back only through the plugin's build hook
  (`:Lazy build`, `mkdp#util#install()`), not through an install the user would
  think to run. Such a repository no longer counts under a dot-directory. A
  user's own `~/.config/nvim` repository still does.
- **A monorepo package named `lib`.** D109 refused every `node_modules` whose
  parent is named `lib`, so `~/code/mono/packages/lib/node_modules` was never
  claimed. Now that D114's ancestor rule drops a global package's own
  dependencies, the `lib` rule only has to keep out a global prefix such as
  `/usr/lib` or `~/.nvm/versions/node/*/lib`. A `lib/node_modules` is claimed
  when a `package.json` regular file sits in `lib` and it is in a repository or
  under an agent checkout. A global prefix has no `package.json`.

`ProjectGroup::of` (D113) groups a worktree as a `repo` when its `worktreeOf`
is not valid UTF-8 or holds a control or bidi formatting character. That path
comes from the worktree's `.git` file, not from the walk, so `classify` never
checked it: a non-UTF-8 one made the whole Scan's IPC payload fail to
serialise, and an unsafe one would reach the owner badge raw.

Rejected: **requiring install evidence**, a lockfile beside the `node_modules`
or `.package-lock.json` inside it, before an Item `Regenerates`. Many projects
keep no lockfile, and a missing one already makes staleness `Unknown`, so the
Item is not pre-selected; the label would change for them too.
**A `recurrence_tip` for plugin clones**, which is per detector, not per Item,
and would leave the Item ticked.

## 2026-10-07 — D116: pin files are read through a core-owned `PIN_FILES`, not a detector's files of interest (amends D15)

D15 named the formats but not how the Scan collects them. Its milestone, and the
`files_of_interest` field doc, said the pin index is fed through the files of
interest. That list records only mtimes (`DirEvidence::mtimes`). A parser needs
the text, so the pin files must be among the files the Scan reads.

`leteo_core::adapters::pins::PIN_FILES` holds exactly eight names:
`.tool-versions`, `mise.toml`, `.mise.toml`, `.nvmrc`, `.python-version`,
`rust-toolchain.toml`, `rust-toolchain` and `.sdkmanrc`. A full Scan unions them
into `files_to_read` (`Wanted::for_scan`), so they go through the existing
reader: `lstat`-checked, regular files only, never through a symlink, at most
`MAX_READ_BYTES`, on the Scan's device. There is no new read path. Core's
`pins_of(&DirEvidence)` turns one directory's evidence into its pins. The engine
calls it in `visit_dir` for every directory the walk offers, claimed or not, and
the coordinator folds the result into the Scan's `PinIndex` under that
directory's path. A pin file below a claimed Item is never offered, so it is
never indexed. No detector declares a pin name, and the registry is unchanged.
The test-only walk in `detectors/fixture.rs` reads the same union, so a core
test builds the index the engine builds.

Rejected: **adding the names to a detector's `files_of_interest`**, which
records mtimes, not contents. **Declaring them in `rustup::DETECTOR`'s
`files_to_read`**, which hangs Node, Python and Java pins on a Rust detector and
ties the index to whichever registry a run uses. **A second read pass per
directory**, which is a new filesystem read path beside the bounded one.

## 2026-10-07 — D117: the `PinIndex` JSON shape, and versions stored as written

`ScanReport.pins` serialises as:

    {"pinned": {"<tool>": {"<version>": ["<project>", …]}},
     "unknown": {"<tool>": ["<project>", …]},
     "unknownAnyTool": ["<project>", …]}

Every map key is a string. The maps and sets are `BTreeMap` and `BTreeSet`, so
the order is sorted and the JSON is deterministic. A project is the path of the
directory holding the pin file, as a string. A path that is not UTF-8, or that
holds an unsafe display character, is stored in its lossy form with each unsafe
character replaced by U+FFFD. Its pins still count: the path is only shown, and
nothing acts on it. The fields are private, so `insert` is the only way in, and
every tool name in the index is canonical (D119). `src/lib/scan.ts` mirrors the
shape as `PinIndex`.

Versions are stored **as written**, trimmed and never normalised. `v20.11.0` and
`20.11.0` are two versions, and `lts/*`, `stable` and `system` stay as they are.
Matching a version to an installed toolchain is the flag's job (D122).

Rejected: **a map keyed by `(tool, version)`**, which `serde_json` refuses at
runtime, failing the whole `start_scan` reply. **`PathBuf` project paths**,
which fail serialisation on one non-UTF-8 directory name. **Dropping a project
whose path is unsafe to show**, which lets its pins vanish and a pinned toolchain
look unused. **Normalising versions** (stripping `v`, widening `20`), which
guesses which installed toolchain a pin names without knowing what is installed.

## 2026-10-07 — D118: an unknown pin suppresses "unpinned", for its tool or for every tool

A pin the Scan could not read whole is an **unknown pin**, never a guessed
version and never nothing. `Pin::Unknown { tool: Some(t) }` is scoped to its
tool; `Pin::Unknown { tool: None }` is an any-tool unknown, for a pin whose tool
could not be told. The parsers never return an error: whatever is outside their
grammar is an unknown at the narrowest scope they can honestly name.

`pins_of` also gives an unknown, rather than parsing, for a pin-file name that is:

- a symlink or another non-regular entry, which a Scan never follows;
- a regular file the walker could not read, so it has no contents;
- contents of `MAX_READ_BYTES` or more, which may have been cut short.

The single-tool formats name their tool (`.nvmrc` → `node`, `.python-version` →
`python`, `rust-toolchain(.toml)` → `rust`). The multi-tool formats
(`.tool-versions`, `mise.toml`, `.mise.toml`, `.sdkmanrc`) give an any-tool
unknown. A directory with a pin file's name gives nothing.

`PinIndex::status(tool, version)` answers in this order: `Pinned` with the
projects when one pins the pair; otherwise `Unknown` when `unknown[tool]` or
`unknownAnyTool` is not empty; otherwise `Unpinned`. An unknown never hides a
known pin. It only stops a tool from reading as unpinned.

The blast radius (spec Q3) is accepted. One any-tool unknown anywhere on the
Volume, such as a single `.tool-versions` symlinked from a dotfiles repository,
makes every unpinned (tool, version) `Unknown`, so the flag shows for none. That
costs a hint. The other way costs a toolchain shown as unused while a project
pins it. Toolchain Items stay amber and are never pre-selected either way (D15,
D91). Reconsider only with the user's input.

Rejected: **skipping an unreadable pin file**, which lets a pin the Scan could
not see make a toolchain look unused. **Following a symlinked pin file**, which
breaks AGENTS.md §2 and can read off the Volume. **Parsing the first
`MAX_READ_BYTES` of a longer file**, which can stop mid-line and miss every pin
after the cut. **Scoping an any-tool unknown to its own project**, which
changes nothing: the flag is about a toolchain, and that project may pin any.

## 2026-10-07 — D119: tool names are canonicalised; `nodejs` is `node`, `golang` is `go`

asdf names tools by plugin (`nodejs`, `golang`), while mise and the single-tool
files say `node` and `go`. An index keyed on raw names would hold
`nodejs 20.11.0` from a `.tool-versions` apart from `node 20.11.0` from an
`.nvmrc`, and a flag asking about `node` would miss the asdf pin.

`canonical_tool` maps `nodejs` → `node`, `golang` → `go`, and a `core:<x>`
prefix (mise's core plugins) → `canonical_tool(x)`. Every other name is
unchanged, with no case folding, so a backend name such as `npm:prettier` stays
as written. `PinIndex::insert` and `PinIndex::status` both apply it, so a caller
can query by either name.

Rejected: **storing raw names and leaving aliases to the flag**, which puts the
alias table in every reader of the index. **Folding case**, which no format here
asks for and which could merge two distinct plugins.

## 2026-10-07 — D120: a rescan keeps the Scan's pin index

A rescan walks only one Category's roots, and pin files below claimed Items are
never indexed, so it has nothing to rebuild the index from. It reads no pin file
(`Wanted::from_registry`, not `for_scan`), and `replace_category` leaves `pins`
as the full Scan's walk built it, as D82 does for `unclaimedBytes`. Only a new
full Scan rebuilds it.

The index can therefore lag a pin file edited after the Scan, like everything
else in a report measured at Scan time.

Rejected: **rebuilding the index from the rescanned roots**, which would empty
it. **Dropping the index, or marking it stale, after a rescan**, which throws
away the evidence that suppresses the flag for space the rescan did not touch.

## 2026-10-07 — D121: the pin index covers only the scanned Volume; `~/.tool-versions` is indexed like a project

The index holds only what this Scan could read on its Volume. The walk is
`-xdev`, skips every other mount target and follows no symlink (AGENTS.md §2).
It never enters a claimed Item, and a directory it cannot list gives no evidence,
so its pin files are neither indexed nor unknown. A project on another Volume,
such as a second disk or `/home` on its own filesystem when `/` is scanned, is
invisible, and a toolchain on the scanned Volume may look unpinned though that
project pins it. The flag's tooltip must say so (docs/DESIGN.md, Package caches).

The home-level `~/.tool-versions` is asdf's global default, read by mise too.
D15 counts a global default as used, not as unpinned. It is indexed like any
project, under the home directory's path, so the flag can tell it apart by that
path. The same holds for any other pin file in the home directory.

Rejected: **one index across every Volume**, which breaks "a Scan is bounded by
its Volume" and would walk other filesystems to answer one. **Leaving
`~/.tool-versions` out because home is not a project**, which drops the global
default D15 says counts as used. **A separate `globalDefault` field**, which
adds shape for one file its path already identifies.

## 2026-10-07 — D122: pin sources the index does not read, and aliases are the flag's to resolve

The index reads exactly the eight names of D116 (spec Q1). These sources are not
read, so a version pinned only there looks unpinned to it:

- mise's other files: `mise.local.toml`, `.mise.local.toml`, `.config/mise.toml`,
  `.mise/config.toml` and the global `~/.config/mise/config.toml`;
- other managers' files: `.node-version`, `.ruby-version`, `.go-version`,
  `.java-version` and `global.json`;
- `package.json` `engines` and `volta`.

Before the flag shows "no project pins this", its ticket must decide whether to
read more of them. The `mise.toml` parser reads the mise variants unchanged. The
two in a subdirectory, `.config/mise.toml` and `.mise/config.toml`, are outside
one directory's evidence, which is all `pins_of` sees.

Versions are stored as written (D117), so aliases stay aliases (spec Q2).
`lts/*`, `lts/iron`, `node`, `latest` and `stable`, and a prefix such as `20` or
`3.12`, do not name an installed directory. The rule for the flag: an alias or
prefix pin it cannot resolve against the installed toolchains is an **unknown
pin for its tool**, never an unpinned one, so no version of that tool is
flagged. This is D118's rule applied at match time.
`ref:`, `path:`, `prefix:` and `sub-…:` versions are already unknown pins in the
index.

Rejected: **reading every source now**, which goes beyond this milestone's six
formats and needs a JSON parser in core for `package.json`, where `serde_json`
is a dev-dependency only. **Resolving aliases while indexing**, which needs the
installed toolchains and, for `lts/*`, Node's release schedule from the network.

## 2026-10-07 — D123: pins are indexed only from directories that can be projects (amends D121)

The index exists to say which projects pin a toolchain (D15). Two kinds of
directory the walk offers are not projects, so their pin files are no longer
indexed. This amends D116's "every directory the walk offers, claimed or not"
and adds to what D121 says the index leaves out.

1. **Third-party code and toolchain installs.** Core's
   `adapters::pins::indexes_pins_at` drops the pins of a directory when any
   component of its path is `node_modules`, `site-packages`, `dist-packages` or
   `.git`, or when it is at or below one of these roots in the home directory:
   `.local/share/mise/installs`, `.asdf/installs`, `.nvm/versions`,
   `.pyenv/versions`, `.sdkman/candidates` and `go/pkg/mod`. Both rules match
   whole path components, so `.nvm/versions-old` is still indexed. No detector
   claims these trees, so the walk offers every package inside them. The reason:
   a dependency's `.nvmrc` would keep `node 16` "pinned" and list the dependency
   as a project in the tooltip. A symlinked, unread or out-of-subset
   `.tool-versions`, `mise.toml` or `.sdkmanrc` in one would be an any-tool
   unknown. Under D118 that suppresses every flag on the Volume, because of code
   the user never wrote.
2. **A claimed Item's own directory.** A pin file directly inside a
   `CACHEDIR.TAG` directory or a cargo-target root was indexed under the Item's
   path, because the pins were read before the claim check. A claimed directory
   is an Item, not a project, so the claimed branch now reports no pins. Pin
   files below it were already never offered.

Only the pins are dropped. The walk still descends into these trees and
measures them, and its claims, cache entries, denied list and sizes are
unchanged. The engine's `visit_dir` and the test-only walk in
`detectors/fixture.rs` apply the same rule.

Rejected: **tagging these pins as non-project sources that create no any-tool
unknowns**, which adds shape to the index for evidence that is not the user's.
**Keeping them**, which leaves the false "pinned" and the Volume-wide flag
suppression above. **Stopping the walk at these trees**, which would hide their
size from every other Category and from the Scan's totals.

## 2026-10-07 — D124: the flag ticket must consult `report.denied` before "no project pins this" (amends D121)

D121 records that a directory the Scan cannot list gives no evidence, so its pin
files are neither indexed nor unknown. It records that as a fact. This entry
makes it an obligation. A project directory the user cannot list, through its
permissions or an ACL on a shared checkout, may hold the only pin for a
toolchain. The index then answers `Unpinned`, and a flag built on it alone would
say "no project pins this" from an absence of evidence. That breaks the rule that
uncertainty never makes something look deletable.

Before the flag shows "no project pins this", its ticket must consult
`report.denied`, at least the entries under the home directory, and do one of
two things:

- treat such a denied directory as an any-tool unknown for the flag, so no flag
  is shown; or
- name the denied directories in the flag's tooltip, so the user sees what the
  Scan could not read.

The index itself does not do this. Most `DeniedPath`s are not projects: a `/`
Scan run as the user is denied `/root` and parts of `/var` and `/etc` as a
matter of course. Making each one an any-tool unknown would, under D118, kill every flag
on a `/` Scan. The flag ticket can narrow the set, to home or to directories
that can be projects (D123), where the index cannot.

Rejected: **making denied directories unknown in the index**, which suppresses
every flag on any Scan that meets one root-owned directory.

## 2026-10-07 — D125: the flag ticket owns mapping mise backend names to tools (amends D119)

D119 canonicalises `nodejs`, `golang` and `core:<x>` only. mise's other
backends keep their prefix in the index: `asdf:nodejs`, `aqua:nodejs/node`,
`ubi:…`, `vfox:…` and any other non-`core:` backend name stay as written. A
project that pins `"asdf:nodejs" = "18"` is therefore invisible to
`status("node", "18")`.

The flag ticket owns the mapping from installed toolchain directories to tool
names, so it owns this mapping too. For the tool it is flagging, it must either:

- query the backend-prefixed names that map to that tool as well as the bare
  name; or
- treat any pin whose backend it cannot map as an unknown for that tool.

An unmapped backend pin must never leave a toolchain looking unpinned. This is
D118's rule applied at match time, as D122 applies it to aliases.

Rejected: **canonicalising backends in core now**, which cannot know which
backend tool equals which without the installed-tree mapping: `aqua:nodejs/node`
is Node, but `ubi:` and `vfox:` names are free-form and an `aqua:` package path
names a repository, not a tool.

## 2026-10-07 — D126: `ScanOutcome::Completed` boxes its report

`ScanOutcome::Completed.report` is a `Box<ScanReport>`. Once `ScanReport` gained
`pins`, the unboxed variant grew large enough beside the empty `Cancelled` that
clippy's `large_enum_variant` rejects it, and `npm run checks` runs clippy with
`-D warnings`. Boxing keeps the enum one pointer wide.

serde serialises a `Box<T>` as `T`, so the `start_scan` JSON is unchanged and
`src/lib/scan.ts` needs nothing. Call sites that keep a copy clone the report,
not the box, through `ScanReport::clone(report)`, which reads the same through
`&Box` and `&mut Box`.

Rejected: **an `#[allow(clippy::large_enum_variant)]` on the enum**, which
silences the gate for every future variant and moves the whole report each time
an outcome is returned.

## 2026-10-07 — D127: each Volume's last completed Scan is cached on disk

The app opens on the last completed Scan of the selected Volume instead of an
empty Overview. Each one is kept in `<app_cache_dir>/scans/<uuid>.json` and read
back at startup and on a Volume switch through `load_cached_scan`
(`loadCachedScan()` in `src/lib/scan.ts`).

**Serialise only.** Core's Scan types hold `&'static str` labels and ids, so they
do not derive `Deserialize`, and this entry does not change that. The cache is
written from `&ScanReport`. It is read back into an envelope whose `report` is a
`serde_json::Value` and passed to the webview as stored. `ScanReport` gains
`scanned_at` (Unix seconds, `scannedAt` on the wire), set from the `now` core's
`report()` is given, so a live report and a cached one carry the same field.

**Format and version.** The file is compact camelCase JSON, like every IPC type:
`{"schemaVersion":1,"volumeId":"…","report":{…}}`. `SCAN_CACHE_SCHEMA_VERSION` is
a `pub const` in `leteo-core`'s `domain/scan.rs`. It must be bumped whenever the
serialised shape of `ScanReport` or the envelope changes. A file with any other
version is discarded and treated as no cache. It is never migrated: the next
Scan replaces it.

**Stale threshold.** `Settings` gains `scan_stale_after_hours`, default 24
(`scanStaleAfterHours`), separate from `stale_after_days`, which drives Item
pre-selection (D16). There is no Settings IPC yet, so `load_cached_scan` sends
`Settings::default().scan_stale_after_secs()` as `staleAfterSecs` with the
report. The threshold is not stored in the file. The staleness rule is applied
in TypeScript, because it is a display rule:
`age = max(0, floor(now / 1000) - scannedAt)`, and the Scan is stale when `age`
is strictly greater than `staleAfterSecs`. Until a cached load supplies a
threshold, `DEFAULT_SCAN_STALE_AFTER_SECS` in `src/lib/scan.ts` mirrors core's
default.

**Where the I/O lives.** The disk adapter is `src-tauri/src/adapters/scan_cache.rs`
(D5). It takes a directory, never an `AppHandle`, so its tests use a scratch
directory. Commands only resolve `app_cache_dir()`, call it and map. A Volume id
names a file only if it is 1 to 64 ASCII hex digits and dashes. A write goes to
a temp file in `scans/`, is synced and is renamed over the old file. A failed
write removes its temp file, which is the only file the adapter ever removes.

**Failure rules.**

- A load is never an error to the UI. A missing, unreadable, truncated,
  non-JSON, wrong-version or wrong-Volume file, or an invalid id, is no cache.
  Every case but a missing file is logged as one line naming the reason and the
  cache file, never the report.
- A write failure never fails the Scan. `start_scan` still returns its outcome,
  and the failure is logged.
- Only `Completed` writes. A cancelled Scan leaves the previous file, and an
  error never reaches the adapter.
- A cached load does not seed the backend `ScanSession`. `rescan_category`
  after it still answers that there is no previous Scan until a full Scan runs
  in this app session. Nothing in the UI calls `rescanCategory` yet.

**Dependency.** `serde_json` becomes a regular dependency of `src-tauri`, its one
new dependency. It was already in `Cargo.lock` through `tauri`, `leteo-helper`
and `leteo-core`'s dev-dependencies, so no new crate is downloaded. `leteo-core`
stays on `serde` alone.

Rejected: **`Deserialize` on core's Scan types**, which needs owned strings in
every `CategoryResult`, `Item` and `RecurrenceTip`. **snake_case on disk**, which
would make the cache the one place the wire format differs. **Migrating old
files**, which is code to maintain for data the next Scan rebuilds.
**Reusing `stale_after_days`**, which measures Items, not Scans. **Applying the
staleness rule in Rust**, which would freeze it at load time and keep it from the
display it governs. **Seeding `ScanSession` from the cache**, which would rescan
Categories against roots and inputs the app did not walk this session.

## 2026-10-08 — D128: what the Scan cache does not do yet (amends D127)

D127 left four limits implicit. This entry records them, so the tickets that
meet them do not have to rediscover them.

**`scannedAt` is the start of the Scan.** The app takes `now` before the walk
and core stamps the report with it, so a Scan's age includes its own duration.
"Scanned N ago" still reads correctly. A later ticket that needs the end time
adds `durationMs`; it does not restamp `scannedAt`.

**A Volume switch replaces the selection.** The store keeps one report (D127),
and each cached load that is shown calls `seedSelection`. That replaces the
selection with the cached report's pre-selected emerald Items. Switching A → B
→ A therefore loses every manual opt-in made on A. That follows from the
one-report store. Keeping a selection per Volume needs a store that keeps a
report per Volume.

**A cached report is display data, not Plan input.** The webview receives the
report exactly as stored. `seedSelection` trusts its `preselected` and `safety`,
and its paths, sizes and commands may be weeks old. That is harmless while
nothing deletes. Before any Plan or Run code relies on a cached report, it must
re-derive pre-selection from a fresh reading and re-validate every path it will
show and remove. AGENTS.md §2 requires that nothing is deleted unless its exact
path or command was shown, and that judgement Items are never pre-selected. A
file on disk cannot vouch for either, so the guarantee has to come from a fresh
reading.

**A per-Category rescan does not refresh the cache.** `rescan_category` swaps
its result into `ScanSession` but does not call `scan_cache::store`. The cache
keeps the full Scan until the next one. Nothing calls `rescanCategory` yet. The
first UI that does must also write the cache, or the next launch reverts the
rescanned Category.

Rejected: **re-seeding only on the first load of each Volume**, which would keep
a selection whose report the store no longer holds. **Rewriting the cache from
the webview after a rescan**, which would move a disk write out of the adapter
(D5).

## 2026-10-08 — D129: a Run is requested by Item path and reviewed fingerprint, and its Plan rebuilt from the stored Scan

The Run is the first code path in Leteo that deletes files. AGENTS.md §6 gates
it, and it was written with the user's explicit approval at that Gate. It runs
as the user only: no root, no `pkexec`, no new dependency, no capability change.

`Plan` has no `Deserialize` (ARCHITECTURE "Plans"), so the webview cannot hand a
Run a Plan. `build_plan`, `preflight` and `start_run` take the selected Item
**paths** and, for the last two, the 16-hex fingerprint of the Plan the user
reviewed. The adapter snapshots the stored Scan once, builds its `ScanResult`,
maps each path to the one Item that has it (`ScanResult::ids_of`), rebuilds the
Plan with `Plan::from_selection` and checks the fingerprint before anything is
preflighted or spawned. A path no Item has is `UnknownPath`; a path two Items
share is `AmbiguousPath`. Either refuses the request. `Fingerprint` gains
`FromStr` for exactly 16 lower-case hex characters, so the reviewed value can be
parsed.

Paths are what the selection store already keys by (D97), so the UI needs no
new id. `ItemId`s are positions in one `ScanResult` (D58): a rescan that swaps a
Category can shift every later id, while a path keeps naming the same thing. If
a rescan changed the Items since the review, the rebuilt Plan's fingerprint
differs and the Run is refused.

Rejected: **an `id` on `ScanItem`**, which a rescan would have to invalidate
and which the UI does not hold today. **Building the Plan from a fresh Scan**,
which would refuse every Run, since the fingerprint hashes expected bytes.

## 2026-10-08 — D130: each Item's `st_dev` is recorded when the Scan is stored and checked at preflight

`LastScan.item_devs` holds the `lstat` device of every Item path, read when a
completed Scan is stored and read again for a rescanned Category's Items. The
preflight compares it with the path's device now: a different one is
`device-changed`, and a path with no recorded device is `device-unknown`. Both
keep the Step from starting. A missing record fails closed; it is never taken
as unchanged.

The device is recorded per Item, not once per Volume, because btrfs subvolumes
of one Volume have distinct `st_dev`s. A path that is now on another device is
no longer the tree the Scan measured, whatever its name: a mount appeared
there, or the directory was replaced. Removed operands have no device of their
own and are covered by the Item path checks and `--one-file-system` / `-xdev`
(D63).

## 2026-10-08 — D131: a Step runs in its own process group and is stopped with `/usr/bin/kill`

Each Step is spawned with `process_group(0)`. `stop_run` only sets the Run's
stop flag. The Run's poll loop then sends SIGTERM to the Step's group as the
argv `/usr/bin/kill -s TERM -- -<pgid>`, and after a 5 s grace SIGKILL the same
way, plus `Child::kill`. The group reaches what the program started, such as
`rustc` under `cargo`. Signals are sent only while the `Child` is unreaped, so
its pid, the group's id, cannot have been reused. A program still running 1 s
after SIGKILL is left unreaped, never waited on (as `adapters::process` does).
The running Step is `stopped` and every Step after it is `not-run` (`stopped`).

std cannot send SIGTERM on the pinned toolchain: `ChildExt::send_signal` is
nightly-only and `Child::kill` is SIGKILL. `/usr/bin/kill` is util-linux, always
present on Arch, and run with an argv, never a shell.

Rejected: **`libc::kill` or `nix`**, a new dependency and an AGENTS.md §6 Gate
of its own. **SIGKILL straight away**, which gives a tool no chance to leave its
cache consistent. **Signalling only the child's pid**, which leaves its
children running.

## 2026-10-08 — D132: a protected path refuses the whole Run; every Step is preflighted again just before it starts

Before any Step starts, every Step of the Plan is preflighted. If any one is
`protected`, the whole Run is refused with nothing spawned and no event sent.
ARCHITECTURE "Plans" requires that resolved-path hit to refuse the Run, and a
Plan that would reach home, a mount root or the floor list (`~/.ssh`,
`~/.gnupg`, `~/.local/share/keyrings`) is wrong as a whole, not one bad Step.

Each Step is then preflighted again immediately before it would start, because
earlier Steps take time and the disk can change in between. At that pass any
result but `ok` keeps the Step from starting: `in-use` makes it `in-use`,
anything else `skipped`, carrying the result. A skipped Step is not a failure,
and the Run goes on.

The preflight never follows a symlink to decide what to delete.
`canonicalize` is used only to detect a protected target, on the path as
named and as resolved, against home as named and as resolved. The floor rule
is the pure `protected_reason` in `leteo-core`, after the Plan's own
`unsafe_remove_path` refusals, which are shared rather than copied.

Rejected: **only the per-Step check**, which would skip the protected Step but
still run every other Step of a Plan that is wrong as a whole. **Only the whole-Run check**, which leaves the
time between it and a late Step unchecked.

## 2026-10-08 — D133: a Step runs in `/`, with `PATH=/usr/bin` and four variables removed

Every Step is spawned with `/` as its working directory, stdin closed,
`PATH=/usr/bin`, and `BUN_INSTALL_CACHE_DIR`, `CARGO_BUILD_BUILD_DIR`,
`UV_CACHE_DIR` and `UV_CONFIG_FILE` removed. The rest of the user's environment, `HOME` included,
is kept, since `gio trash` and the tools need it.

A fixed working directory keeps a project's `uv.toml`, `pyproject.toml` or
`.cargo/config.toml` above the app's own cwd from applying, and a project's
`bunfig.toml`, `.npmrc` or `packageManager` field with it. The four variables
would move the tree `bun pm cache rm`, `cargo clean` or `uv cache clean` removes
away from the one shown; for bun, which names no tree (D112), they are the only
pin. A pinned `PATH` makes a bare `rm`, `find`, `cargo`, `uv`, `gio` or
`docker`, as the allowlist admits (D59), resolve to `/usr/bin` and never to an
earlier `~/bin/rm`. The argv the user was shown is never rewritten (D62).

This settles part of OPEN_QUESTIONS §7. The user's and the project's config
files (`~/.config/uv/uv.toml`, `$CARGO_HOME/config.toml`, a `.cargo/config.toml`
at or above the manifest's directory, the global `bunfig.toml`) still apply and
stay open there.

Rejected: **rewriting a bare program to `/usr/bin/<name>`**, which changes the
shown command. **Clearing the whole environment**, which breaks `gio` and the
tools' own lookups of `HOME`.

## 2026-10-08 — D134: gated Steps are "not available yet" until M3

A gated Step, one whose `needs_root` is true, is never spawned by the Run. Its
preflight is `gate-not-available-yet` without a look at the disk, and its
outcome is `not-run` (`gate-not-available-yet`). The Steps after it still run,
except those that depend on it. Gated Steps sort after every user-level Step
(D55), so they never hold up user-level work.

Wiring the `pkexec` helper (D12) is M3's work. Until then the app never calls
`pkexec`, and a gated Step is shown as not available yet rather than failed,
since nothing went wrong.

## 2026-10-08 — D135: a Step's deleted bytes are its Items' scanned size when it ends done

`StepResult.deletedBytes` is the Step's `expected_bytes`, the scanned size of
its Items, when it ends `done`, and `0` for every other outcome, `stopped`
included. `RunReport.deletedBytes` is their saturating sum.

The Run cannot measure what one Step removed without walking the tree again
before it, and the number the user reviewed is the scanned size. A stopped Step
may have removed part of its tree. That is not counted as deleted. The Volume's
available bytes, read just before the first Step and just after the last
(`availBeforeBytes`, `availAfterBytes`, `null` when a reading fails), catch it.
They are the inputs of the Reconciliation (D20), which shows the space actually
freed beside the space deleted.

## 2026-10-08 — D136: a Step held in use is retried as a new Plan

A Step whose preflight finds a process working inside one of its Items or
project roots ends `in-use`, named with the process's PID, `comm` and cwd. It
is held, not failed. The Run does not pause on it: it goes on to the next Step.

DESIGN's **Retry** for an in-use Step is a new `build_plan` and `start_run`
over that Step's Items once the process has gone, reviewed again like any
Plan. A Run that pauses and waits for Retry or Skip would need a command pair
for both and a Run that can wait on the user; that belongs to the Run screen's
work, if it is wanted.

## 2026-10-08 — D137: a protected path matches by component, and an Item that holds one is refused too

A user-protected entry protects a path that equals it or lies under it, compared
component by component (`Path::starts_with`), never as a string prefix:
`/home/u/workbench` is not under `/home/u/work`. A path that **holds** an entry is
protected as well, so `~/.cache` is refused when `~/.cache/keep` is listed, because
removing the parent removes the child. That is the rule `Protected::Floor` already
follows. The pure `protecting_entry` decides it for both the Scan's
`ScanItem.protected` and the Run's `Protected::User`, which names the entry as
stored.

The Run's preflight checks each entry as stored and as `canonicalize` resolves it
now, against the Item as named and as resolved, so an entry typed through a
symlinked ancestor still catches the resolved Item. `Unsafe` and `Floor` are
checked first, so they stay the reason when both apply.

Rejected: **"under" only**, as the ticket worded it, which would let a Plan remove
a protected directory by removing its parent. **String-prefix matching**, which
protects siblings that share a prefix.

## 2026-10-08 — D138: the Run reads the protected paths fresh at preflight; a Scan marks them from the next Scan

`preflight` and `start_run` load `settings.json` on every call and pass its
`protected_paths` to the Run's preflight. Enforcement never reads
`ScanItem.protected` or the cached Scan, so a path protected after the Scan still
refuses its Items, at the whole-Run pass and at the pass before each Step (D132).

`ScanItem.protected` is set when the Scan or rescan assembles its report, from the
settings loaded for it. A path added or removed afterwards changes the marks, the
lock and "N protected" on the Overview, and pre-selection only from the next Scan or
rescan. That mark is display, not the guard.

Rejected: **re-marking the stored Scan on every settings change**, which would
rewrite the Scan session and the cache from a settings command for what the
preflight already enforces. **Enforcing from `ScanItem.protected`**, which would
miss every path protected after the Scan.

## 2026-10-08 — D139: a corrupt settings.json fails closed

A `settings.json` that is missing is `Settings::default()`. One that is there but
cannot be read or parsed is an error naming the file. It is never replaced by the
defaults and never rewritten, and every command that needs settings returns the
error: `get_settings`, both protected-path commands, `start_scan`,
`rescan_category`, `load_cached_scan`, `preflight` and `start_run`. The user fixes
or removes the file by hand; the UI offers no reset in M2.

Falling back to the defaults would turn the protected list into an empty one, and
the next Run could remove what the user protected. A Scan is read-only, so failing
it is stricter than needed, but it keeps one rule for every reader. This replaces
D127's `staleAfterSecs` from `Settings::default()`: `load_cached_scan` now reads it
from the loaded settings.

Rejected: **defaults on a parse error**, which loses the protected list in silence.
**Failing only the Run**, which would show a Scan with no protected marks from
settings the Run then refuses to read.

## 2026-10-08 — D157: a protected path must be absolute and exist; `~/` is not accepted

An entry is trimmed and normalised by its components (a trailing `/`, repeated `/`
and `.` dropped), then refused when it is empty, relative, holds `..` or is already
listed. `~/work` is relative and refused: core does no home expansion. The
Tauri adapter then refuses an entry nothing is at (`<path> does not exist`), with
`symlink_metadata`, so a dangling symlink still counts as there. The webview's
`validateProtectedPath` mirrors the lexical checks for feedback as the user types;
the backend re-validates every add.

This departs from DESIGN's Settings, which accepts `~/…` and keeps a path that is
not found as "not found · kept" (amber). An absolute, existing path is what the Run
can compare without guessing whose home a `~` meant, and a typo is caught when it
is typed rather than silently protecting nothing. An entry that later vanishes is
kept and still checked as stored. `~` expansion and "not found · kept" can be added
later if they are wanted.

Rejected: **expanding `~` in core**, which needs `$HOME`, an I/O read core may not
make. **Accepting a missing path**, which hides a typo.

## 2026-10-08 — D158: unknown settings fields are not preserved on rewrite

`Settings` deserialises with `#[serde(default)]`, so a file missing a field loads,
and serde ignores a field it does not know. When an add or remove rewrites the
file, it serialises only the fields `Settings` has, so an unknown field, one a
newer Leteo wrote or a hand edit, is dropped.

Only the protected paths are written today, and no other version of the file
exists. The later Settings work may keep unknown fields with a
`#[serde(flatten)]` passthrough if it needs to.

Rejected: **a passthrough map now**, which adds a field to the domain type with no
reader. **Refusing a file with unknown fields**, which would fail closed (D139) on a
harmless addition.

## 2026-10-08 — D159: `is_protected` means equal, under or holds

`is_protected(path, list)` is now `protecting_entry(path, list).is_some()`: true
when `path` equals an entry, lies under one, or holds one. It used to answer only
equal or under, so `/home/u` was not protected while `/home/u/work` was listed,
though the Scan and the Run's preflight both refuse it (D137). No production caller
used it, but its name invites one, and a later screen deciding selectability with it
would offer an Item the Run then refuses. No safety API in core may be weaker than
the guard.

Rejected: **keeping the narrower meaning and documenting it as "not a deletion
guard"**, which leaves the obviously named function the wrong one to call.
**Removing `is_protected`**, which the protected-paths feature asked for by name.

## 2026-10-08 — D160: the webview applies the current protected paths on top of the Scan's marks

This amends D138. The selection store holds the current protected paths: the
Overview fetches them with `get_settings` on mount, and the Settings panel hands
over the list after it loads and after every add or remove. An Item counts as
protected when the Scan marked it **or** `protectingEntry` (a mirror of core's
`protecting_entry`, by component) finds an entry it equals, lies under or holds.
Such an Item is never seeded, never selected by its card or as an Item, is
dropped from the selection when its path becomes protected, and shows in the
card's lock and "N protected". A protected amber Item is left out of "Needs your
call" and the card's "N need your call", since nothing the user decides removes
it; the card size stays what the Scan measured.

Without it, a path protected after the Scan stayed preselected in the cached
report until the next Scan, and the Run then refused the whole Plan. This is
display and selection only: the Run's preflight, reading `settings.json` fresh,
is still the guard. The backend, the Scan cache and `ScanItem.protected` are
unchanged. Removing a protected path does not unlock an Item the Scan marked;
that waits for the next Scan, which fails safe.

Rejected: **re-marking the stored Scan in the backend**, for D138's reasons.
**Only a "rescan to apply" hint**, which leaves the stale selection in place.

## 2026-10-08 — D144: a hand-edited protected path is checked on load; a poisoned settings lock is recovered

This amends D139. `settings_store::load` now passes the parsed settings through
`Settings::checked_protected_paths`. Each entry is rebuilt from its components, as
`add_protected_path` does, so `/home/u/work/` and `/home/u//work` load as one
`/home/u/work`. An entry that is empty, not absolute (`work`) or contains `..`
(`/home/u/../u/work`) fails the load with `SettingsStoreError::Invalid`, naming the
file and the entry: `settings <file> are not valid: protected path work is not
absolute`. Like a parse error, it reaches every reader D139 lists, and the file is
never rewritten by a load; normalised entries reach the file only with the next add
or remove.

Both shapes match nothing lexically, so the Scan would not mark the Items under them,
and a relative entry is inert in the Run's preflight too. The user believes the path
is protected while nothing protects it. Whitespace in a stored entry is kept, since
a stored entry is a path and not typed input; a leading space makes it relative.

`SettingsLock::hold` is now infallible and takes a poisoned lock with
`PoisonError::into_inner`, and `SettingsUpdateError::Poisoned` is gone. The lock
guards `()`, and every write goes through `atomic_file::replace`, so a holder that
panicked leaves either the old file or the new one. Before, one panic made every add
and remove fail until the app restarted. The lock is in-process only: two app
instances can still each read, change and store, and one change is lost. That is
accepted for a desktop app.

Rejected: **dropping an invalid entry and loading the rest**, which silently shrinks
the protected list, as D139 rejects for a parse error. **Resolving `..` lexically**,
which can be wrong under a symlinked parent; the user fixes the entry. **Rewriting
the normalised file on load**, which breaks D139's rule that a load never writes.
**Keeping `Poisoned`**, which turns a single failure into a permanent one with no
gain in safety.

## 2026-10-08 — D145: a protected-paths fetch older than the last applied list is dropped

This amends D160. Every list applied to the selection store bumps a generation. A
`get_settings` fetch records the generation when it starts, and when it answers, applies
its list only if no other list was applied in the meantime. Two fetches follow this
rule: the Overview's `refreshProtectedPaths` and the Settings panel's mount load. The
mount load's failure is dropped the same way. The Settings panel shows the store's list
instead of a copy of its own, so the panel and the selection cannot disagree.

Without it, a fetch that answers late could undo an add. The Overview's fetch is still
in flight, the user adds `/x` in Settings, and then the late answer brings back the old
list. Items under `/x` become selectable again, and the Run is refused whole by
`Protected::User`. The same race inside Settings overwrote the panel. This is still
display and selection only: the preflight is the guard.

Rejected: **a flag local to the Settings panel**, which misses a mount load from an
earlier visit to Settings and does nothing for the Overview's fetch. **Ordering by
request start instead of by applied list**, which would let a fetch that answers late
overwrite an add's answer.
## 2026-10-08 — D146: the Reconciliation is one df reading pair on the touched mounts

`RunReport.reconciliation` (D20) holds `deletedBytes`, `gainedBytes`,
`notYetReturnedBytes`, the two readings, `measuredAt` and
`mayStillBeSettling`. `leteo-core`'s `reconcile` does the arithmetic; the shell
runs `df -B1 --output=avail -- <mount point>` and reads the clock.

**One filesystem, one reading pair.** A Volume is one filesystem, and `df`'s
avail covers the whole of it, so every touched mount point is read but gained
comes from one before/after pair, never a sum. The pair is the first index, in
touched-mount order, where both readings exist. If none has both, the report
shows the first before reading and the first after reading that exist, and
gained and not-yet-returned are `null`.

**The formulas are literal.** Deleted is the saturating sum of the done Steps'
deleted bytes (D135). Gained is after minus before, computed in `i128` and
clamped to `i64`. Not-yet-returned is deleted minus the unclamped gained,
computed in `i128` and clamped to `0..=u64::MAX`. When gained is negative,
because something else wrote during the Run, not-yet-returned exceeds deleted:
deleted 100 and gained −10 give 110. That is kept as specified; whether the UI
clamps gained at 0 for it is open for the Reconciliation screen's work.

**Touched means the Plan's runnable Steps.** The mount points are the
`item_paths` and `removed_operands` of every Step that is not gated (D134),
each owned by the Volume mount with the deepest target that is it or an
ancestor of it, compared component by component, never by string prefix; on a
tie the later mount wins. They are de-duplicated, in `Volume.mounts` order, and
paths no mount owns are ignored. They come from the Plan, not the outcomes, so
the two readings line up index by index.

**When it is measured.** The before reading is taken after the whole-Run
protected-path check, just before the first Step. The after reading is taken
just after the last, a Stop included. `measuredAt`, in Unix seconds, is read
once just after it. A refused Run takes no reading. A reading that fails, times
out or does not parse to exactly one value is `null` and never fails the Run.

**btrfs is flagged, not waited for.** `mayStillBeSettling` is true when the
Volume captured at Scan time is btrfs. The Run does not sleep, re-read or poll;
waiting for btrfs to settle is the btrfs-settle work.

Rejected: **the `statvfs` crate**, a new dependency and an AGENTS.md §6 Gate.
**`volumes::detect()` per reading**, which runs `findmnt` and `lsblk` to read
one number. **Summing the per-mount readings**, which counts one filesystem's
space once per mount. **Waiting for btrfs to settle here**, which holds up
every Run's report for a btrfs-only effect.

## 2026-10-08 — D147: the Reconciliation pairs the first readings, always has a target, and reads only the Volume

Amends D137 in three places. D137 is otherwise unchanged.

**The first reading on each side.** Supersedes D137's pairing rule, "the first
index where both readings exist". The before reading is the first touched mount
point's reading that exists, the after reading likewise, whatever their index,
and gained and not-yet-returned come from exactly those two. Before
`[1000, null]` and after `[null, 1060]` give gained 60; under D137 they gave
`null`, while still reporting both readings. D137's own premise, one filesystem
whose every mount point reports the same space, makes readings at different
indices comparable. And the webview sees both readings: a gained of `null`
beside two non-null readings would contradict any UI that subtracts them
itself. Now `gainedBytes` is `availAfterBytes − availBeforeBytes` whenever all
three are non-null, and `null` only when one side has no reading at all. The
arithmetic and the clamping are unchanged.

**The Volume's first mount when nothing else is touched.** When no Step that is
not gated touches a mount of the Volume, the Volume's first mount, in
`Volume.mounts` order, is read instead. Every mount of a Volume reports the
same space, so it measures the same filesystem. Today a Plan made only of Gates
frees nothing (D134), but once Gates run it would otherwise take no reading at
all, and its deleted bytes would stand beside a `null` gained.

**A reading is taken only on the scanned Volume.** Before each reading, every
target's device, its `st_dev` as `symlink_metadata` reads it then, is compared
with the devices the Scan recorded for its Items (D130). A target whose device
is not among them, or that cannot be stat'ed, is not passed to `df` and its
reading is `null`; the others keep their index. A target unmounted between the
Scan and the reading would otherwise have `df` measure the filesystem beneath
it, and report that filesystem's space as freed or not.

Rejected: **`df --output=source,avail`**, comparing the source device `df`
reports with the Volume's. The Volume captured at Scan time carries no source
device to compare with, and the Items' recorded `st_dev` already names the
filesystem the Scan measured.

## 2026-10-08 — D148: every finished Run is one versioned JSON line in the history

Every Run that returns a `RunReport`, a stopped one included, is recorded as one
line of `<app_data_dir>/history/runs.jsonl`. The line is `leteo_core::domain::RunRecord`,
pure and in `domain/history.rs`, serialised as compact camelCase JSON:
`schemaVersion`, `id`, `startedAt`, `endedAt`, `volume`, `fingerprint`,
`plannedSteps`, `steps` and `reconciliation`. A refused Run is not recorded: no
Step started, and the refusal is already the command's error.

**Schema version 1.** `RUN_HISTORY_SCHEMA_VERSION` is a `pub const` in
`leteo-core`. It must be bumped whenever the serialised shape of `RunRecord` or a
type inside it changes. A line of any other version is skipped on read, as a
corrupt one is (D149); it is never migrated.

**What it holds.** `steps` and `reconciliation` are the report's, unchanged, so
the file is the same JSON the IPC sends and `src/lib/run.ts` already types.
`plannedSteps` lists every Plan Step in Plan order with its title, its exact
`display`, its expected bytes and whether it is a Gate, so History can show what
the user was shown, even for a Step that never started. `startedAt` is read just
after the whole-Run check, before the first `df` reading; `endedAt` is the
Reconciliation's `measuredAt`. A refused Run still reads no clock. `id` is
`{startedAt}-{pid}-{n}`, with `n` from a process-wide counter, unique per process.

**`Deserialize` on the Run types.** `StepOutcome`, `PreflightResult`, `Protected`,
`NotRunReason`, `StepResult`, `Reconciliation`, `StepId` and `UnsafePath` derive it
with their existing serde attributes, so a record reads back as written.
`Fingerprint` deserialises through its own `FromStr`, so only 16 lower-case hex
digits are accepted. These values are only displayed: nothing read from the
history is fed into a Plan, a preflight or a Run.

Rejected: **recording a refused Run**, which has no Steps' outcomes and no
Reconciliation to show. **A separate history wire format**, which would make the
file the one place the shape differs from the IPC. **Storing only the report**,
which loses the commands the user approved.

## 2026-10-08 — D149: the history is appended and synced, never replaced

`run_history::append` opens the file with `O_APPEND` and writes the line with one
`write_all`, then `sync_all`. `history/` is created with mode 0700 and the file
with mode 0600, since a line holds paths and stderr. A `history/` that is not a
directory, or a history path that is not a regular file, a symlink included, is
refused and nothing is written.

**The torn-tail guard.** A crash mid-write can leave a last line with no `\n`.
Before appending, the last byte is read; when it is not `\n`, the record is
written after a `\n` of its own, so the torn line stays one bad line and the new
record stays whole. A failed write or sync cuts the file back to its old length,
best effort, and returns the original error.

**Corrupt lines are skipped.** `run_history::list` reads line by line. A blank
line is passed over. A line that is not UTF-8 or JSON, is torn, lacks a field or
is of another schema version is skipped, never an error. The number skipped is
logged once, with the file's path and never a line's content. One bad line never
hides the rest of the history. Records come back newest appended first, then
stable-sorted by `startedAt`, newest first. A missing file is an empty history,
and reading it creates nothing.

Rejected: **`atomic_file::replace`** (D127, D139), which rewrites the whole file
to add one line: its cost grows with the history, and a Run would rewrite every
earlier Run's record. **Failing `list_runs` on the first bad line**, which turns
one torn line into an empty History screen.

## 2026-10-08 — D150: a history failure never fails a Run, and an unresolved data dir runs unrecorded

The history is a record of what happened, not a condition for it. In
`start_reading`, an error from the recorder is logged as one line,
`[leteo] run history not written: <error>`, and the Run still returns `Ok` with
its report. `start_run` resolves `app_data_dir()` before the Run; when it cannot,
it logs one line and the Run goes on with no history dir, unrecorded, as the Scan
cache goes on without its file (D127).

The record is appended while the Run still holds its busy slots, so the next Run
cannot start, or append, before it, in this process.

Rejected: **refusing a Run whose data dir cannot be resolved**, which would make
"every Run is recorded" strict at the cost of refusing a cleanup the user
approved for a bookkeeping reason. If that is wanted, it changes `start_run`
and needs a new entry. **Failing the Run's report on a write error**, after its
Steps have already deleted: the user would see an error for a Run that worked.

## 2026-10-08 — D151: a Step "ran" when it started a process

History's "Steps planned / ran" counts as ran the Steps whose outcome is `done`,
`failed` or `stopped`: each of them spawned its program. `skipped`, `in-use` and
`not-run` never did. `stepsRan` in `src/lib/history.ts` is the one place this is
counted. Planned is `plannedSteps.length`, every Step of the Plan, Gates included.

Rejected: **counting only `done`**, which hides a Step that ran and failed.
**Counting every result**, which makes ran always equal planned.

## 2026-10-08 — D152: the record keeps the Volume as it was, by UUID

`RunRecord.volume` is a snapshot of the scanned Volume at Run time: its UUID, its
filesystem type and its first mount target, `null` when it had none. History
shows `<mountPoint> · <fsType>`, or the UUID's first 8 characters without a mount
point. The UUID is what a later screen matches Runs of one Volume on; a mount
point can change, and the Volume can be gone when History is opened.

Rejected: **storing only the UUID and looking the Volume up on read**, which
leaves a Run on an unplugged disk with no name. **Storing the whole `Volume`**,
which records every mount and device for one label.

## 2026-10-08 — D153: no history rotation and no lock yet

The history has no rotation, size cap or stderr trimming. Each `failed` Step
carries up to 20 stderr lines of up to 4 KiB, and `list_runs` reads the whole file
each time History opens. No file lock is taken either: two app instances
appending at once rely on `O_APPEND` keeping each single write whole, and the
reader skips any line that breaks. Both are open in OPEN_QUESTIONS §12.

Rejected for now: **`flock`**, which needs `libc`, a new dependency and an
AGENTS.md §6 Gate. **Rotating like the audit log**, before there is a measured
need or a decision on what History shows of a rotated copy.

## 2026-10-08 — D154: a Step "ran" when it was attempted

Supersedes D151's stated reason, not its rule. Ran still counts the Steps whose
outcome is `done`, `failed` or `stopped`, because each of them was attempted. A
`failed` Step includes a command that could not start, a spawn failure, and it
still counts as ran. `skipped`, `in-use` and `not-run` were never attempted.
`stepsRan` in `src/lib/history.ts` is still the one place this is counted.

Rejected: **counting only Steps that spawned their program**, which hides a
command that could not start.

## 2026-10-08 — D155: a Run's non-UTF-8 paths are sent and stored lossily

The fields marked `#[serde(serialize_with = "lossy_path")]` in
`crates/leteo-core/src/domain/run.rs` serialise a non-UTF-8 path with each
invalid sequence as U+FFFD. They are `Protected::Floor` and `Protected::User`,
every `PreflightResult` path, and `StepOutcome::InUse`'s `cwd`. A Run's results
can hold a path it did not choose, such as a process's working directory, and
that Run must still reach the UI and the history instead of failing to
serialise. Two distinct such paths can read back the same.

It is for display only. The lossy string is never fed back into a Plan, a
preflight or a deletion. Plan paths are already UTF-8 only: `from_selection`
refuses a non-UTF-8 Item path with `NonUtf8ItemPath`. So every path Leteo acts
on is still shown exactly, and this is a bounded exception to "Leteo shows exact
paths, never lossy ones" (D41).

Rejected: **failing the whole report or record**, which loses the Run's history
line. **Serialising the raw bytes**, a new shape the webview would have to
decode.

## 2026-10-08 — D156: dry-run labels follow the backend's preflight results

The review sheet maps every `PreflightResult` to a label, tone, glyph and any
detail in `src/state/review.ts`. `ok` is emerald with a check; `missing` is slate
with a dash and its path; `in-use` is amber with a pause, PID and `comm`;
`protected` is slate with a shield and its path (plus the resolved path when it
differs). `unreadable` is ruby with a lock, labelled "unreadable", and shows the
backend error verbatim. `symlink`, `resolves-elsewhere`, `device-changed` and
`device-unknown` are ruby "changed since the Scan" results with the affected
path; `resolves-elsewhere` also shows the resolved path.
`gate-not-available-yet` is slate "not available yet" with a lock (D134).

These names describe what preflight actually knows. The UI does not infer
"permission denied" from an `unreadable` error, or invent the artboard's "run it
yourself" command and Copy control when the backend supplies no such command.

## 2026-10-08 — D157: the review sheet keeps one selection snapshot

Opening Review plan copies the selected Item paths once. The sheet sends that
same snapshot to `build_plan`, `preflight` and `start_run`; the latter two also
receive the displayed Plan's fingerprint unchanged. Selection may be reseeded
while the sheet is open, so reading the live store again would make the request
disagree with the Plan the user reviewed. The backend still checks the
fingerprint and refuses a mismatch (D129).

Review plan is available only when the current Volume's report is shown, the
selection is non-empty and no Scan is running. That keeps the snapshot tied to
the Scan visible when the user opens the sheet.

## 2026-10-08 — D158: Start run hands execution to the Run store

The review sheet passes its snapshot paths and the displayed Plan's fingerprint
to `beginRun` in `src/state/run.ts` through Overview. `beginRun` is the sole
`startRun` caller. It retains streamed events, the final report or the refusal
message after the sheet closes, so a quick refusal or event is not lost during
the screen change. The Run-screen ticket subscribes with `useRun()`; the current
App routes to a Run placeholder.

A protected dry-run result shows a ruby note that the backend will refuse the
Run, but leaves Start run enabled. The backend remains the authority for the
whole-Run protected-path refusal (D132), and the store holds its error.

## 2026-10-08 — D159: gated review rows show backend display and the typed op

Each gated Step in the review sheet shows its backend `display` verbatim and
`op` followed by the serialized helper op, along with an amber Gate badge. The
sheet does not assemble a `pkexec` line or derive commands from the op. The
artboard contains those lines, but the current Run does not launch the helper
(D134). Showing only the backend-provided Step display and op keeps the review
aligned with what this release can actually attempt and what the backend will
check again.

## 2026-10-08 — D160: App routes Start run to RunView

Supersedes D158's statement that App routes to a Run placeholder. After Start
run, `src/App.tsx` renders `src/components/RunView.tsx`. RunView reads the Run
store through `useRun()` and owns the visible Run status, live output, Step
results and Reconciliation. App owns navigation to that view.

## 2026-10-09 — D161: the Run store holds the reviewed Plan

Amends D158. The review sheet hands its displayed Plan to `onStartRun(paths,
plan)`, and Overview passes it to `beginRun(selection, plan)`, which sends
`plan.fingerprint` to `start_run` as before. The `running`, `done` and `error`
states keep that `plan`, the time the Run started and one Step state per Plan
Step. The Run screen lists the Steps from this Plan.

The Run screen must show each Step's exact command or path before it runs, and
the Plan the user reviewed is the one the backend checks by fingerprint (D129,
D157). Calling `build_plan` again from the Run screen could show a different Plan
from the one that runs, so it is never rebuilt. The events alone cannot list the
Steps either: a Step appears in them only once it starts.

## 2026-10-09 — D162: Step state is kept apart from the output window

`RunState.steps` holds each Step's state, index-aligned with `plan.steps`:
`queued`, `running` or `finished` with its outcome and deleted bytes.
`step-started` moves a queued Step to running; `step-finished` finishes it from
queued or running, since a Step that never spawns sends only `step-finished`.
Events for a Step id outside the Plan change no state. When `start_run`
resolves, `report.steps` replaces the state of every Step it names; it is
authoritative. `events` stays the 200-event output window (`RUN_OUTPUT_LIMIT`).

Deriving states from the window would lose them: a long Run's output evicts the
`step-finished` of its early Steps, which would then read as queued. Keeping
them apart costs one small array per Run and leaves the window bounded. The
state mapping to labels, tones and glyphs lives in the pure
`src/state/runSteps.ts`, beside the Reconciliation bar and scroll helpers.

## 2026-10-09 — D163: one throttled announcer reads the Run's output

The output well is not a live region. A visually hidden `aria-live="polite"`
sibling announces `Step <n>: <latest line>`, at most once per
`RUN_ANNOUNCE_INTERVAL_MS` (1500 ms). The first line after a quiet spell starts
the interval, and the announcement at its end is the latest line by then; the
lines in between are not read. Step separators and omitted-line notes are not
announced.

A live well would queue every line of a chatty tool such as `cargo clean`, and
the screen reader would fall minutes behind the Run. 1.5 s keeps the reader
close to the Run without interrupting the user constantly. The full output
stays readable in the well, which is a keyboard stop. Rejected: **a count
summary** ("Step 3: 42 new lines"), which says the Run is busy but not what it
is doing.

## 2026-10-09 — D164: Retry on an in-use Step re-opens review on the Overview

Follows up D136. An in-use Step's row has **Retry** once the Run has ended;
while the Run runs it is disabled and says why, since the Run holds the Scan
slot. Retry calls `onRetry(step.itemPaths)`. App leaves the Run screen for the
Overview and passes a fresh copy of the paths as `reviewRequest`. Overview
keeps the paths still in the current Scan, then opens the review sheet for
them. It does so only when a review could open (no Run or Scan running and the
Volume's report shown) and at least one path remains. Otherwise it drops the
request. It handles each request once.

Retry never starts a Run. The new Plan is built and reviewed like any other,
and the user presses Start run again, so nothing is deleted that was not shown
first. Rejected: **RunView rendering its own review sheet**, which would need
App's focus trap and inert rail duplicated for a second sheet host; and a
**Skip** beside Retry, since the Run does not pause on an in-use Step
(Departure 25).

## 2026-10-09 — D165: A Step outcome outranks Settling in the Run status pill

Amends the pill's precedence in the Run screen. `runOutcome` in
`src/state/runSteps.ts` gives the pill for a done Run: any Step `failed` reads
Failed; else any `stopped` reads Stopped; else any `skipped`, `in-use` or
`not-run` reads Incomplete. Only when every Step ended `done` does
`mayStillBeSettling` matter: it reads Settling, otherwise Finished. Running,
error and idle read Running, Failed and No Run yet.

`mayStillBeSettling` is per filesystem: it is true for every Run on btrfs, a
common Arch layout (D146). With Settling checked first, the pill could never
read Failed, Stopped or Incomplete on those machines. The pill is the
`role="status"` element that takes focus when the screen opens, so a
screen-reader user would hear "Settling" for a Run whose Steps failed. Settling
is a caveat on the measurement, not the Run's outcome. The Reconciliation panel
keeps its "may still be settling" line whenever the flag is set, whatever the
pill says. Rejected: **dropping Settling from the pill altogether**, which would
lose the cue on a clean btrfs Run, where Finished would overstate a reading that
may still change.

## 2026-10-09 — D166: the Stale worktree flag is computed in TypeScript

`isStaleWorktree(item, nowSecs, staleAfterDays)` in `src/state/categoryTable.ts`
mirrors core's `stale_worktree` (D87): no worktree, not stale; a missing gitdir,
stale; otherwise the later of the last commit and the Item's staleness time,
when either is known, must be strictly older than `staleAfterDays` days. The
threshold comes from `getSettings()`; until it loads, or if it fails, nothing
is flagged. The flag only labels the row; it never ticks one (D16, D87).

Rejected: **serialising `staleWorktree` on each Item**, which needs a
`SCAN_CACHE_SCHEMA_VERSION` bump and drops every cached Scan, and would freeze
the flag at the threshold in force when the Scan ran. The cost is the rule in
two places, `owner.rs` and `categoryTable.ts`, which must change together.

## 2026-10-09 — D167: one owner badge per row, and Orphan wins

A Build artifacts row shows one badge. An orphaned Item shows **Orphan**;
otherwise its owner kind gives **Repo**, **Agent checkout**, **Worktree** or
**Build leftover**; an Item without an owner, as in an older cached Scan,
shows its detector's label in slate. Orphan is not added to `OwnerKind`: it
stays a flag on the Item, as D86 keeps it.

Rejected:

- **Two badges, owner and Orphan**, which crowd the column for the one fact the
  user needs: nothing owns this output any more.
- **An `orphan` owner kind**, which would change the core type and the cache
  for a display rule.

## 2026-10-09 — D168: Select all acts on the listed rows, emerald only

Select all applies to the rows the search leaves listed. On, it ticks every
listed emerald Item that is not protected; off, it clears every listed emerald
Item. It never touches an amber Item either way, and a note beside it counts
the amber Items left out. It reads as on when at least one listed emerald Item
is selectable and all of them are selected, and is disabled when there is none.
`setItemsSelected` in `src/state/selection.ts` does the work in one publish.

Rejected:

- **Every row of the Category, listed or not**, which would tick rows the user
  has searched out of view.
- **Clearing amber Items on off**, which would undo the user's opt-ins one by
  one through a control that never made them.

## 2026-10-09 — D169: the age buckets and their edges

Age is whole days since the Item's staleness time, rounded down and never below
0. Group by Age uses Under a week (under 7 days), 1–4 weeks (7 to 29), 1–3
months (30 to 89) and Over 3 months (90 or more), then Unknown age, always
last. Sort by Age puts the oldest first and unknown last. A row says "built N
days ago", "built 1 day ago" or "built today", and nothing when its age is
unknown.

Rejected: **calendar months**, which make a bucket's edge depend on the date.

## 2026-10-09 — D170: Update plan returns to the Overview

The Category table's **Update plan** navigates to the Overview, as the
artboard's link does. The selection is already shared, so there is nothing to
send; the review sheet stays launched only from the Overview's Review plan.

Rejected: **opening the review sheet from the Category screen**, a second
launch point whose Scan, Volume and disabled reasons would have to match the
Overview's.

## 2026-10-09 — D171: Copy uses the DOM clipboard, with selectable text as fallback

The recurrence tip's Copy calls `copyText` in `src/lib/clipboard.ts`, a wrapper
over `navigator.clipboard.writeText` that returns false when the API is absent
or rejects. Success shows a cyan "Copied"; failure says copying is unavailable
and asks the user to select the snippet by hand. The snippet is always rendered
as selectable mono text.

Rejected:

- **The Tauri clipboard plugin**, a new dependency and capability, both
  AGENTS.md §6 Gates, for one button.
- **Calling `enable_clipboard_access()` on the webview**, which widens what page
  script may do. Whether it is needed is OPEN_QUESTIONS §14.

## 2026-10-09 — D172: a gated Step runs through `pkexec` once the user answers its Gate

Supersedes D134. A gated Step is no longer `not-run` (`gate-not-available-yet`).
When the Run reaches a Gate whose dependencies all ended `done` and no Stop is
pending, it probes for the helper (D175), sends `gate-waiting` with the
`launch` `["/usr/bin/pkexec", "/usr/lib/leteo/leteo-helper"]` and the op's
`commands`, and waits for the user's Skip or Authenticate (D176). Authenticate
spawns `PKEXEC` with the single argument `HELPER`, both core constants, with no
shell, in its own process group, in `/`, with `PATH=/usr/bin` and the rest of
the environment kept, since `pkexec` needs the session's to reach polkit. The
op reaches the helper only as `serde_json::to_string` of the Plan's own
`PrivilegedOp`, written to its stdin, which is then closed; a broken pipe is
left to the exit status. Its output goes through the same `line` and
`lines-omitted` path and limits as any Step's. A `done` Gate's deleted bytes
are its expected bytes (D135), and its Item paths are among the Reconciliation's
`df` targets. `RunStep` carries the op, and a Gate without one fails before it
waits.

This is the first code path in Leteo that runs as root. AGENTS.md §6 gates it,
and it was written with the user's approval at that Gate, given by
commissioning this feature, "run gated Steps through pkexec", as D129's Run was.
That approval covers this path only: a new dependency, a change to
`src-tauri/capabilities/` or to `crates/leteo-helper/` still needs its own.

`NotRunReason::GateNotAvailableYet` and `PreflightResult::GateNotAvailableYet`
stay in core, unproduced, so older Runs in the history still read and show
"Not available yet".

Rejected:

- **`pkexec <tool …>`**, which D10 already rules out: the app would build what
  root runs.
- **Taking the op or an argv from the webview**, which would let the webview
  choose what root runs. The Run takes the op from the Plan it rebuilt and
  checked by fingerprint (D129).

## 2026-10-09 — D173: how a Gate's exit status maps to its outcome

`gate_outcome(exit_code, signal, stderr_tail)` in
`crates/leteo-core/src/domain/gate.rs` is the one mapping:

| Exit | Outcome |
|---|---|
| 0 | `done` |
| 126 | `gate-skipped` (`polkit-dismissed`) |
| 127 | `gate-skipped` (`polkit-denied`) |
| 1–9, any other code, a signal, or no status | `failed`, with the stderr tail |

126 and 127 are `pkexec`'s own codes. The helper's stop at 9 (D42), so neither
can come from it. 127 means polkit did not authorise the request **or could
not ask**, for example with no authentication agent running, and `pkexec`
also uses it for an error of its own. Both are shown as "polkit denied the
request". Either way the helper never ran, so it is skipped, not failed (D11).
A launch that cannot be spawned, or whose status cannot be read, is `failed`
with no code and the error as the last line of its tail.

Rejected:

- **Telling "denied" from "could not ask" by `pkexec`'s stderr**, free text
  that may be translated or change between versions.
- **126 and 127 as `failed`**, which would draw a choice the user made in
  ruby.

## 2026-10-09 — D174: a Stop never signals a launched Gate

A Stop while the Run waits on a Gate ends it `not-run` (`stopped`), and every
Step after it too. The poll loop checks the Stop before the answer, so a Stop
and an answer in the same poll give `stopped`.

Once Authenticate has launched `pkexec`, a Stop never signals it. After
`pkexec` switches to root, a signal from the user's side fails, and the Run
would report "stopped" for a helper still running. The Run waits for the
process to exit, records its real outcome by D173, and marks every later Step
`not-run` (`stopped`). Until it is reaped the Run keeps its busy slots, so no
Scan or other Run starts.

Rejected:

- **Signalling `pkexec` before authentication completes**, while it still
  runs as the user. The app cannot reliably tell that phase from the helper's
  without reading `/proc/<pid>/status`, and dismissing the polkit dialog
  already lets the user out.
- **A timeout on the launched Gate**, which would also need a signal it cannot
  send.

## 2026-10-09 — D175: the helper counts as installed only as two root-owned regular files

`helper_installed()` in `src-tauri/src/adapters/run/gate.rs` is true only when
`/usr/bin/pkexec` and `/usr/lib/leteo/leteo-helper` are both regular files
owned by uid 0, read with `symlink_metadata`, so a symlink is never followed
and never counts. A path that is missing or cannot be stat'ed does not count
either.

The preflight asks the probe for each Gate and gives it `gate-asks-polkit`
when installed and `gate-needs-package` when not, without a look at the
Gate's paths on disk. The Run asks it again when it reaches the Gate.
Without the helper the Gate card reads "Needs the installed package" and
offers Skip only, which ends the Step `gate-skipped` (`helper-missing`), and
`answer_gate` refuses Authenticate (D176). A Plan with Gates still runs its
user-level Steps on a copy of Leteo without the helper, such as the AppImage
(D10).

Rejected: **launching anyway and reading the failure**, which would open a
polkit dialog for a helper that is not there.

## 2026-10-09 — D176: the webview answers a Gate with `answer_gate(step, decision)`

`answer_gate(step, decision)` carries only a Step id and `skip` or
`authenticate`, never an argv, a path or an op. The command parses the Step id
and calls `RunSession::answer_gate`, which returns `true` only when a Run is
running, it waits on exactly that Step, no answer was accepted for that wait
yet, and the decision is not Authenticate while the helper is missing (D175).
Anything else is `false`, never an error: the wrong Step, a second answer, no
Run. The wait lives in the Run's control beside its `StopHandle`. It is closed
when the Gate's wait ends, however it ends, and the whole slot goes when the
Run ends, so a late answer reaches nothing.

There is no timeout and no default. A Gate starts only on an accepted
Authenticate for that Step in that Run; until the user answers or presses
Stop, the Run waits and holds its busy slots. The Gate card disables Skip and
Authenticate while an answer is pending or accepted, and shows the refusal
when one comes back `false`.

Rejected:

- **An answer timeout**, which would turn silence into a decision.
- **A blocking call that returns the Step's outcome**, which would hold the
  IPC open for as long as polkit and the helper take. The outcome comes on
  the Run's Channel as for any Step.

## 2026-10-09 — D177: a skipped Gate is `gate-skipped { reason }`, and never counts as ran

A Gate that did not run as root is `{"outcome":"gate-skipped","reason":…}` with
`reason` one of `by-you`, `polkit-dismissed`, `polkit-denied` and
`helper-missing`. It is a new `StepOutcome` variant, not a reshaped
`skipped { preflight }`, whose meaning stays "the preflight kept it from
starting". RunView draws it slate with the skip glyph, never ruby, and History
labels it `skipped · gate`.

`RUN_HISTORY_SCHEMA_VERSION` stays 1. The change only adds a variant, so every
record already written still reads. An older build that meets a
`gate-skipped` record skips that line, as it skips any line it cannot read.

`stepsRan` in `src/lib/history.ts` never counts a `gate-skipped` Step, for any
reason, polkit dismissed or denied included: the helper never executed. D154's
"attempted" is read as "the Step's own program ran".

Rejected:

- **Counting 126 and 127 as ran**, as an attempt at the Gate. The user saw a
  dialog, but nothing was deleted and no tool started.
- **Bumping the schema version**, which would drop every Run recorded so far
  for a change older records do not need.

## 2026-10-09 — D178: the preflight-to-tool window does not reach root

Answers OPEN_QUESTIONS §10 for gated Steps. A helper op carries no path (D12):
it names a tool or a system location the helper hard-codes, and the helper
re-checks its operands as root, such as orphans against `pacman -Qdtq` and
snapshot ids against the running and default ones. Nothing the user-side
preflight resolved is handed to root, and the preflight does not look at a
Gate's paths at all (D175). A path swapped for a symlink between a preflight
and a tool therefore cannot steer what root deletes.

The window stays as §10 states for user-level Steps, which can delete only
what the user could delete anyway.

Rejected: **preflighting a Gate's Item paths as the user**, which would check
names root never resolves from the Plan.

## 2026-10-09 — D179: Authenticate is amber from new decision tokens, and nothing pulses

The artboard's Authenticate fill and text, `#d97706` and `#1c1206`, are tokens:
`--accent-amber-600` and `--accent-amber-ink`, behind the semantic aliases
`--tone-decision-strong` and `--tone-on-decision`. The Gate card's border and
fill are `--tone-decision-edge` and `--tone-decision-card` over two new amber
tints. Amber means the user's decision, or a gated Step (AGENTS.md §4).

The "Waiting on you" pill uses the existing `--tone-decision-*` tokens and has
no pulsing dot, and the Gate card has none either. No animation is added.

Rejected: **reusing the existing `--tone-decision*` amber for the button and
recording a DESIGN departure**, when the artboard's own values cost two
tokens.

## 2026-10-13 — D180: a Gate's preflight still refuses a user-protected path

Amends D172, D175 and D178. A Gate's preflight no longer skips every path
check. It still skips `unsafe_remove_path`, the floor list, the live mount
table and the device checks, and never reports `missing`, `symlink`,
`unreadable` or `resolves-elsewhere`: those guard a removal made as the user
and would refuse system paths a helper op cleans, and root resolves no path
from the Plan (D178). But
each of the Gate's Item paths, then each removed operand, is compared with
the user's protected paths through `protecting_entry`, as named and, when
`canonicalize` succeeds, as resolved, against each entry as stored and as
resolved now (D137). A path that equals, lies under or holds an entry is
`protected` with `Protected::User`, naming the entry as stored; `resolved` is
the path as named when it cannot be resolved. Only a Gate no entry refuses is
`gate-asks-polkit` or `gate-needs-package`, and only then is the helper probe
asked.

A `protected` Gate refuses the whole Run with `RunError::Protected` before any
Step starts, any event is sent or anything is launched, exactly as a
user-level Step does (D132). The Run does not check the Gate again when it
reaches it: its only check is against the protected paths, and those are read
once and fixed for the Run (D138).

Settings promises a protected path is "Never deleted, whatever a detector
finds inside". Before this, only the webview kept that promise for a Gate, by
refusing to select a protected Item, and the first path that deletes as root
was the one path the backend did not guard.

Rejected:

- **Running `protected_reason` on a Gate's paths**, which would refuse
  `/var/cache/pacman/pkg` on its own mount, or any path that holds a mount
  point, for a reason that is about `rm` as the user.
- **Skipping only the protected Gate and running the rest**, which would
  treat a user-protected path differently for root than for the user.

## 2026-10-13 — D181: `answer_gate` refuses every answer once a Stop is pending (amends D176)

`RunSession::answer_gate` returns `false` for Skip and for Authenticate once
`stop_run` was accepted for the running Run, and leaves the wait untouched.
D176's other conditions stand.

Before this, an answer sent after the Stop but before the engine's next 25 ms
poll came back `true`. Nothing launched, since the poll checks the Stop first
(D174), but the webview was told an Authenticate was accepted for a Gate that
then ended `not-run` (`stopped`).

An answer accepted just before the Stop, in the same poll, still came back
`true` and still gives `stopped` (D174): it was accepted when it was sent.

## 2026-10-13 — D182: a `polkit-denied` Gate reads "polkit denied or could not ask" (amends D173)

The Run screen's detail for a `gate-skipped` Step with reason `polkit-denied`
is "polkit denied or could not ask", not D173's "polkit denied the request".
D173's mapping stands: 127 is still `gate-skipped` (`polkit-denied`).

`pkexec` exits 127 when polkit refuses, when it cannot ask, as with no
authentication agent running, and when it cannot exec the helper, for example
one removed between the probe and the launch (D175). D173 recorded that, but
the copy named only the refusal, so a user who never saw a dialog was told
polkit had denied them.

Only the label changes. The wire reason and `GateSkipReason` are unchanged, so
history lines already written still read, and History's "skipped · gate" shows
no reason (D177). The canvas keeps its own caption (DESIGN.md, Departure 37).

Rejected:

- **A second reason, `polkit-unavailable`**, which would need the stderr text
  D173 already refuses to read.
- **Renaming the wire reason**, which would stop older history lines reading.

## 2026-10-14 — D183: the helper counts as installed only with its policy file and outside an AppImage (amends D175)

`helper_installed()` is true only when `/usr/bin/pkexec`,
`/usr/lib/leteo/leteo-helper` and
`/usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy` are three regular
files owned by uid 0, read with `symlink_metadata` as D175 reads the first two,
and the `APPIMAGE` variable is unset. Set to anything, even empty, it makes the
probe false. Any one of these four signals puts every Gate in
`gate-needs-package` and ends it `gate-skipped` (`helper-missing`); D175's flow
is otherwise unchanged. The production probe reads `APPIMAGE` once and passes it
to `helper_installed_in`, as `host_context` takes `PATH`, so tests inject it and
never set the variable.

Why each signal:

- **`APPIMAGE`.** An AppImage with the package also installed would launch the
  installed helper. The Gate card shows the commands from the AppImage's
  `leteo-core`, and root runs the ones from the installed helper's. They agree
  only when the two versions do, and nothing checks that, so AGENTS.md §2's
  "exact command or path" would rest on luck. D10 already decided the AppImage
  degrades; D175 left that to the helper being absent.
- **The `.policy` file.** Without it, `pkexec` falls back to its generic
  `org.freedesktop.policykit.exec` action: no `auth_admin_keep` (D11), and a
  different action from the `com.stvcloud.leteo.helper` the card names. This
  follows polkit's documented behaviour and was not tried on a machine with
  `pkexec`.

The `gate-waiting` event still carries only `helper_installed`, so the card
cannot say which signal it was (DESIGN.md, Departure 35).

Rejected:

- **Reading `APPIMAGE` inside the probe's testable part**, which would need
  `env::set_var` in tests, racy across test threads.
- **Checking the policy file's contents**, which would parse XML for what the
  package installs whole.

## 2026-10-14 — D184: a Gate launches `pkexec --disable-internal-agent` (amends D172)

A Gate's launch is `/usr/bin/pkexec --disable-internal-agent
/usr/lib/leteo/leteo-helper`, not D172's `pkexec /usr/lib/leteo/leteo-helper`.
The `gate-waiting` event's `launch` and the command Authenticate spawns are both
built from `PKEXEC` and `PKEXEC_ARGS` in `crates/leteo-core/src/domain/gate.rs`,
the event's through `gate_launch()`, so the card cannot show one argv while root
runs another; a test asserts the two are equal. `pkexec` takes the flag itself:
the helper still gets no argument and still refuses any (D42).

Why:

- **No password on a terminal.** With no polkit agent running and a controlling
  terminal, `pkexec` registers its own text agent and asks for the password on
  `/dev/tty`. Leteo's process tree must never read a password (AGENTS.md §2);
  with the flag, only the session's polkit agent asks.
- **No hang.** `run_gate` starts the launch in its own process group, so on that
  terminal it is a background job. One that reads from or changes the terminal
  is stopped by SIGTTIN or SIGTTOU and never exits, while a Stop never signals a
  launched Gate (D174). The Run would hold its busy slots for good. This setup is
  ordinary on Arch: a bare window manager with no polkit agent, and Leteo
  started from a terminal.
- **"No agent" becomes an immediate 127**, as D173 and D182 already state and
  the "polkit denied or could not ask" copy already covers. pkexec(1), RETURN
  VALUE: 126 when the user dismissed the authentication dialog, 127 when the
  caller is not authorised or authorisation could not be obtained.

Neither the hang nor the 127 was reproduced: the machine this was written on
has no `pkexec`. Both follow `pkexec`'s documented behaviour, and the hand
checks in ARCHITECTURE.md's Runs section now include them.

`run_gated` also checks the Stop once more after the wait takes Authenticate,
and ends the Gate `not-run` (`stopped`) without launching when one landed in
between. That window, between the last poll and the spawn, cannot be hit
deterministically in a test.

Rejected:

- **Keeping the internal agent.** On a bare window manager started from a
  terminal it hangs as above, and when it does not, it reads the password on
  Leteo's terminal.
- **Detaching the launch from the terminal (`setsid`) instead.** `pkexec` would
  then find no terminal and exit 127 the same way, but only by accident of how
  it was spawned; the flag says what is meant and is shown on the card.

## 2026-10-14 — D185: correction to D179, `--tone-decision-edge` is new

Corrects D179, which says the "Waiting on you" pill uses the existing
`--tone-decision-*` tokens. The pill's border is `--tone-decision-edge`, which
is new in this change, as is `--tone-decision-card`; its fill and text,
`--tone-decision-fill` and `--tone-decision-text`, were already there. The
rest of D179 stands.

## 2026-10-14 — D186: correction to D184, the helper's doc keeps the bare launch

Corrects D184. The module doc of `crates/leteo-helper/src/lib.rs` still shows
the launch as `pkexec /usr/lib/leteo/leteo-helper`, because changing
`crates/leteo-helper/` needs its own approval (spec §6, D172). For the helper's
side of the contract it is still accurate: the helper receives no arguments and
refuses any (D46). The authoritative launch argv is `PKEXEC` plus `PKEXEC_ARGS`
in `crates/leteo-core/src/domain/gate.rs`. Bringing the helper's doc in line is
left to a separately approved helper change. The rest of D184 stands.

## 2026-10-15 — D187: a Gate whose helper is missing never waits (amends D175, D176, D183)

Amends the spec's AC2 and AC5 for the degraded flow, and the wait D175 and D183
kept for it. When the probe is false, in the AppImage or with `pkexec`, the
helper or its policy file missing, `run_gated` ends the Gate `gate-skipped`
(`helper-missing`) at once. It opens no `GateWait`, sends no
`RunEvent::GateWaiting` and launches nothing, and the Run goes on to the next
Step. A Plan of `[user, gate, user, gate, user]` now runs to its end unattended,
both Gates skipped as `helper-missing`.

Under D175 such a Gate opened a wait, showed a card with **Skip** only, and held
the Run at "Waiting on you" until the user pressed it, once per Gate. A choice
with one option is not a decision, and the user-level Steps after the first Gate
did not run until the user came back. The brief asks only that each gated Step
show "needs the installed package" while user-level Steps still run.

What follows from it:

- `GateWaiting` is sent only for a Gate whose helper is installed, so it no
  longer carries `helper_installed`, and the webview's `gate-waiting` event and
  waiting state lose `helperInstalled`. `GateWait::begin_wait` takes only the
  Step, and `answer_gate` no longer refuses Authenticate for a missing helper,
  since no such wait opens; the rest of D176 stands.
- The helper-missing Gate card is gone. The Step's row goes from Queued to
  Skipped with "needs the installed package" (D177), the Review sheet's dry run
  already labels it before the Run starts (D175), and nothing is announced for it
  (DESIGN.md, Departure 39).

Rejected:

- **Keeping the wait and the Skip-only card**, as D175 had it: above.
- **Sending `GateWaiting`, or a new event, for the skipped Gate** only so a card
  could explain it. The row's detail and the dry run already say why, and an
  event no card waits on would be one more state for the webview to clear.

## 2026-10-09 — D188: CategoryScreen holds the state ladder every Category screen shares

The Header, the no-Volume, no-Scan, scanning and stale states, the "Not
measured" and detector-error lists, the empty state and the table moved out of
`BuildArtifacts.tsx` into `src/components/CategoryScreen.tsx`. Build artifacts,
Package caches, Containers and System & apps each pass their Category's rail
id, copy and row rules (badge, group key, flag, unavailable reason) as props.
Containers adds its readings and Docker error through `renderExtra` and
`renderErrors`. The rules must be stable, so each screen defines them at module
level.

Rejected:

- **Copying the ladder into each screen**, four copies of the same states that
  would drift the first time one of them changed.
- **A higher-order component**, which hides the props a screen supplies behind
  a wrapper and reads worse in tests than one component taking plain props.

## 2026-10-09 — D189: a gated row shows its command and says it cannot run yet

A gated Item keeps its row. Its badge carries an amber lock with "Gated" as its
accessible text, and its line in Will run shows a lock in place of `$`. When
any listed line is gated, Will run adds a note that gated Steps are not
available yet, as RunView says of a gated Step (D134). The command is the one
core gives the Item, shown verbatim; the screen builds no `pkexec` line of its
own, since the helper is M3's work (D12).

Rejected:

- **Hiding gated Items**, which would leave space the Scan measured out of the
  screen and hide that freeing it needs admin rights.
- **Building a `pkexec` line in the UI**, a command the user would read but the
  Run would never run, and one written outside core.

## 2026-10-09 — D190: shared paths and rustup toolchains cannot be selected

An Item cannot be selected when its path is also the path of another Item
anywhere in the Scan report, across all Categories. `ambiguousPaths` in
`src/state/categoryTable.ts` mirrors `ScanResult::ids_of`, which refuses such a
path (D129). Today this blocks the Docker ToolCommand rows, which all sit at
`/var/lib/docker`; a lone gated Docker prune is the only Item at its path, so
it can be opted in. On Package caches, a `rustup-toolchain` Item cannot be
selected either, since `rustup` is not in `USER_PROGRAMS` (D59). Each row is
still shown with its command; its toggle is disabled with the reason read out,
and Select all leaves it out (D168). Both fixes, an identity per Item and
allowing `rustup toolchain uninstall`, are AGENTS.md §6 Gates waiting for
approval. DESIGN.md Departures 41 and 42 describe what the user sees.

Rejected:

- **Per-Item selection keys in TypeScript**, which the Plan cannot use: a Run
  is requested by Item path (D129), so the keys would need a backend change.
- **Selecting one path for several Items**, which ticks every Docker Item at
  once, amber volumes included, and makes the Plan refuse the selection.
- **Adding `rustup` to `USER_PROGRAMS` without approval**, a new deletion path.

## 2026-10-09 — D191: each Category screen names its own grouping

The Category table's middle Group by option and its fallback group take labels
from the screen. Package caches groups by **Tool** and Containers by **Kind**,
both on `item.label`; System & apps groups by **Section** on privilege, "Your
account" or "Needs admin rights". Build artifacts keeps **Project** and "No
project". The option's key stays `project` and the fallback's `no-project`, so
the table's logic is unchanged (DESIGN.md Departure 44).

Rejected:

- **Grouping by detector id**, an internal name the user never sees.
- **A hard-coded "Project" label**, which is wrong on every screen but Build
  artifacts.

## 2026-10-09 — D192: the Overview card and the seed skip shared paths too

The Overview card applies the shared-path rule of D190. A path another Item of
the Scan also has is left out of the card's toggle set, so the Docker card,
whose emerald and amber Items all sit at `/var/lib/docker`, shows no toggle;
switching any card on selects only the Items in its set. Switching a card off
still clears every emerald Item of it, so a shared path selected before can be
cleared. `seedSelection` leaves a shared path out as well, even for a
preselected emerald Item. Without this, ticking the Docker card selected the
data root, and since selection is keyed by path (D97), Containers showed the
amber prunes, volumes included, as opted in and listed them under Will run.
DESIGN.md Departure 41 says the same.

Rejected:

- **Keeping the card toggle as it was**, which opts amber Items in for the
  user, against AGENTS.md §2.
- **Clearing only the toggle set on off**, which would leave a shared path
  selected earlier with no way to clear it from the card.

## 2026-10-09 — D193: a selected row that cannot be selected can be cleared

A Category row that cannot be selected, protected or with an unavailable reason
(D190), can never be ticked, but if its path is already selected it can be
cleared from the same screen. Its toggle stays enabled and focusable while it is
selected, a click or Enter/Space only clears it, and it disables again once
cleared. Select all still ticks only the selectable emerald rows; when it
clears, it also clears the listed emerald rows that are selected but cannot be
selected, as it did before D190. This answers the spec's Open Question 4: a
shared Docker path selected from the Overview before D192, or carried over from
an earlier Scan, showed its rows ticked, amber volumes included, and listed
their prunes under Will run, with no way to clear them on any Category screen.
Will run still lists the selection as it is (DESIGN.md, the Category screen
ladder).

Rejected:

- **Keeping such rows disabled**, mirroring protected rows, which leaves a
  stale selection the user cannot remove from the screen that shows it.
- **Leaving unavailable rows out of Will run**, which hides what is selected
  instead of letting the user clear it.

## 2026-10-15 — D194: the Plan's `cargo` row requires the build-dir pin (amends D64, D93)

D93 added `--config build.build-dir="<path>"` to the `cargo-target` command,
but the `cargo` row of D64's allowlist still admitted only `--manifest-path`
and `--target-dir`. Every non-orphan Rust target was refused as an unlisted
program, so selecting one refused the whole Plan. The detector and the Plan were
each tested on their own; nothing ran a detector's command through the Plan.

The row now admits `--config` once and requires it. Its value must be exactly
`build.build-dir=` followed by the `--target-dir` value as a TOML basic string,
written by the same function the detector uses, so the two cannot drift. Any
other value, such as another path, another key or a config file, is refused, and
so is a `cargo clean` without the pin, since cargo would also remove a build dir
the user was never shown. A fixture test runs every `cargo-target` Item through
`Plan::from_selection`.

Rejected:

- **Admitting `--config` with any value.** A config file or a
  `build.build-dir` elsewhere would widen the removed tree past the path check,
  which is what D64 closes.
- **Dropping the pin from the detector.** It reopens the hole D93 closes.

## 2026-10-15 — D195: the generic CACHEDIR.TAG detector claims only under home (amends D35)

`Signature::CacheDirTag` claimed a tagged directory anywhere on the Volume. A
full Scan of `/` found the fontconfig caches that Flatpak runtimes ship, such
as `/var/lib/flatpak/runtime/<id>/<arch>/<branch>/<hash>/files/lib/fontconfig/cache`,
and `/var/lib/plocate`. Each became an emerald "Cache directory" Item with a
user-level `rm -rf --one-file-system --`. The Run failed on every file with
permission denied and freed nothing. Root would have been no better: a runtime
is a read-only, hard-linked deployment that nothing on the host regenerates, so
removing its cache damages it until `flatpak repair`. "Regenerates" was a false
safety claim.

`CacheDirTag` now matches only a directory under the home directory, compared
component by component. Outside home, a tagged directory belongs to the system
or to a package, and the system caches worth reclaiming have their own detectors
and helper ops (pacman, the journal, Flatpak). The walk descends into a refused
directory unclaimed, as D35 does for a protected root. `NamedTag` and
`ConfiguredTargetDir` are unchanged: they need a cargo tag, and a Rust project
on another Volume must still be claimed.

The cost is that a user's own tagged cache on another Volume, such as
`/mnt/data/cache`, is no longer offered. That stays the case until a Scan
records ownership and a detector can refuse a directory the user does not own,
whatever its path.

Rejected:

- **A gated Step that removes the path as root.** The helper never takes a
  path (D10), and root would damage the runtime.
- **Refusing only `/var/lib/flatpak`.** Every system path that ships a tag
  would need its own entry, and the next one would be missed.

## 2026-10-15 — D196: an excluded path hides what is at or under it from every Scan

`Settings::excluded_paths` lists paths a Scan never measures. Matching is
`is_excluded(path, list)`: the path equals an entry or lies under it, compared
component by component, so `/home/u/workbench` is not under `/home/u/work`. A
path that only holds an entry is not excluded; excluding `/home/u/work` must not
hide `/home/u`. That is the opposite of the protected rule's "holds" arm (D137),
so the two predicates stay separate. The check is lexical and lives in core.

The rule covers every way a Scan finds bytes: a walk root at or under an entry is
not walked, by the Scan or a rescan; a child whose path is an entry is dropped by
the walker before it is counted, queued or listed; and a probe's Items at or under
an entry are dropped, with its readings too when the path it `claims` is
excluded. The walker holds the entries in an `exclude` set kept apart from
`skip`: `skip` holds only mounts, and only `skip` becomes the
`ScanResult::mount_points` the Plan uses. A rescan reads excluded paths from its
own settings load, never from the Scan.

An entry is normalised like a protected path, then refused when it is empty,
relative (`~` is not expanded), holds `..`, is `/` itself ("excluding / would skip
the whole Volume") or is already listed. It need not exist, since excluding a path
that is not there yet does no harm. A stored entry is checked on load like a
protected one (D144): empty, relative or holding `..` is
`SettingsStoreError::Invalid`, and duplicates collapse.

Rejected:

- **Reusing `is_protected` or `protecting_entry`**, whose "holds" arm would
  exclude every parent of an entry, up to the Volume's mount.
- **Adding entries to `skip`**, which would put them in the Plan's mount points
  and let a Plan treat an excluded directory as a filesystem boundary.
- **A `starts_with` scan per walked entry**, a linear cost on every child where
  an exact set lookup per child is enough, since roots are filtered separately.
- **Requiring the path to exist**, as a protected path must: an exclusion that
  is missing protects nothing and costs nothing.

## 2026-10-15 — D197: Settings stores the disabled detector ids, and a disabled detector is as if absent

`Settings::disabled_detectors` lists the ids that are off, so a detector added
later starts on. Setting one accepts a `REGISTRY` id or `cache-remainder`
(`detector_ids()`) and refuses any other as `{id} is not a detector`; an unknown
id already in the file is kept and ignored, not a load error.

Classification ignores a disabled detector exactly as if it were missing from
`REGISTRY` (`classify_enabled`, `walk::visit_enabled`). A lower-ranked enabled
detector may claim the directory, and enabled detectors may claim inside it, for
example a `CACHEDIR.TAG` directory under a disabled `cargo-target`. The registry
stays `&'static` and its order unchanged (D29). A directory that the full
registry would give to a disabled detector (`claimed_by_disabled`) is never
offered as a `~/.cache` remainder entry, so turning `thumbnails` off does not
turn `~/.cache/thumbnails` into a remainder Item; bytes nothing enabled claims
count in `unclaimedBytes`. `report()` emits no `CategoryResult` for a disabled
id. With `cache-remainder` disabled, no `~/.cache` entry becomes a remainder
entry and its row is left out too, and a disabled probe
detector such as `docker` is not run. A rescan of a disabled id is refused with
`{id} is turned off in Settings`, and reads the set from its own settings load.

Rejected:

- **Storing the enabled ids**, which would leave every detector added later off
  until the user found it.
- **A filtered or leaked copy of `REGISTRY` per Scan**, which changes the
  registry's type for one setting when a set passed beside it is enough.
- **Leaving the whole subtree of a disabled detector strictly unclaimed**, which
  needs a sized-but-not-classified owner in the walker; the spec's open question
  1 chose the smaller rule.
- **Letting the remainder re-offer a disabled detector's directory**, which
  would bring back, as a `cache-remainder` Item, the space the user turned off.

## 2026-10-15 — D198: an ignored Volume is not listed and not scanned, but its mounts stay in `skip`

`Settings::ignored_volumes` holds Volume UUIDs. The webview leaves an ignored
Volume out of the Volume picker, falling back to the Volume holding home, then
the first, and shows "Every Volume is ignored" when nothing is left. `run_scan`
refuses an ignored UUID with `the Volume {id} is ignored in Settings` before it
detects Volumes. Nothing else filters: `volumes::detect()`, `list_volumes` and
`scan_target` see every Volume, so a Scan of `/` still puts an ignored `/home`
Volume's mounts in `skip` and never crosses into it. A rescan is not refused,
since it only reruns a Scan already held. A UUID need not be mounted, so the
Settings panel lists an ignored Volume that is gone and it can still be
un-ignored.

Rejected:

- **Filtering in `volumes::detect()` or `scan_target`**, which would drop the
  ignored Volume's mounts from `skip` and let a Scan walk into it, against
  AGENTS.md §2's `-xdev` rule.
- **Hiding it only in the picker**, which leaves `start_scan` scanning a Volume
  the user asked to ignore.
- **Requiring the Volume to be mounted to change it**, which would strand an
  ignored UUID once its disk is unplugged.

## 2026-10-15 — D199: the webview mirrors pre-selection, judged at the Scan's `scannedAt`

`preselectedAt(item, now, staleAfterDays)` in `src/lib/scan.ts` copies core's
`preselected` rule (D16, D23) exactly: amber never, orphaned always, otherwise
only an Item unused for strictly more than the threshold, and `unknown` staleness
never. A table-driven test in `domain/preselect.rs` and one in `src/lib/scan.test.ts`
run the same rows, and each function's doc names the other. `now` is the
report's `scannedAt`, never `Date.now()`, so a re-applied threshold gives what
that Scan would have reported with it. A protected Item is never pre-selected.
The webview applies it when the threshold changes and when a cached Scan loads,
using the `staleAfterDays` `load_cached_scan` now returns rather than the flags
stored in the file. `isScanItem` requires `orphaned` and `staleness`, so a cached
report without them is discarded.

Rejected:

- **Rescanning on a threshold change**, which walks the Volume again to change a
  flag the webview can recompute.
- **A backend command that recomputes the flags**, which round-trips the whole
  report for a pure rule.
- **Judging at `Date.now()`**, which would make the held Scan's ticks drift with
  the clock and disagree with what the Scan reported.

## 2026-10-15 — D200: a threshold change re-seeds only the Items whose flag flipped

When `preselected` is recomputed on a held Scan, `reseedSelectionDelta` touches
only the Items whose flag changed, matched by Category result id and path. One
that turns on is added under `seedSelection`'s filters, so never amber, protected
or a shared path (D192); one that turns off is removed. Every other Item keeps
the user's choice. A fresh Scan or a cached load still seeds in full.

Rejected:

- **A full re-seed**, which would undo every tick and untick the user made on
  the held Scan.
- **Leaving the selection alone**, which would show a new pre-selection the
  ticks do not follow.

## 2026-10-15 — D201: pre-selection staleness is 1 to 3650 days and Scan cache age 1 to 8760 hours

`set_stale_after_days` refuses a value outside 1 to 3650 and
`set_scan_stale_after_hours` one outside 1 to 8760, with "type a number of days
from 1 to 3650" and "type a number of hours from 1 to 8760". The webview checks
the same bounds before it writes. A stored out-of-range value is not checked on
load, so a hand-edited file keeps loading. Both thresholds apply to the held
Scan at once: the days through D199, the hours by publishing the new
`staleAfterSecs`. Scan cache age only decides when a cached Scan reads as stale;
it never reuses a Scan in place of walking.

Rejected:

- **Allowing 0**, which would make every Item stale, or every cached Scan stale,
  at once.
- **No ceiling**, which lets a slip of the keyboard turn a threshold off for
  good.
- **Checking stored values on load**, which would fail a file that loads today.

## 2026-10-15 — D202: an Agent checkout root starts with `/` or `~/` and uses `*` only as a whole component

`add_agent_checkout_root` trims and normalises an entry (so `~/` is stored as
`~`), then refuses it, in this order, as empty, not starting with `/` or `~/` (a
bare `~` included), holding `..`, using `*` other than as a whole component
(`foo*` and `**` refused) or already listed. `~/`
is allowed here, unlike a protected path, because roots are patterns matched
against the home directory, not paths a Run touches. The list may become empty
and the default `~/Projects/Agentic/projects/*/repos/*` (D22) can be removed.
Stored roots are not checked on load.

Rejected:

- **Refusing `~/`**, as protected paths do, which would refuse the default root.
- **Accepting partial wildcards**, which `matches_root` reads as literal
  names, so the root would match only a directory called `foo*`, silently.
- **Checking stored roots on load**, which would fail a hand-edited file that
  loads today.

## 2026-10-15 — D203: an excluded entry stays in its parent's evidence (amends D196)

An exclusion only removes bytes and Items; it never changes how the parent is
classified. The walker still lists an excluded child in its parent's
`DirEvidence::entries`, and may stat it, or read it when it is a marker the
evidence wants (a `CACHEDIR.TAG`, a `.git`'s reflog), but never counts or
queues it. This replaces D196's "before it is counted, queued or listed": with
`<proj>/.git` excluded, the project lost its `repo_root`, which changed its
Items' ownership, staleness and pre-selection, and the D35 guard no longer
refused a tag-driven claim of the repo root. A rescan, whose evidence never
drops a child, classified the same directory differently.

Rejected: **dropping the entry from the evidence**, as D196 first did, for the
reasons above.

## 2026-10-15 — D204: a stored `/` excluded path fails the load, and `/` or `~` is never an agent checkout root (amends D196, D202)

A stored excluded entry that normalises to `/` (`/`, `//`, `/.`) now fails the
load as `SettingsStoreError::Invalid` with `ExcludedPathError::StoredRoot`
("excluded path / would skip the whole Volume"), as the other stored-entry
errors do (D139). D196 refused `/` only on add, so a hand-edited `/` dropped
every walk root and the Scan completed with 0 bytes and no error.

`add_agent_checkout_root` now refuses an entry that normalises to `/` or `~`
with `AgentRootError::WholeTree` ("a checkout root must name a folder below / or
~"), checked right after the prefix and mirrored by `validateAgentCheckoutRoot`.
D202 accepted `~/` and stored it as `~`, which marked all of home as an agent
checkout, so `node_modules` claimed inside any dot-directory under home. Stored
roots are still not checked on load; `is_agent_checkout` instead skips a stored
root that normalises to `/` or `~`, so a hand-edited file keeps loading but
marks nothing through that entry.

Rejected:

- **Ignoring a stored `/` excluded path**, which would quietly drop part of
  what the user wrote; failing closed matches the other stored entries.
- **Failing the load on a stored `/` or `~` root**, which would break a file
  that loads today (D202's reason for not checking roots on load).

## 2026-10-15 — D205: a rescan of a Category the held Scan has no row for is refused before it walks (amends D197)

A detector that was off when the Scan ran has no row in its report, so a rescan
after turning it back on had nowhere to put its result: it walked every root and
only then failed in `replace_category` with "unknown Category: {id}". `rescan`
now checks the held report for a row with `id` right after the disabled check,
before any root is classified or walked, and refuses with
`ScanError::CategoryNotInScan`: "{id} was off when this Scan ran; run a new Scan
to include it".

A known limit stays: a rescan reads fresh settings (D197) but leaves
`unclaimedBytes` as the Scan measured it (D82), so under changed detector
settings it can leave bytes counted nowhere. If the Scan ran with `cargo-target`
off, `proj/target` became a `cachedir-tag` Item; once `cargo-target` is back on,
a rescan of `cachedir-tag` no longer wins `target`, so the Item vanishes, and its
bytes are in no Category and not in `unclaimedBytes` until the next Scan.

Rejected:

- **Adding the missing row on rescan**, which would put a Category in the report
  that the Scan's walk never classified for, beside an `unclaimedBytes` that
  still counts its bytes.
- **Recomputing `unclaimedBytes` on rescan**, which D82 rejected.

## 2026-10-15 — D206: a probe's readings are kept when only part of its tree is excluded (amends D196)

`run_probe` drops a probe's Items at or under an excluded path, but clears its
readings only when the path the probe `claims` is itself excluded. Readings are
totals the tool prints, such as `docker system df`'s per-type sizes, with no path
to test, so with only `/var/lib/docker/volumes` excluded they still count the
space under it. This is a known limit: the readings over-report an excluded
subtree until the probe's whole claimed root is excluded.

Rejected: **clearing readings whenever any excluded path lies under the claimed
root**, which would hide every Docker total for one excluded volume directory.

## 2026-10-15 — D207: an audit entry links to the Run whose time window holds it

History's Privileged actions panel links each audit entry to a Run in the
webview, with `runOf` in `src/lib/audit.ts`: the Run whose window holds the
entry's `timestamp`, `startedAt <= timestamp <= endedAt`, inclusive at both ends.
Of several, the shortest window wins, then the later `startedAt`, so a short Run
nested inside a long one keeps its own entries. An entry outside every window
reads "No matching Run". A Run window with no entry is normal and flags nothing:
most Runs have no Gate.

The audit log is system-wide, so an entry another user's helper run, or another
app instance's, wrote inside a Run's window links to that Run. The entry shows
its `pkexecUid`, which is how the user can tell. That uid is what pkexec
reported: attribution, not authentication.

Rejected:

- **Linking only when the Run had a gated Step and the uid matches the app's**,
  which needs a new command, since the webview does not know its uid today.
- **Recording a Run id in the audit line**, which would change the helper's line
  format and what it trusts from its caller.
- **Linking in Rust**, which would put a display rule behind the IPC that the
  webview can apply to the two lists it already holds.

## 2026-10-15 — D208: the audit log reader skips lines it cannot read, and never logs their content

`src-tauri/src/adapters/audit_log.rs` reads the helper's audit log as
`run_history` reads the Run history (D149): line by line, a whitespace-only line
passed over, and a line that is not JSON, is torn, lacks one of the ten keys,
holds a wrong type or has a `result` other than `ok`, `failed` or `refused`
skipped and counted, never an error. Any skipped line is logged once as
`[leteo] audit log <path>: <n> unreadable line(s) skipped`, never with its
content: argv, args and reasons stay in the file. Unknown extra keys are ignored,
so an additive helper change does not blank the list. `args` is kept as compact
JSON text, or verbatim when the helper wrote it as a truncated string. A missing
file is an empty list; any other open or read error is the command's error.

Rejected: **failing the whole read on one bad line**, which would let one torn
line, from a full disk or a crash mid-append, hide every privileged action.

## 2026-10-15 — D209: the rotated audit log is read before the current one

`audit_log::list` reads `audit.jsonl.1`, then `audit.jsonl`, then returns every
entry newest first by `timestamp`; on an equal timestamp the line read later
comes first. The helper may rotate between the two reads, renaming the current
file over `.1` and starting a new one. In this order the old `.1` has already
been read, and the second read sees only the lines written after the rotation,
so the lines that were renamed are missing from this one view, but no line is
ever shown twice. History reads the log again each time it opens.

Rejected: **reading the current file first**, which on a rotation between the
reads shows its lines twice, once from each file.

## 2026-10-15 — D210: the audit log path is fixed in leteo-core, never taken over IPC

`AUDIT_LOG` (`/var/log/leteo/audit.jsonl`) and `AUDIT_LOG_ROTATED` are `pub
const`s in `leteo-core`'s `domain/gate.rs`, beside the helper's other fixed
paths. `list_privileged_actions` takes no argument and passes them to
`audit_log::list`; only the adapter takes paths, so its tests can use temp
files. A path argument would let any script in the webview read any file the
user can. A helper test fails if its own `AUDIT_DIR` and file names stop
matching the two constants, so the reader cannot drift from the writer.
`src-tauri` still does not depend on `leteo-helper`. The read needs no
capability: it is the app's own command and the file is read in Rust.

Rejected:

- **A path argument**, for the arbitrary-read reason above.
- **`@tauri-apps/plugin-fs`**, a new dependency and a capability change for one
  read-only file.

## 2026-10-15 — D211: total freed is the signed sum of every measured Run

History's header reads `N Runs since <oldest start> · <total> freed`. The total
is the sum of `gainedBytes` over **every** recorded Run, not only the ones the
chart draws, negatives included, shown signed as the Freed column shows a Run
(`+301 GB`, `−1.2 GB`). A Run whose `gainedBytes` is `null` adds nothing and is
never summed as `0`; the chart's summary counts the drawn ones that were not
measured instead ("2 not measured"). `trendOf` in `src/state/trend.ts` computes
it once for the header and the chart.

Rejected:

- **Clamping negatives to 0**, which would over-report what Leteo freed: a Run
  during which the Volume lost space is part of the record.
- **Summing deleted bytes**, which is what was removed, not what came back
  (the Reconciliation's point).

## 2026-10-15 — D212: the trend chart draws the newest 12 Runs

The chart draws at most `TREND_MAX_RUNS` = 12 Runs, the newest, oldest left to
right, with a fixed bar width, and its summary says "last 12 of N Runs" when
there are more. The Runs table below stays the full view, and the header's total
still covers every Run (D211). This feeds OPEN_QUESTIONS §12: the chart needs
only recent Runs, but the total needs every Run's `gainedBytes`, so a history
that reads only the newest Runs would have to keep a running total.

Rejected:

- **Shrinking bars to fit every Run**, which makes bars too thin to read or
  hover after a few dozen Runs.
- **A scrolling or paged chart**, which duplicates the table.

## 2026-10-16 — D213: the pacman cache is a Probe whose `find` listing sizes it (amends D103, D105)

`detectors/pacman_cache.rs` is a `Signature::Probe` detector, `pacman-cache`,
that claims `/var/cache/pacman/pkg`, so it runs only on the Volume holding it
(D105). Its probe is a fixed argv, `/usr/bin/find /var/cache/pacman/pkg -xdev
-mindepth 1 -maxdepth 1 -type f -printf '%f\t%b\n'`, with no shell, no `-L` and
no `-follow`: one level, on one filesystem, symlinks not followed (AGENTS §2).
Each line is a file name and its 512-byte blocks, the walker's own measure.

`read` returns one Package caches Item at the cache, emerald, whenever the walk
claimed it, and none otherwise. When `adapters::pacman::listing` parses the
output, the Item's size is `reclaimable`: the files are grouped by package
`(name, arch)`, the newest version of each group is kept by alpm's version
order (`vercmp`: epoch, then pkgver segments, then pkgrel, never string order),
and the blocks of every older version and of its `.sig` count. A `.part`
download or a name that is not a package file counts as kept. A malformed line,
a non-zero exit, any other failure or a missing `find` keeps the walk's size of
the whole directory, with a note saying the file names could not be read and
that less is usually freed. A failed probe is said on the Item, never as the
Category's `error`. Every Item is the Gate `PaccacheTrim { keep: 1,
keep_uninstalled: 0 }` (D27).

Rejected:

- **A `KnownPath` detector**, which can only ever show the whole directory: the
  engine sets a walked Item's size to its whole subtree.
- **Per-file sizes in `DirEvidence` and a sizing hook on `Detector`**, which
  touches every detector, the walker and the engine for one detector's need.

## 2026-10-16 — D214: a Probe's `read` receives the Scan's `HostContext` (amends D103)

`Signature::Probe::read` is now `fn(ProbeRun<'_>, Vec<(Item, bool)>,
&HostContext) -> Findings`. `run_probe` in `src-tauri` passes the same
`HostContext` the walk uses, built from `PATH`, and adds no logic. The pacman
cache detector reads `host.has_command("paccache")` from it (D215); `docker`
ignores it.

Rejected:

- **A second probe for `paccache`**, which spawns a process to learn what
  `HostContext.commands` already holds.
- **Deciding in the engine** that a tool is missing, which is business logic in
  `src-tauri` and breaks the hexagon.

## 2026-10-16 — D215: `Item.unavailable` marks an Item that cannot be selected, and the Plan refuses it

`Item` gains `unavailable: Option<&'static str>`: why the Item cannot be
selected, such as a missing tool, or `None`. `Claim::item` sets `None`; only a
Probe's `read` sets it. On a host without `paccache`, the pacman cache Item's is
"paccache is not installed. Install pacman-contrib to trim the pacman cache."
The Item is still listed with its size and command, so the user sees the space
and how to free it.

It is enforced three times:

- `category_result` never pre-selects such an Item, even an orphaned emerald one
  that D16 would tick.
- `Plan::from_selection` refuses a selection holding one with
  `PlanError::Unavailable { item }`, checked after the non-UTF-8 path check and
  before the op and argv checks. Its message, `Item <id> cannot be selected`,
  does not carry the reason. Without it a Gate would launch the helper only to
  fail on a missing `/usr/bin/paccache`.
- In the webview, `isSelectable` in `src/state/selection.ts` excludes it, so the
  seed and Select all never tick it; a selected one can still be cleared (D193).
  `CategoryTable` takes `item.unavailable` before the screen's own reason and
  reads it out on the disabled toggle, as D190 does for rustup.

`ScanItem` flattens `Item`, so `SCAN_CACHE_SCHEMA_VERSION` is 3 and a cached
Scan of version 2 is discarded, not migrated.

Rejected:

- **A rule keyed on the detector id in the webview**, as rustup's is (D190): the
  selection arrives by path (D97), and an emerald row would be ticked by Select
  all unless core said so.
- **Leaving the Item out of the Scan**, which hides the space and the hint.

## 2026-10-16 — D216: paru and yay caches are removed with `rm` on the exact path

`detectors/paru.rs` claims `~/.cache/paru/clone` and `detectors/yay.rs` claims
`~/.cache/yay`, each a `KnownPath` Package caches Item that regenerates, cleaned
by `CleanMethod::RemoveTree` on exactly the claimed path:
`rm -rf --one-file-system -- <path>`. That is the existing `rm` allowlist row,
with its remove-path refusals, so no `USER_PROGRAMS` row is added and no
`paru` or `yay` argv appears in any clean method. Both are never orphaned with
Unknown staleness, so neither starts ticked (D16). Both sit before
`cachedir_tag` in `REGISTRY`.

There is no compliant tool command: `paru -Sc` and `yay -Sc` prompt, then run
`pacman -Sc` through `sudo`, and `--noconfirm` answers the prompts but keeps the
sudo, which AGENTS §2 forbids. **These flags were not checked against paru(8)
or yay(8) in this session**: there was no Arch host, man page or network, so the
claim is from prior knowledge. `rm` is correct either way; a non-interactive
flag that never runs sudo would still need its own `USER_PROGRAMS` row, a Gate.

Claiming these paths moves bytes between screens (D38): `~/.cache/yay` leaves
the `~/.cache` remainder and moves from System & apps to Package caches, and
`~/.cache/paru` holds a claimed Item, so it leaves the remainder whole, and
paru's other subdirectories are no longer offered, as with `mozilla/` around
`cache2`.

Rejected:

- **`paru -Sc --noconfirm` or `yay -Sc --noconfirm`**, which escalate through
  sudo.
- **Pre-selecting them when paru or yay is no longer installed**, as the
  canvas's "Orphaned" row suggests; it is not asked for and is left open.

## 2026-10-16 — D217: the pacman cache estimate ignores the `-ruk0` pass, and the Reconciliation corrects it

The trim runs two passes (D27): `-r -k 1` keeps the newest version of each
package, and `-r -u -k 0` removes every cached version of uninstalled packages.
The Item's size counts only what the first pass removes, since file names cannot
tell which packages are installed. Grouping by `(name, arch)` and counting
`.sig` files with their package are not checked against pacman-contrib's
`paccache` source. So the Gate's deleted figure, its Items' scanned size
(D135), is an estimate, and the Reconciliation's measured freed figure is what
the Run actually reclaimed. The whole-directory note promises no exact figure.

The command shown is `CleanMethod::display()`, both passes joined:
`/usr/bin/paccache -r -k 1 && /usr/bin/paccache -r -u -k 0`, equal to
`commands()` joined by ` && `. It only starts with `PrivilegedOp::command()`,
which is the first argv. Its tests assert that equality and that prefix, and
`ScanItem.command` is the same string.

Rejected:

- **Showing `command()` alone**, which hides the second pass, so what is shown
  would not be what runs (AGENTS §2).
- **The canvas's `paccache -rk1 && paccache -ruk0`**, which is not the argv the
  helper runs.
- **Estimating the second pass**, which needs a pacman query the Scan does not
  make.

## 2026-10-16 — D218: Zen Browser's cache is its own detector

Zen, a Firefox fork, keeps each profile's disk cache at
`~/.cache/zen/<profile>/cache2`, with no `firefox/` level, so the Firefox
pattern missed it and the whole `~/.cache/zen` fell to the remainder (D38) as an
amber "Cache entry" — profile directory and `startupCache` included, and with no
warning that a running Zen keeps writing to it, which made its Step fail with
"Directory not empty". The `zen` detector claims `~/.cache/zen/*/cache2` only,
emerald like Firefox's, labelled "Zen cache", with the note "Close Zen first.".

Rejected:

- **Adding the pattern to `firefox`**, which would show "Close Firefox first."
  on a Zen row: a detector's note is one constant.
- **A generic "Browser cache" label for every Gecko fork**, as `chromium` does,
  which means renaming Firefox's label and note for a fork with one path.

## 2026-10-16 — D219: a compressed btrfs Volume says Deleted is the uncompressed size

A Scan sizes Items from `st_blocks`, which btrfs reports **uncompressed**. On a
Volume mounted with `compress` or `compress-force`, Deleted can therefore exceed
what the files held on disk, and Not yet returned (`deleted − gained`) counts the
difference as space still to come. It never comes: a Run of Rust `target/` trees
on `compress=zstd:3`, with no snapshot, reported Deleted 162 GB, Free space gained
+46 GB and Not yet returned 116 GB, and free space never moved again.

The Reconciliation now explains this instead of measuring it.
`Reconciliation::may_be_compressed` (`mayBeCompressed`) is true when the Volume is
btrfs and a mount at one of the targets the Run read with `df` (D138), the
fallback first mount included, carries a compression option. The pure
`compresses` in `domain/reconciliation.rs` reads a mount's options: the last
`compress` or `compress-force` option decides, bare or with a value
(`compress=zstd:3`), and a value starting `no` turns it off, as btrfs parses it.
`may_be_compressed(volume, targets)` applies it; `start_reading` passes the result
to `reconcile` beside `may_still_be_settling`. The options are those the Scan
recorded with the Volume (D40), from `findmnt`'s `OPTIONS`, which include btrfs's
superblock options. The arithmetic is unchanged: the flag only says how to read it.

The Run screen adds a cyan line under the Reconciliation bar, after the settling
one, and the bar's `aria-label` a matching clause. History adds a cyan hint under
the Run's Steps, as it does for `mayStillBeSettling`. Deleted, Free space gained
and Not yet returned keep their labels, numbers and colours.

`RUN_HISTORY_SCHEMA_VERSION` stays 1, as in D177: the field is
`#[serde(default)]`, so every record written before it reads as `false`, and an
older build ignores the field it does not know. This amends D148's "bumped
whenever the serialised shape changes" for a field added with a default.

Known gap: compression can also be set per file or directory (`chattr +c`,
`btrfs property set … compression`) on a Volume mounted without the option, and
an option added after the data was written does not compress it. The flag
follows the mount options only, so it can miss the first case and over-warn in
the second; the copy says "may".

Rejected:

- **Measuring the compressed size**, as `compsize` does: it needs
  `BTRFS_IOC_TREE_SEARCH`, which is root-only, so every Scan would become a Gate
  (or run through the helper) to size what is only a hint.
- **Relabelling Deleted** ("Deleted (uncompressed)") or computing it from
  another source: Deleted is the Scan's size the user approved in the Plan, and
  the Run screen, History and the trend must keep showing the same figure.
- **Recolouring or renaming Not yet returned when compressed**: the gap can
  still hold space pinned by snapshots or waiting on a commit, and the flag cannot
  split it, so the figure stays as measured and the hint says what part may be.
- **Bumping the schema version**, which would drop every Run recorded so far
  for a field that defaults safely.

## 2026-10-16 — D220: orphan packages are one `pacman -Qdti` probe, one Item per package

The pacman-orphans detector probes `/usr/bin/pacman -Qdti`: the `-Qi` block of
every orphan, so one command gives both the names `pacman -Qdtq` lists and each
package's `Installed Size`. A probe has one static argv, and `-Qi <names>` needs
the names first. pacman exits 1 with nothing on stderr when there are no orphans;
`read` treats that as an empty result, not an error.

Each orphan is its own Item, amber and never pre-selected, since an orphan may be
an optional dependency kept on purpose. Each is removed by its own gated
`RemoveOrphans { packages: [name] }`, shown as `/usr/bin/pacman -Rn --noconfirm --
<name>` (D34, Departure 15: `-Rn`, not the request's `-Rns`). Selection is keyed by
path (D97), so each Item is listed at the package's local database entry,
`/var/lib/pacman/local/<name>-<version>`, which names it and is never removed
directly. The detector claims `/var/lib/pacman/local` to tie the probe to its Volume
(D105); the walked directory is dropped, and its own clean names no package, so a
Plan refuses it as an invalid op.

The `-Qi` labels are translated under a non-English locale. The name and version
are read by position, the first two fields pacman prints; the size is read from the
English `Installed Size` label only, and a block without it lists the package at an
incomplete size of 0 rather than failing. The probe does not set `LC_ALL=C`; that
is an engine change left for later. Selecting N orphans gives N gated Steps, one
polkit approval each, since the Plan merges privileged Items only when their
commands are equal. The fixtures were written by hand in pacman's format: neither
pacman nor flatpak was available where they were made.

Rejected:

- **Two probes, `-Qdtq` then `-Qi <names>`**, which needs a probe whose argv is built
  from another's output: an engine change for no gain, since `-Qdti` prints the same
  blocks.
- **Listing every orphan at `/var/lib/pacman/local`**, which shares one path, so no
  orphan could be selected alone (Departure 41).

## 2026-10-16 — D221: unused Flatpak runtimes are one unsized Item per installation

Only flatpak knows which runtimes no installed app needs, and `flatpak uninstall
--unused` has no dry run that could be verified here. No probe ever runs
`flatpak uninstall`: without `-y` it prompts, and what it does on a closed stdin is
not something to rely on. So the probes are `flatpak list --user|--system --runtime
--columns=application,branch,size`, and when an installation has any runtime, one
emerald Item stands for its unused ones, listed at the installation's directory
(`~/.local/share/flatpak`, `/var/lib/flatpak`, which the detectors claim, D105) at
0 bytes and an incomplete size, as Docker's dangling images are. What it freed is
known from the Run's Reconciliation.

The user clean is `flatpak uninstall --user --unused -y`, as the feature asks, and
an exact `Tail::Empty` row of the Plan's allowlist, so `--delete-data`, a ref or
another installation cannot be added. The system clean is the existing gated
`FlatpakUninstallUnused` (`--system --unused --noninteractive`, D47). Both rows
regenerate: flatpak pulls a runtime again when an app needs it.

Rejected:

- **Estimating "unused" from the runtime column of `flatpak list --app`**, which
  misses extensions (`.GL.*`, `.Locale`), SDKs and pins, and an overestimate
  inflates "free after plan".
- **Sizing the Item at the sum of all runtimes**, which is what is installed, not
  what would go.

## 2026-10-16 — D222: tools run under `LC_ALL=C.UTF-8`, and `pacman -Qi` is read by label (amends D220)

pacman 7.1 prints `Installed From : <repo>` as the first field of every `-Qi` block,
before `Name`. D220 read the name and version by position, so on such a machine every
orphan was listed under its repository (`extra`, `multilib`, `cachyos-v3`) with its
real name as the version. The helper's `-Qdtq` re-check would have refused those
names, but the Plan still showed commands for packages that do not exist, and a
repository named like an installed orphan would have passed it.

`process::run`, which runs every probe and `findmnt`, `lsblk` and `df`, now sets
`LC_ALL=C.UTF-8` on the child, as the helper already sets `LC_ALL=C` (D10). glibc
reads `C.UTF-8` as the C locale, so `LANGUAGE` is ignored too: this was checked with
`LANGUAGE=fr`, which translates pacman's labels under `en_US.UTF-8` but not under
`LC_ALL=C.UTF-8`. Sizes also come out with a `.` decimal point. Unlike plain `C`, its character set
stays UTF-8.

`package_info` reads `Name`, `Version` and `Installed Size` by their English labels,
in any order. A block without `Name` or `Version`, as translated output would be, is
the Category's error, never a guess. The `pacman-qi.txt` fixture now has
`Installed From` lines on two of its three blocks, and the parser was also run
against a real pacman 7.1 `-Qdti` output of 53 orphans.

Rejected:

- **Positional reading that skips `Installed From`.** That label is untranslated
  even under `LANGUAGE=fr`, so skipping it by name would work today, but it ties
  the parser to pacman's field order, which has now changed once.
- **Setting the locale on the pacman probe only.** A probe has one static argv
  (D220). Running every read-only tool in one known locale is what the parsers
  assume anyway.

## 2026-10-16 — D223: the deb and rpm ship the root helper, its polkit policy and a tmpfiles entry

This crosses the §6 root Gate: the deb and rpm now install
`/usr/lib/leteo/leteo-helper`, root-owned with mode 0755, which runs as root through
`pkexec --disable-internal-agent` under the polkit action `com.stvcloud.leteo.helper`
(`allow_any` and `allow_inactive` no, `allow_active` `auth_admin_keep`, D11). The
`bundle.linux.deb` and `bundle.linux.rpm` `files` maps in `tauri.conf.json` install
it, `packaging/polkit/com.stvcloud.leteo.helper.policy` and
`packaging/tmpfiles/leteo.conf`. Shipping a root-run binary needs the user's
approval; this entry names the Gate and does not record that approval, which belongs
with the PR that ships it. On a deb or rpm install `helper_installed()` now finds the
helper, so a Gate asks polkit instead of ending `helper-missing`; the probe in
`gate.rs` is unchanged.

`tauri build` builds only the app crate, so build.yml's "Build root helper" step runs
`cargo build --release --locked -p leteo-helper` before "Build Tauri bundles", outside
its retry loop. `build.beforeBuildCommand` stays `npm run build`, so a local
`npx tauri build` needs the helper built first. "Validate polkit policy" runs
`xmllint --noout --nonet` on the policy: well-formedness only, since `--nonet` keeps
xmllint from fetching the DTD, so the action id, the defaults and the exec path are
asserted by `scripts/check-bundle.test.mjs` against `gate.rs` instead.

Neither package has a post-install script. `/var/log/leteo` is created by
systemd-tmpfiles at the next boot, or by the helper itself on its first run, which
already creates the directory root-owned with mode 0755 when it is missing.

Nothing is added to `bundle.linux.appimage`. Whether Tauri's AppImage bundler copies
the deb's data, and so the helper and policy, into the AppImage has not been checked
(Q3); if it does they are inert, because the probe refuses under `APPIMAGE`, so a Gate
there ends `gate-skipped` (`helper-missing`) either way.

build.yml's "Check deb and rpm contents" step runs `scripts/check-bundle.sh` on the
built packages: each must carry the three files, and the helper must be a regular
`root:root` file with mode 0755, since a helper anyone but root can write is a
privilege escalation through pkexec. Real packages exist only in build.yml, which
never runs on a PR, so `npm run checks` cannot run the script on them; it probes the
script with stub `dpkg-deb` and `rpm` tools instead, so a missing file, a wrong mode or
owner, a bad glob or a missing tool is shown to fail. Whether the bundler really
writes root and 0755 is proved only by the first build.yml run.

Rejected:

- **A post-install `systemd-tmpfiles --create`**, which is another code path run as
  root at install time and would need its own Gate; the helper creates the directory
  anyway.
- **An `org.freedesktop.policykit.exec.allow_gui` annotation**, which the helper does
  not need: it opens no window.
- **Building the helper inside the `tauri build` retry loop**, where a compile error
  would fail three times instead of once.
- **Loosening the `gate.rs` probe**, to accept a helper that is not root-owned, a
  symlink or the AppImage, to make a package pass: the probe is what keeps a Gate from
  launching a helper someone other than root could have replaced.

## 2026-10-16 — D224: the bundle check reads the deb's numeric owner 0/0 as root:root

`scripts/check-bundle.sh` (D223) required the deb listing to show the helper, the
policy and the tmpfiles entry as `root root`. `dpkg-deb -c` prints the owner as GNU
tar does: the uid/gid when the tar header carries no user or group name, and Tauri
writes the deb's data with deterministic headers, uid/gid 0 and no names, so the real
deb is expected to list `0/0`. The check would then fail every build.yml run before
the upload steps. So in the deb listing a user or group of exactly `0` is read as
`root`. uid and gid 0 are root, so nothing is loosened: `1000`, `00` or a root user
in a non-root group still fail. The rpm listing is left as it is, since
`FILEUSERNAME` and `FILEGROUPNAME` are names.

## 2026-10-16 — D225: beforeBuildCommand builds the root helper

This supersedes D223's "`build.beforeBuildCommand` stays `npm run build`, so a local
`npx tauri build` needs the helper built first". The deb and rpm `files` maps ship
`../target/release/leteo-helper` as it stands, so a hand-built bundle either failed or
quietly shipped a stale root helper from an earlier build. `build.beforeBuildCommand`
is now `npm run build && cargo build --release --locked -p leteo-helper`, so every
`tauri build` packages a helper built from the current tree. `-p` resolves from
anywhere in the workspace, so the command does not depend on the directory Tauri runs
it from. `scripts/check-bundle.test.mjs` asserts the value.

build.yml keeps its "Build root helper" step before "Build Tauri bundles": a helper
compile error still fails once, outside the retry loop, and the build that
`beforeBuildCommand` repeats inside the loop is an incremental no-op.

## 2026-10-16 — D226: the polkit policy is also checked with xmllint on every PR

D223 runs `xmllint --noout --nonet` on the policy in build.yml only, which has no PR
trigger, so a policy that does not parse was caught only after merge to main. polkitd
skips such a policy, and every Gate is then refused on the installed system. The
`gate.rs` agreement tests in `scripts/check-bundle.test.mjs` match substrings and pass
a file that is not well-formed. So pr-checks.yml's `rust` job now installs
`libxml2-utils` and runs the same "Validate polkit policy" step, and the test file
asserts that both workflows carry the command. build.yml's step is unchanged.

Rejected:

- **An xmllint gate in `scripts/checks.sh`**: xmllint is not a project dependency, and
  a gate that cannot run locally fails.
- **A hand-written well-formedness check in the probe**: a partial XML parser that
  xmllint already replaces in CI.

## 2026-10-19 — D227: AI model detectors — Hugging Face, Ollama and LM Studio

Downloaded models are the user's call: pulling one again can take hours, and only the
user knows which they still use. So every model Item is amber (`YourCall`) in Large
files & games and is never pre-selected, even when orphaned or stale. A test over the
registry pins that every Large files & games detector is `YourCall`.

- **Hugging Face**: one Item per repo directory of the hub cache
  (`models--*`, `datasets--*`, `spaces--*`), removed as one tree. A repo's blobs are
  never shared with another repo, and `huggingface-cli delete-cache` is interactive.
  Staleness is the mtime of the repo's `refs/` directory, which changes when a ref is
  created; rewriting `refs/main` in place does not touch it, so it may understate
  recent use. The cache lives under `$HF_HOME/hub` when the user set `HF_HOME`: the
  engine reads that variable, runs nothing, and passes the path as the `HF_HUB` tool
  path. The new `Signature::ToolPathChild` claims a direct child of that resolved path
  whose name `accept` takes, so `.locks/` and `version.txt` are never claimed. A rescan
  lists it as the pattern `<hub>/*`. `HF_HUB_CACHE` and `XDG_CACHE_HOME` are not read
  yet.
- **Ollama, user install**: a model is a manifest naming layers, and layers are blobs
  shared between models. So the probe reads `ollama list` and lists one Item per model,
  removed by `/usr/bin/ollama rm <model>`, which frees a layer only once no model uses
  it. No Item names a blob. Each Item's path is the model's manifest,
  `manifests/<host>/<namespace>/<model>/<tag>`, so every path is unique (D129, D190).
  The size is the one `ollama list` rounds to, and counts shared layers once per model;
  the Item's note says so, and the Reconciliation reports what was really freed. The
  detector claims `~/.ollama/models`, which ties the probe to its Volume (D105); when
  the server is not running or `ollama` is missing, the walked directory is kept as a
  reading and nothing is plannable. The CLI talks to whichever server is running, so if
  the system service answers, its models are listed under `~/.ollama/models`; the probe
  runs only when that directory is on the scanned Volume, which limits this.
- **`ollama rm` is not allowlisted.** Adding a program to the Plan's `USER_PROGRAMS`
  is a new deletion path, an AGENTS.md §6 Gate. Until the user approves it, the Ollama
  Items are listed but the Plan refuses them as `UnlistedProgram`, as it refuses
  `rustup toolchain uninstall` (D190). A test pins the refusal; approval flips it.
- **Ollama, system install**: `/usr/share/ollama/.ollama`, where the upstream install
  script keeps models for the `ollama` service, is claimed and shown as one reading
  that names `ollama rm <model>`, with a permission denial. It lists no Item, so
  nothing is plannable and nothing runs as root. Arch's `ollama` package keeps its
  models in `/var/lib/ollama` instead, which is not claimed yet.
- **LM Studio**: one Item per `publisher/model` directory under `~/.lmstudio/models`
  and the older `~/.cache/lm-studio/models`, removed as one tree, staleness unknown. A
  single-Category rescan expands one `*` level only, so it re-checks the model
  directories already listed and finds no new ones.

Rejected:

- **Deleting Ollama blobs**: a blob can belong to several models, so removing one breaks
  every model that shares it.
- **Adding `ollama` to the allowlist in this change**: a new deletion path is the user's
  decision (AGENTS.md §6).
- **A `PathPattern` for Hugging Face**: `~/.cache/huggingface/hub/*` would claim
  `.locks/` too, and could not follow `$HF_HOME`.

## 2026-10-19 — D228: tagged builds publish a GitHub Release from a separate job (implements D19, supersedes D7)

On a `v*.*.*` tag, build.yml's new `release` job publishes a GitHub Release for the
tag with the `.deb`, `.rpm`, `.AppImage` and a `SHA256SUMS` file. It is build.yml that
publishes, not Promote Release: Promote Release pushes the tag with `RELEASE_PAT`, and
that push triggers build.yml. This clarifies D19's "Promote Release will publish".

- `SHA256SUMS` is `sha256sum` over the basenames of exactly one of each bundle, so
  `sha256sum -c SHA256SUMS` works where the assets were downloaded. Any other count
  fails the job.
- The job has `permissions: contents: write`; the workflow default stays
  `contents: read`. Actions has no step-level permissions, and a separate job keeps the
  write token away from `npm ci`, the bundler and main pushes.
- The `build` job's workflow artifacts stay, as the handoff between the two jobs.
- `gh release create --verify-tag` never creates a tag. A re-run after a successful
  create fails on the existing Release rather than overwriting its assets.

Rejected:

- **`contents: write` on the `build` job**: the token would run alongside `npm ci`,
  the bundler and the cache actions, on main pushes as well.
- **A third-party release action**: a new dependency for what `gh`, preinstalled on
  the runner, already does.

## 2026-10-20 — D229: leteo-bin extracts the release deb; the AUR push is the maintainer's (implements D19)

`packaging/aur/leteo-bin/` holds the AUR recipe D19 chose: a `PKGBUILD` that installs
the `.deb` from the GitHub Release (D228), and its `.SRCINFO`. After a release, the
maintainer runs `scripts/aur-bump.mjs X.Y.Z` on an Arch host, reviews the diff and
pushes to the AUR. Agents, CI and the script never push; the script rewrites the two
files in this repo and runs neither `git` nor `ssh`. CONTRIBUTING.md has the flow.

- **`package()` extracts with GNU `tar`.** makepkg unpacks the `.deb` (an `ar`
  archive) into `$srcdir`, and `package()` unpacks its one `data.tar.*` into `$pkgdir`
  with `tar -xpf`, keeping modes. Arch's `base` includes `tar`, and GNU `tar` lets
  `scripts/aur-bump.test.mjs` run `package()` on the Ubuntu CI runner. It fails unless
  there is exactly one `data.tar.*` and the helper, its polkit policy and the tmpfiles
  entry are all present, then sets the helper to 0755. A test pins those three paths to
  the keys of `tauri.conf.json` `bundle.linux.deb.files`.
- **The deb's name is a template, checked against `SHA256SUMS`.** The `PKGBUILD` sets
  `_debname="Leteo_${pkgver}_amd64.deb"`. The bump script never guesses the name: it
  requires exactly one `*.deb` line in the release's `SHA256SUMS`, with a 64-hex hash,
  whose basename equals `_debname` for the new version. Otherwise it fails and writes
  nothing.
- **The MIT licence is a second source, pinned to the tag**:
  `LICENSE-$pkgver` from `raw.githubusercontent.com/stevenyepes/leteo/v$pkgver/LICENSE`,
  installed to `/usr/share/licenses/leteo-bin/LICENSE`. The bump script hashes the
  repo's own `LICENSE`; if the file changed between the tag and HEAD, makepkg's
  integrity check fails. The deb's hash comes only from `SHA256SUMS`.
- **`options=('!strip' '!debug')`.** The package ships the release build's binaries
  as they are, the same bytes `SHA256SUMS` covers; makepkg neither strips them nor
  splits out a debug package.
- **The first commit carries a placeholder hash.** No release exists yet, so the
  `.deb`'s `sha256sums` entry is 64 zeros, never `'SKIP'`, which would fail open.
  makepkg's integrity check fails on it until `aur-bump.mjs 0.1.0` runs after v0.1.0 is
  published. `pkgver=0.1.0`, the manifest version.
- **The committed `.SRCINFO` was hand-written** in `makepkg --printsrcinfo` format, not
  produced by makepkg, which cannot run on the development host or in CI. A test pins
  it to the `PKGBUILD`'s values as bash expands them, in makepkg's key order. The
  maintainer regenerates it with `makepkg --printsrcinfo` on Arch before the first AUR
  push; after that, the bump script regenerates it on every bump.
- **`pkgver` stays out of `scripts/check-versions.mjs` and `promote.yml`.** It can only
  name a published release, so it trails the manifests and moves when the bump runs.
  Checking it would fail every release commit, since no Release exists when Promote
  Release runs.
- **No signing.** There is no `validpgpkeys` and releases are not signed; the bump
  trusts the `SHA256SUMS` served over HTTPS for the exact `v$ver` tag, and prints the
  old and new hash for review. Signing is out of scope.
- **`depends` is mapped from Tauri's deb defaults**, `libwebkit2gtk-4.1-0` and
  `libgtk-3-0`, to `webkit2gtk-4.1` and `gtk3`, plus `polkit` for `pkexec`. It was not
  checked against a real control file, since no deb has been released yet.
- **Not tested here:** `namcap` (on neither the host nor CI), makepkg's own extraction
  and `--printsrcinfo` output, the network fetch, and installing on Arch. The maintainer
  runs `namcap` and `makepkg` during the bump.

Rejected:

- **A source package**: D19's reason stands; it needs webkit2gtk, Rust and Node, and
  takes minutes per update.
- **Shipping both a source and a `-bin` package**: two recipes for one maintainer.
- **Repackaging the AppImage**: it carries no working helper (D183), so Gates would
  never run, and it bundles libraries Arch already provides.

## 2026-10-22 — D230: installed toolchain versions are Items, flagged unpinned after the walk (implements D15; amends D122–D125)

Five detectors claim one version directory each as an amber (`YourCall`) Item in
Package caches, beside rustup's toolchains (D91). None is ever pre-selected, even
when orphaned, and a test over the registry pins that all six are `YourCall`. A
pure pass then sets each Item's `toolchain.unpinned`, the "no project pins this"
flag of D15. The pass lives in `leteo-core`; nothing in the shell feeds it yet, and
no screen shows it (Departure 43).

- **Directory to tool and version.** The version is the directory's name as on
  disk, and `installed_at` is its mtime from the parent's evidence:

  | Manager | Claimed directory | Tool |
  |---|---|---|
  | mise | `~/.local/share/mise/installs/<tool>/<version>` | `canonical_tool(<tool>)` |
  | asdf | `~/.asdf/installs/<plugin>/<version>` | `canonical_tool(<plugin>)` |
  | nvm | `~/.nvm/versions/node/<version>` | `node` |
  | pyenv | `~/.pyenv/versions/<version>` | `python` |
  | SDKMAN! | `~/.sdkman/candidates/<candidate>/<version>` | `canonical_tool(<candidate>)` |
  | rustup | `~/.rustup/toolchains/<name>` | `rust` |

  A directory is still claimed but has no toolchain, so it is never flagged, when
  its version name starts with `.`, when it is SDKMAN!'s `current`, when a mise
  tool directory holds `-` or `@` (an escaped backend tool, whose escaping was not
  checked offline), or when either name is not UTF-8. Symlinks, such as
  `current` or a pyenv virtualenv link, are never claimed, because a Scan never
  follows them.
- **Matching a pin to a version.** A rust pin `p` keeps `v` when `v == p` or `v`
  starts with `p-`, so `stable` keeps `stable-x86_64-unknown-linux-gnu` and `1.75`
  does not keep `1.75.0-x86_64-…`. Any other pin is matched after one leading `v`
  is stripped from each side: equal; `v` continues `p` with `-`; or `p` is
  dot-separated digits and `v` continues it with `.`. So `20` keeps `v20.11.0`,
  `3.12` keeps `3.12.1` and not `3.120.0`. Pins in the index keep a version from
  any manager; a manager's default keeps only that manager's versions.
- **Aliases (amends D122).** An alias is a non-rust pin that, after one leading
  `v` is stripped, does not start with a digit: `lts/*`, `latest`, `node`,
  `system`. It resolves only to an installed version named exactly as it is, from
  any manager. One that resolves to none is an unknown pin for its tool, so no
  version of that tool is flagged. A numeric prefix that matches nothing, such as
  `18` with no 18 installed, keeps nothing and suppresses nothing.
- **Global defaults.** Each manager's default counts as pinned for that manager.
  rustup: `default_toolchain` in `~/.rustup/settings.toml`. SDKMAN!: the link
  text of each `candidates/<c>/current`, read as text and never followed. nvm:
  `~/.nvm/alias/default`, read as an `.nvmrc`. pyenv: `~/.pyenv/version`, read as
  a `.python-version`. asdf: `~/.tool-versions`. mise:
  `~/.config/mise/config.toml`, read with the `mise.toml` parser, which D122 left
  out of the index; it is read here as mise's default only. Parsing is pure
  (`adapters::toolchain_defaults` and the pin parsers); reading the files is the
  shell's follow-up.
- **A default that was not read flags nothing.** `ToolchainDefaults` holds one
  `Option` per manager: `None` (not read) means none of that manager's Items is
  flagged, and `Some(vec![])` means read, with no default. Production passes
  `ToolchainDefaults::default()` today, so a real Scan flags nothing. An
  unreadable default pin for a tool, a tool-less one, or one under a backend key
  that names no tool suppresses that manager's flags for the tools it could be.
- **D124, option 1: suppression.** A `DeniedPath` under the home directory, not
  the home directory itself, whose pins `indexes_pins_at` would have indexed is
  an any-tool unknown, so no flag is shown on the Scan. `/root` on a `/` Scan, or
  a denied directory inside an install root, suppresses nothing.
- **D125, strict.** `asdf:x` and `vfox:x` name `canonical_tool(x)`, and
  `aqua:a/…/b` names `canonical_tool(b)`. Every other backend key, and an
  `asdf:`/`vfox:` key holding `/` or an `aqua:` key with no `/`, names no tool, so
  a pin under it, read or unknown, is an any-tool unknown. One `npm:prettier` pin
  anywhere on the Volume hides every flag.
- **One pass over every detector's Items.** `report()` runs `flag_unpinned` once
  over all of them, so an alias resolves against versions from any manager. The
  `~/.cache` remainder's Items never carry a toolchain and are left out.
- **nvm and SDKMAN! are removed with `rm`.** `nvm` and `sdk` are shell functions,
  not programs on `PATH`, so no Item's argv starts with either. Their Items are
  always `RemoveTree` of the exact version directory, through the existing `rm`
  path.
- **mise, asdf and pyenv argv stay unlisted (Gate).** When the program is on the
  host, the Item's command is `mise uninstall <tool>@<version>`,
  `asdf uninstall <plugin> <version>` (the plugin directory's raw name, such as
  `nodejs`) or `pyenv uninstall -f <version>`. Otherwise, or when a name it uses
  starts with `-`, or for mise when the tool directory holds `-` or `@`, it is
  `RemoveTree` of the exact directory. None of the three is added to
  `USER_PROGRAMS`, a new deletion path that is an AGENTS.md §6 Gate, so a Plan
  refuses those Items as `UnlistedProgram`, as it refuses rustup's (D190). A test
  pins the refusal. rustup's clean is unchanged: it ignores whether `rustup` is on
  the host and falls back only for a name starting with `-` (D91).
- **Environment overrides are not followed.** The install roots and default files
  are the fixed home paths above; `NVM_DIR`, `PYENV_ROOT`, `ASDF_DATA_DIR`,
  `ASDF_DEFAULT_TOOL_VERSIONS_FILENAME`, `MISE_DATA_DIR`, `MISE_GLOBAL_CONFIG_FILE`,
  `XDG_DATA_HOME`, `SDKMAN_DIR` and `RUSTUP_HOME` are not read. Versions installed
  elsewhere are not claimed and stay in whatever Category claims them, if any.
- **Install roots stay out of the pin index (D123).** The detectors now claim the
  version directories, so their pin files are no longer offered. `INSTALL_ROOTS`
  and `indexes_pins_at` are unchanged and still cover what is not claimed: the
  roots themselves, nvm's `versions/io.js`, a disabled detector's tree, and
  `go/pkg/mod`.
- **The Scan cache schema is 4.** `Item` gained `toolchain`, so older caches are
  not read back.

Not built here: reading the default files in the shell, re-applying the flag on a
single-Category rescan, filling `dir_mtimes` in the real walker (so `installed_at`
is `None` in production), and showing the flag with `UNPINNED_TOOLTIP`. Until the UI
work lands, mise, asdf and pyenv rows can be ticked and the Plan refuses them.

Rejected:

- **D124 option 2, naming the denied directories in the tooltip**: the tooltip is
  not built, and a long list of paths would bury the one sentence the user needs.
  Suppression never makes a version look deletable.
- **Loosening D125 now**, by ignoring package-only backends such as `npm:` and
  `cargo:`: deciding which backends can never install a toolchain needs mise's
  backend list, and a wrong guess shows a false flag.
- **Running `nvm uninstall` or `sdk uninstall`**: they exist only after the user's
  shell sources their scripts, so Leteo would have to run that shell code.
- **Allowlisting `mise`, `asdf`, `pyenv` or `rustup` uninstall in this change**: a
  new deletion path is the user's decision (AGENTS.md §6).
- **Computing the flag in a detector or in `Claim::item`**: neither sees the pin
  index, which is complete only after the walk.
- **Reading an unread default as "no default"**: it would flag the version the
  user's shell uses every day.
- **Adding the default files to a detector's `files_to_read`**: the walk would read
  every file of that name on the Volume, not the one in the home directory.
- **One flag pass per detector**: an alias pinned for one manager could not
  resolve against another manager's installed versions.

## 2026-10-22 — D231: a Python venv is two detectors, split by the manifest beside it

A venv is any directory holding a regular-file `pyvenv.cfg`, whatever it is called:
`.venv`, `venv`, `env` or anything else. Whether it regenerates depends on what
sits beside it, but `Detector::safety` is one fixed value per detector, so the
venv is claimed by two detectors with complementary `accept` rules, as
`flatpak_user`/`flatpak_system` and `cargo_target`/`cargo_shared_target` split
before it. Both are in Build artifacts and remove the venv as one tree.

- **`python-venv` (emerald, `Regenerates`)**: the venv's parent holds a regular
  file named `pyproject.toml`, `uv.lock` or `poetry.lock`, or one whose name starts
  with `requirements` and ends with `.txt`. `uv sync`, `poetry install` or
  `pip install -r` rebuilds it from that manifest. A directory or symlink by one of
  those names is not a manifest, and neither is `requirements.in` or
  `pyproject.toml.bak`.
- **`python-venv-unmanaged` (amber, `YourCall`)**: no manifest beside it. Nothing
  says what it holds, so it may hold packages installed by hand that nothing
  rebuilds; its note says so. Marking it the user's call is a judgement made when
  the feature was decomposed, not something the evidence proves. Its Items are
  never pre-selected, whatever their age.
- **Scope guard.** Neither detector claims a direct child of
  `~/.local/share/pipx/venvs` or `~/.local/share/uv/tools`: those are installed
  tools' venvs, and nothing in a project rebuilds them. Outside those roots the two
  rules are exact complements, so every venv is claimed by exactly one of them,
  unless a more specific detector wins, as pyenv's `PathPattern` does under
  `~/.pyenv/versions/*` (D230, D232).
- **Staleness is a proxy**: the newest mtime of `pyvenv.cfg` and of the venv's
  child directories (`NewestMtime { files: ["pyvenv.cfg"], child_dirs: true }`).
  An install touches `bin/`, so a venv created long ago but installed into
  recently is not stale. The brief's signal, the newest `lib/python*/site-packages`
  entry, cannot be read in core: the walk never descends into a claimed directory,
  and `nested_dirs` matches only fixed names. Recorded in OPEN_QUESTIONS §16.
- **`.tox` and `.nox` venvs** have no manifest beside them, so they show amber
  although tox or nox rebuilds them. That errs toward asking; telling them apart
  waits for Tier 2.

Rejected:

- **Making `safety` a function of the candidate**: it would ripple into
  `DetectorInfo`, Settings and the TypeScript mirror of `DetectorInfo`.
- **One `YourCall` detector for every venv**: a project's `.venv` regenerates from
  its lock file, and amber would hide that it is safe to remove.
- **One `Regenerates` detector for every venv**: a hand-built venv would be
  pre-selected once stale (AGENTS §2).

## 2026-10-22 — D232: `Signature::HoldsFile` claims a directory by a file it holds

`HoldsFile { file, accept }` matches a directory of any name that holds a regular
file named `file` (never a symlink or directory by that name) and for which
`accept` holds. No existing signature fit a venv: `MarkerBeside` and `DirNamed`
both need a fixed directory name.

- **Specificity 2**, beside `MarkerBeside`, `DirNamed` and `NamedTag`. It outranks
  `CacheDirTag` (1), so a venv holding a `CACHEDIR.TAG` stays a venv, and loses to
  `PathPattern`, `ToolPath` and `KnownPath` (3), so `pyenv-version` still claims
  `~/.pyenv/versions/<v>` when that holds a `pyvenv.cfg`.
- **No known roots, no probe.** `known_roots` gives none and `probe_runs` is false:
  the walk finds a match only by visiting the directory, as it does for
  `node_modules`.

Rejected: **a name list for venvs** (`.venv`, `venv`, `env`): `python -m venv` takes
any name, and a list would both miss venvs and claim directories that are not one.

## 2026-10-22 — D233: a repository's `__pycache__` directories are one Item, removed by their exact paths

`python-pycache` claims each `__pycache__` directory inside a repository, as a
`Regenerates` Item in Build artifacts: Python rewrites a `.pyc` the next time its
module is imported. A repository holds one per package directory, often dozens of a
few KiB each, and one row per directory would bury every other Item in the
Category. So each repository's `__pycache__` Items are folded into one Item.

- **Scope.** Never under a `site-packages`, `dist-packages` or `node_modules`
  component, even inside a repository: a package manager installed that code, and
  owns its bytecode. Never outside a repository. Under a dot-directory of home, the
  repository must be rooted strictly below that dot-directory and not be a plugin
  manager's clone, as for `node_modules`, so a dotfiles repository at home does not
  open up `~/.local/lib/python3.12/…`.
- **The folded Item.** Its `path` is the repository root. Its size is the
  saturating sum of its members, complete only if every member is. Its clean method
  is `rm -rf --one-file-system -- <p1> … <pN>`, the members' paths sorted and
  deduplicated. Its staleness is Unknown and it is never orphaned. One Item per
  repository, in root order.
- **The operands after `--` are the detail list.** The Step shows the command
  verbatim, so every path that will be removed is shown before anything is
  (AGENTS §2). `Item` has no detail-list field and gains none: adding one would
  change the serialized shape and bump the Scan cache schema. A collapsible list
  on screen is later UI work.
- **Not `find <root> -name __pycache__ -exec rm …`.** The Plan refuses `-exec`,
  `-execdir`, `-ok` and `-okdir`, and admits `find` only with the suffix
  `-xdev -mindepth 1 -delete` (D64, D66). That row stays closed. A `find` over the
  root would also remove `__pycache__` directories the Scan never showed, such as
  those under `site-packages`. The `rm` row already admits exact paths, so the
  Plan accepts the folded Item with no allowlist change.
- **Where the fold runs.** Only in `scan::category_result`, so a Scan and a
  single-Category rescan both fold, and always after `cache_remainder::remainder`
  has read the unfolded Items (D38). Folded first, an Item at a repository under
  `~/.cache` would read as a claim on the whole repository.
- **Protection and `occupied` read the operands.** `cache_remainder::occupied`
  returns the paths after `--` for a `python-pycache` Item, as it already did for
  the remainder's grouped Items, and `category_result` judges protection over them:
  a protected path that is, is under or holds an operand protects the whole Item.
  Judged by its repository-root `path`, the Item would be protected whenever
  anything in the repository is, and for a dotfiles repository it would occupy all
  of home.
- **Argv size.** One `execve` takes about 2 MiB of argv and environment. A
  repository with many thousands of `__pycache__` directories could pass it, and
  the Step would fail to start. Splitting one repository's Item into several past
  a byte budget is deferred (OPEN_QUESTIONS §16).
- **Overlap cost.** The Plan's overlap check compares every pair of trees across
  two Steps, so several repositories with thousands of operands each mean many
  millions of prefix comparisons when a Plan is built. That is accepted for now;
  sorting the operands and searching by prefix is the fix if it shows.

Rejected:

- **One Item per `__pycache__`**: dozens of tiny rows per repository.
- **A detail-list field on `Item`**: a serialized-shape change for what the command
  already shows.
- **Folding in the walk or the engine**: the remainder pass would see the folded
  Item and drop the repository's whole tree from `~/.cache`'s remainder.

## 2026-10-22 — D234: uv and pip caches are tool paths, cleaned with `--cache-dir` pinned (implements D111, D112)

`uv` claims `~/.cache/uv` and `pip` claims `~/.cache/pip`, each as one `Regenerates`
Item in Package caches with Unknown staleness, beside npm, pnpm, yarn and bun.

- **Tool-path keys.** Each is a `ToolPath` with its own key, `UV_CACHE`
  (`uv-cache`) and `PIP_CACHE` (`pip-cache`), and the default above. When the host
  fills the key, the detector claims that path and not the default (D111). Nothing
  fills either key yet, so a cache moved by config or environment is not found
  (OPEN_QUESTIONS §16). At specificity 3, `uv` wins `~/.cache/uv` over
  `cachedir-tag`, although uv writes a `CACHEDIR.TAG` there, and over the remainder.
- **The command pins its tree** (D112). With the program on the host, the Item's
  clean method is `uv cache clean --cache-dir <path>` or
  `pip cache purge --cache-dir <path>`, the path the Item shows. Without it, the
  Item falls back to `rm -rf` of that path (D39). A bare `uv cache clean` or
  `pip cache purge` cleans whatever cache the tool's config resolves, which may not
  be the one shown.
- **The `pip` allowlist row (Gate, approved).** `USER_PROGRAMS` gains
  `pip cache purge` with `--cache-dir` required and the only flag allowed, mirroring
  `uv`'s row, and `command_trees` reads its `--cache-dir` as the removed tree, so the
  tree is path-checked and overlap-checked. Adding a deletion path is an AGENTS §6
  Gate; the feature brief named `pip cache purge` as the clean method, which is the
  user's approval of this row. No other pip subcommand is admitted, and `pip` is
  not an interpreter in the Plan's sense. Tests refuse `pip cache purge` with no
  `--cache-dir`, `pip cache remove`, `pip install`, any extra flag, a home
  `--cache-dir`, and `--cache-dir` before `cache purge`. If the approval is withdrawn, the row goes and
  pip falls back to `RemoveTree`.

Rejected:

- **Bare `uv cache clean` or `pip cache purge`**: the removed tree would come from
  config the Plan never saw.
- **Running `uv cache dir` or `pip cache dir` in core**: core runs nothing (AGENTS
  §2). The shell probes are a follow-up, as pnpm's and yarn's still are.

## 2026-10-23 — D235: a venv'd-in-place project is never a venv (amends D231, D232)

`python -m venv .` or `virtualenv .` run inside a project leaves `pyvenv.cfg` beside
the user's source. Under D231 and D232 that project directory, a repository root
included, was claimed whole as a venv: as `python-venv` (emerald, removed with
`rm -rf`, and pre-selected once its `pyvenv.cfg` and child directories were older
than the staleness threshold) when its parent held a manifest, as
`python-venv-unmanaged` otherwise. That pre-selects user source under the
"regenerates" colour, which AGENTS §2 forbids. Two guards close it:

- **`HoldsFile` refuses a protected root** (D35): the scan root, a Volume root,
  home or an ancestor of it, a directory holding `.git` (directory or file), and the
  project's `repo_root`. D35's reason applies word for word: the file is just a file
  anyone can drop or commit, so it never turns one of those into what it marks.
  Refusing lets the walk descend, so the project's real build artifacts, such as its
  `__pycache__` directories, are still found.
- **Neither venv detector claims a directory holding a manifest itself**
  (`pyproject.toml`, `uv.lock`, `poetry.lock` or `requirements*.txt`, the same rule
  as the manifest beside it). A real venv never holds one; a project venv'd in place
  does, with or without `.git`.

The two venv rules are therefore no longer exact complements outside the tool
roots: a protected root or a directory holding its own manifest is claimed by
neither, and the walk descends into it like any other directory.

Rejected: **refusing in each venv detector's `accept` only**: any later `HoldsFile`
detector would have to remember the guard; putting it in the signature means none
can skip D35, as `valid_tag` does for the tag-driven signatures.

## 2026-10-23 — D236: a rescan seeds a grouped Item from its operands (settles OPEN_QUESTIONS §16)

A folded `python-pycache` Item (D233) sits at its repository root. `rescan_roots`
seeded a detector's rescan from each Item's `path`, and no detector wins a
repository root, so rescanning the Category returned it empty.

The rescan now seeds from `cache_remainder::occupied`, the paths an Item occupies.
For every Item that is not grouped that is its own path, so no other Category's
rescan changes. For the aggregate it is the `__pycache__` operands after `--`.
Each is classified again with the project context the walk would reach it in, and
`category_result` folds the accepted directories back into one Item per
repository, with the same sorted operands and size as the full Scan. The rescan
already read the other Categories' Items through `occupied` to stay out of them.

The bullet leaves OPEN_QUESTIONS §16.

Rejected: **seeding from the repository root and walking it for `__pycache__`**:
that is a Scan of the whole repository, not a rescan of what the Category showed.
A `__pycache__` that appeared since the Scan is found by the next full Scan, as a
new Item of any other Category is.

## 2026-10-23 — D237: a venv is judged by its shape (amends D235)

D235's second guard rested on a false premise: that a project venv'd in place holds a
manifest, "with or without `.git`". `python -m venv .` run in a folder of scripts, or
in a sub-folder of a monorepo, leaves `pyvenv.cfg` beside the user's `.py` files in a
folder with no manifest and no `.git` of its own. Such a folder is not a protected root
(D35) and holds no manifest, so it was still claimed whole: as `python-venv` (emerald,
`rm -rf`) when a manifest sat beside it, such as `~/requirements.txt` beside
`~/scripts` or the repository root's `pyproject.toml` beside `mono/tools`, and as
`python-venv-unmanaged` otherwise. The staleness proxy reads only `pyvenv.cfg` and the
child directories' mtimes, never the user's files at the venv root, and a directory's
mtime does not change when a file in it is edited. So once the venv parts were old, the
emerald Item was pre-selected: user files under "Safe — the space regenerates",
the breach of AGENTS §2 D235 meant to close.

Neither venv detector now claims a directory that is not shaped like a venv. Every
entry at its root must be one that `venv`, `virtualenv` or `uv venv` creates there, or
that an install adds beside them:

- directories `bin`, `Scripts`, `lib`, `lib64`, `include`, `share`, `etc`;
- files `pyvenv.cfg`, `.gitignore`, `CACHEDIR.TAG`, `.lock`, `pip-selfcheck.json`;
- a symlink by any of those names, such as `lib64 -> lib`.

Any other entry refuses the candidate, whatever its kind: a `.py` file, a manifest
(so the shape rule includes D235's second guard), a `src/` directory or a socket. The
walk then descends into it, as for a protected root, so its own `__pycache__` is found.

Rejected:

- **Refusing only unknown regular files**: a folder whose scripts sit in a sub-folder
  would still be claimed. A real venv with an unknown directory, such as the `src/`
  where `pip install -e git+…` clones a package, is refused too. That is the safer
  error: it costs one venv Item, while claiming a folder deletes the user's files, and
  a clone in `src/` may hold edits.
- **Keeping such a folder out of `python-venv` only**: it would stay a
  `python-venv-unmanaged` Item, never pre-selected but still offered whole and
  mislabelled as a venv, and the walk would still skip its `__pycache__`.

## 2026-10-23 — D238: Podman mirrors Docker; libvirt and loose VM images are file post-passes

Podman is a Probe detector shaped like `docker` (D103): it claims rootless storage,
`~/.local/share/containers/storage`, runs `/usr/bin/podman system df` and lists one
Containers Item per reclaimable kind — dangling images (emerald, unsized), unused
images, stopped containers and volumes (amber) — each with its own `podman … prune`.
`podman system df` prints the same rows and go-units sizes as docker, so the adapter
reuses docker's row parser and only names itself in errors. Rootless podman has no
root-only socket, so there is no gated prune and no denial; a failed probe is an error
and the walked storage stays a reading. The walked storage is never removed as a tree:
it holds files owned by the user's subordinate ids. `podman` is not added to the Plan's
allowlist — that is an AGENTS.md §6 Gate — so the Items are listed and refused, as
Ollama's are (D190).

libvirt images and loose VM images are files, and a detector classifies directories
only, so both are pure post-passes over `FileEntry`s (path and size), like the cache
remainder (D38):

- `libvirt::session` lists each file directly inside `~/.local/share/libvirt/images`,
  amber. One that `virsh -q vol-list --pool default` lists is removed with
  `/usr/bin/virsh --connect qemu:///session vol-delete <path>`, which the Plan refuses
  until `virsh` is allowlisted; any other with `rm`.
- `libvirt::system` lists each file directly inside `/var/lib/libvirt/images` as an
  unavailable Item whose clean method is the command the user may run themselves,
  `sudo virsh --connect qemu:///system vol-delete <path>`, and marks the Category
  denied for permission. It is never a `PrivilegedOp` and never runs: the Plan refuses
  it because it is unavailable, and again because `sudo` is a wrapper the shell rule
  rejects. No password is ever asked for.
- `vm_image::images` lists each `.qcow2`, `.vdi`, `.vmdk`, `.vhd` or `.vhdx` file
  strictly over 1 GiB (exactly 1 GiB is not listed), outside both libvirt directories,
  as an amber `rm` Item under **Large files & games**, where DESIGN.md puts loose VM
  images and where Move… will live (D17). libvirt's images stay under Containers.

Nothing feeds the file passes from the real walk yet, and nothing runs `virsh vol-list`;
that wiring is the scan engine's, in `src-tauri`, and is a follow-up. Until then their
ids are not in `detector_infos()`, so Settings shows no toggle that does nothing.

Rejected:

- **A `CleanMethod::UserRun` variant for the system command**: more explicit, but it
  touches serialisation, the Run engine and the TypeScript types for one Item kind.
- **A `PrivilegedOp` for `virsh vol-delete` on the system pool**: deleting as root is a
  §6 Gate, and a VM image is never the kind of space Leteo should free with root.
- **VM images under Containers**: the feature named that screen, but DESIGN.md puts
  images libvirt does not manage beside the other large files the user decides on.

## 2026-10-29 — D239: The journal is the user's call; core dumps are a gated, walked Item

Two Probe detectors fill the System & apps "Needs admin rights" Section, each cleaned
by a `PrivilegedOp` that already existed, so no op, dependency or capability changed.

- **`journal`** claims `/var/log/journal`, so it probes only when the persistent
  journal is on the scanned Volume (D105). It runs `/usr/bin/journalctl --disk-usage`
  and lists one Item, sized as the space over the target, removed by the gated
  `JournalVacuum { max_size_bytes }`. A vacuum removes the oldest logs, which
  regenerate only in the sense that new ones arrive; logs are evidence, and the old
  ones are the ones read after something went wrong. So the Item is **YourCall**
  (amber) and never pre-selected (D16).
- The default target is **500 MiB**, as the canvas draws it, in bytes
  (`--vacuum-size=524288000`). `journal::retarget` recomputes the Item for another
  target and clamps anything under `MIN_JOURNAL_SIZE_BYTES` (16 MiB) up to it, since
  the helper rejects a smaller one. No command or UI edits the target yet; that is a
  follow-up.
- A journal at or under its target lists nothing, rather than a 0-byte row.
- **A permission denial** (`insufficient permissions` or `Permission denied` on
  stderr) marks the Category denied, never in error. The vacuum runs as root, so the
  Item is still listed when the walk sized `/var/log/journal` over the target.
- A user outside `systemd-journal`, `adm` and `wheel` may see `journalctl` exit 0
  counting only their own files; its hint goes to stderr, which a successful probe
  does not carry, so the size is under-reported. This is accepted and documented.
- `--disk-usage` rounds to one decimal of an IEC unit. The Item is marked
  size-complete anyway: the Reconciliation reports what the vacuum really freed.
- **`coredump`** claims `/var/lib/systemd/coredump` and lists the walk's Item there,
  **Regenerates** (emerald) with unknown age, so it is not pre-selected, cleaned by
  the gated `CoredumpClean`, which carries no path (D28). Its probe,
  `/usr/bin/coredumpctl list --no-pager`, only counts the dumps; `Item.label` and
  `Item.note` are static, so the count is a zero-byte `ProbeReading` ("3 core
  dumps") that leaves the Category total unchanged. An empty directory lists
  nothing; `No coredumps found` is no error; a denial keeps the walked Item and marks
  the Category denied; any other failure is an error and keeps the walked Item.

Rejected:

- **The journal as Regenerates (emerald)**: it would be pre-selected once stale, and
  logs are the one thing a user may need after a failure.
- **Rejecting a target under 16 MiB**: the helper already refuses it; clamping
  gives the nearest valid vacuum instead of no Item.
- **No journal Item on a denied probe**: stricter, but the vacuum does not need the
  user's read access, and the walk can still size the directory.
- **`max(probe, walked size)` for a partially readable journal**: would hide the
  under-report, but mixes two measurements of different things; left for later.
- **The coredump count on the Item**: needs a dynamic label or note, a domain change.

## 2026-10-23 — D240: snapshot-list and qgroup-show are read-only helper queries (implements D18)

The root helper gains two field-less ops, `{"op":"snapshot-list"}` and
`{"op":"qgroup-show"}`. They are queries: `commands()` is empty for both, the
helper never calls `runner::execute` for them, and on `Exit::Ok` it writes one
compact JSON document and a newline to stdout, a `SnapshotListing` or a
`QgroupReading`. Every argv comes from the `leteo-core` builders in
`snapshot_query.rs`, starts with `/usr/bin/` and runs with no shell. Any other
exit writes nothing to stdout. The audit line records every argv captured,
including the findmnt discovery.

This adds code that runs as root. AGENTS.md §6 gates it, and it was written with
the user's approval at that Gate, given by commissioning this feature, as D172's
`pkexec` path was. That approval covers these two read-only ops only: a new
dependency, a change to `src-tauri/capabilities/` or to the polkit policy, or any
op that writes still needs its own.

- **The snapper-absent rule.** `snapshot-list` lists through snapper when
  `/usr/bin/snapper` is a regular file and `/etc/snapper/configs` holds at least
  one valid config: a regular file, not a symlink, with a UTF-8 name that passes
  `is_valid_config_name`. Configs are run in sorted order, one
  `snapper --csvout --config <c> list --columns …` each. With no snapper binary,
  or no valid config, it falls back to `btrfs subvolume list -s <mount>` per
  btrfs filesystem. A missing configs directory is no config; any other read
  error ends `ProbeFailed`.
- **Mounts are discovered by root.** Both ops find their targets from the
  helper's own `findmnt -P -b -t btrfs` capture, parsed by `parse_findmnt`; the
  caller passes no path. Only btrfs rows with an absolute target count. A
  filesystem is its UUID, or its source when the UUID is empty, so a filesystem
  mounted at several targets is read once. Of its mounts, the one whose fsroot is
  `/` wins; with none, the shortest target, ties broken by byte order. The
  filesystems are listed sorted by that target. A findmnt that exits non-zero or
  prints output that does not parse ends `ProbeFailed`.
- **Quotas off is a result, not an error.** When `btrfs qgroup show --raw -e`
  reports that quotas are not enabled, that filesystem's `quotas` is `off`, the
  op still exits `Ok`, and nothing more is captured for it. A listing or qgroup
  capture that exits non-zero for another reason is `failed` for that target,
  with its status and stderr, and the op still exits `Ok`. Only a tool that
  cannot be started (`ToolMissing`), times out or prints non-UTF-8 output
  (`OpFailed`) ends the op without a document.
- **`qgroup-show` also lists subvolumes (OQ-2).** Qgroups are keyed `0/<id>` and
  snapper's CSV carries no subvolume id, so with quotas on, `qgroup-show` also
  captures `btrfs subvolume list -s <mount>` for that filesystem, read-only and
  the same tool. `exclusive_by_snapshot` joins the two in core: id, path, snapper
  number from `<N>/snapshot`, and exclusive bytes, `None` when no qgroup row
  exists. This goes beyond D18's argv list; the approver may still drop it in
  favour of the `Path` column newer btrfs-progs print.
- **The TS `PrivilegedOp` union does not carry them yet.** `src/lib/scan.ts`
  still lists the action ops only. No IPC carries a query op, and AGENTS.md §3
  holds domain types back until a feature needs them. The drift is deliberate;
  the ticket that adds a Tauri command for them adds them to the union.
- **The first call prompts (OQ-6).** The helper's polkit action is
  `auth_admin_keep` (D11), so the first `snapshot-list` or `qgroup-show` a
  session makes asks for the admin password, though both only read. The policy
  is unchanged here. The UI ticket that first calls them should say why it asks,
  or call them only when the user opens the snapshot view.

Not built here: a Tauri command, the UI, and real-tool fixtures. Neither snapper
nor btrfs-progs was installed where this was written, so the fixtures are
hand-written from the documented formats, and the snapper D-Bus path (no
`--no-dbus`) is unverified in the helper's cleared environment.

Rejected:

- **A `quota-enable` op**, as D18 rejected: it changes filesystem config, slows
  every write and every snapshot deletion, and needs a long rescan before any
  number is right. Leteo never enables quotas.
- **`btrfs qgroup rescan`**: it recomputes every qgroup and can run for a long
  time on a large filesystem; a stale or inconsistent reading is reported as
  `inconsistent` instead.
- **`btrfs qgroup show --sync`**: it forces a filesystem sync as root to make the
  numbers current, a side effect a read-only query must not have. The reading
  shows what btrfs has committed.

## 2026-10-23 — D241: findmnt's exit 1 with no output is no btrfs mount (amends D240)

D240 said a findmnt that exits non-zero ends `ProbeFailed`. findmnt exits 1 and
prints nothing when its filter matches no filesystem, so on a host with no btrfs
mount, the common ext4 or xfs install, both `snapshot-list` (with no snapper
config) and `qgroup-show` failed instead of returning an empty document.

The helper's `findmnt -P -b -t btrfs` discovery now reads exit 1 with a blank
stdout and stderr as zero rows: `snapshot-list` writes
`{"source":"btrfs","filesystems":[]}`, `qgroup-show` writes `{"filesystems":[]}`,
both exit `Ok`, and the audit line's `statuses` records the `1`. This follows the
rule `orphan_output` already applies to `pacman -Qdtq`. Any other non-zero exit,
and exit 1 with anything on stdout or stderr, still ends `ProbeFailed`.

Rejected:

- **Accepting exit 1 whatever its output**: a findmnt that fails with a message
  would then read as no mount, and the query would report an empty machine
  instead of failing closed.

## 2026-10-30 — D242: the List snapshots Gate is answered in the webview, before anything launches

The Snapshots screen draws the Run's amber "Needs admin rights" Gate card,
extracted into `GateCard`, for one Step titled **List snapshots**. It shows the
`pkexec` launch line and the op JSON `{"op":"snapshot-list"}`, with **Skip** and
**Authenticate**, and says the helper lists the snapshots as root and that
nothing is read until the user authenticates.

- **Skip** invokes nothing. The listing ends `gate-skipped` with reason
  `by-you`, and the screen offers List snapshots again, back to the Gate card
  rather than straight to polkit.
- **Authenticate** invokes `list_snapshots`, which takes no arguments. The op
  is fixed in Rust, so the webview cannot choose which op runs as root.
- There is no `GateWaiting` / `answer_gate` round trip. This is the gated-Step
  path minus the wait: the same `gate_command()` and `PKEXEC_ARGS`, the same
  `helper_installed()` check first, so a missing helper launches nothing
  (D187), and the same `gate_outcome` mapping, so exit 126 is dismissed and
  127 is denied (D173, D177). Both are skips, not failures.
- `list_snapshots` is invoked only on Authenticate: never on navigation, mount
  or startup.
- A listing holds the Run and Scan busy slots from start to end
  (`RunSession::begin_listing`), so a Run, a Scan and a listing never
  overlap. Without a stored Scan it is refused, and the screen shows
  `CategoryScreen`'s no-Scan state with no Gate card.

Rejected:

- **The Run's Gate wait**, which needs a Run and a Plan around a read that
  changes nothing.
- **A webview-chosen op**, which would let the webview pick what root runs.
- **Listing on opening the screen**, which would prompt for the admin password
  before the user saw why.

## 2026-10-30 — D243: one Authenticate gives two launches (implements D240)

`list_snapshots` launches `snapshot-list`. When that succeeds and the listing's
source is snapper, it launches `qgroup-show` once for the sizes. Under the
helper's `auth_admin_keep` action (D11) the second launch normally does not
prompt again; this was not checked on a real machine.

- When `qgroup-show` is skipped, fails, or prints a document that does not
  parse, the listing still shows, with its quota state `unread` and no sizes.
- A btrfs listing does not launch `qgroup-show`: the raw fallback shows no
  sizes (D249).
- Neither launch is retried. A `snapshot-list` that is skipped ends the
  listing skipped; one that fails, or whose document does not parse, ends it
  with an error.

Rejected:

- **A second Gate card for the quota reading**, which asks twice for one view
  of the snapshots, when the sizes only make the listing more useful.
- **Failing the listing on a failed quota reading**, which would hide
  snapshots the helper did list.

## 2026-10-30 — D244: query output is captured whole, up to 4 MiB

`gate::capture_gate` in `src-tauri/src/adapters/run/gate.rs` launches a query op
as `run_gate` launches a Step: no shell, its own process group, cwd `/`,
`PATH=/usr/bin`, and the op as JSON on stdin, then closed. Its stdout is kept
whole, up to `QUERY_STDOUT_CAP`, 4 MiB. Over the cap the launch fails closed
with an error and nothing is parsed; the rest of the output is read past so the
helper never blocks writing it. Output that is not UTF-8 also fails. An error
carries the stderr tail. Like a launched Gate, it is never signalled (D174).

Rejected:

- **`run_gate`'s 4096-byte `Line` streaming**: the helper writes each document
  as one compact line (D240), which streaming would cut.
- **No cap**: a root process could make the app hold any amount of memory.

## 2026-10-30 — D245: the running and default snapshot ids come from the helper's snapshot-list document (amends D48)

D48 kept the protected-id rule in the helper's `recheck.rs` until the Snapshots
screen needed it. The screen needs it to show the running and default snapshots
without a toggle, and the default subvolume is only readable as root, so
`SnapshotListing::Snapper` gains a `protected` field, filled by the helper.

- The helper runs the two probes the `snapper-delete` re-check already runs,
  `System::root_fsroot` and `System::default_subvolume`, and reads them with
  core's `running_snapshots` and `default_snapshot`. No argv or tool is added,
  and the config file is still never read.
- The JSON is `{"state":"known","running":[…],"default":n|null}`, or
  `{"state":"unknown","reason":"…"}` when either probe fails or its output does
  not parse. The listing still succeeds then, and the screen fails closed:
  every snapshot is unavailable, with the reason read out.
- Snapshot 0 is in neither list; core's `snapshots_view` protects it by its
  own rule. The ids are compared by number, so a snapshot of any config with
  the running or default number is protected, which over-protects rather than
  under-protects.
- The btrfs-source document has no `protected` field: nothing there is
  selectable (D249).
- The helper's `snapper-delete` re-check is unchanged and stays the last guard
  (D44).

This is a root-side change. AGENTS.md §6 gates it; it was approved with this
feature's spec (its OQ1), and covers these two read-only probes only.

Rejected:

- **Reading the running snapshot unprivileged and the default as unknown**,
  which under the fail-closed rule makes every snapshot unavailable.
- **Letting the default be selected** and relying on the helper to refuse it
  at Run time, a Step that fails for a choice the screen should not have
  offered.

## 2026-10-30 — D246: snapshots are Category::Snapshots Items upserted into the last Scan, never cached

Core's `snapshots_view` turns a snapper listing into one `CategoryResult`, id
`snapper`, `Category::Snapshots`, with one amber `YourCall` Item per snapshot,
never pre-selected (D16), cleaned by the gated `SnapperDelete`. Each Item
carries a `SnapshotMeta` (config, number, type, date, description, cleanup,
pre-number) for the screen's columns.

- src-tauri upserts that result into `ScanSession`'s last Scan
  (`upsert_category`: in place of the Category with the same id, or else after
  the last one), and the webview merges the same result into its scan store
  (`mergeCategory`), dropping any selected path no Item holds any more. The
  existing `build_plan` → review → `preflight` → `start_run` path then works
  unchanged.
- Snapshot Items are never written to the Scan cache. A fresh Scan or a cached
  load replaces the report and drops them; listing again puts them back.
- **Sizes are exclusive bytes, attributed only when unambiguous (OQ-2).** A
  snapshot gets a size only when quotas are on, no filesystem's reading failed
  or failed to parse, and exactly one qgroup entry across every filesystem has
  its snapper number. With several configs, every config must also have listed
  and only one of them may hold that number. Otherwise the size is unknown,
  shown as such, and never guessed: `size_bytes: 0` and
  `size_complete: false`. The screen says why with its quota state (`on`, with
  `inconsistent` when btrfs warns; `off`; `unread`; `failed`).
- A config whose `snapper list` failed or did not parse is listed beside the
  others as a failed target, never hidden.

Rejected:

- **A separate snapshot Plan path**, a second review, preflight and Run to
  keep in step with the first.
- **Caching the snapshot Items** with the Scan: they come from a root query
  that the cache would replay without the user's Authenticate, and they go
  stale independently of the walk.
- **Joining sizes by matching the parent path to the config's subvolume**,
  which needs the config file or the `subvolume` snapper column (§6 changes).

## 2026-10-30 — D247: a snapshot Item's path is `snapper:<config>/<number>`

A snapshot Item's path is the identifier `snapper:<config>/<number>`, such as
`snapper:root/412`. It is unique report-wide and cannot collide with a walked
Item, since every walked path is absolute and snapshot containers are never
walked (D81). The subvolume path is not known without reading the config file,
which the helper never does. AGENTS.md §2's "shown with the exact command" is
met by the core-built command, `snapper --config root delete 412 413`, shown
verbatim in the review. Snapshot Items get no device entry, since lstat cannot
read their path.

Rejected:

- **The subvolume path**, which needs the config file or a change to
  `SNAPPER_LIST_COLUMNS`, neither verified against the installed snapper.

## 2026-10-30 — D248: SnapperDelete Items of one config merge into one Step

`Plan::from_selection` groups `Privileged{SnapperDelete}` Items on
`(Category, config)` rather than on the exact argv. The Step's op holds the
union of their ids, ascending and deduplicated; its `item_ids` and
`item_paths` cover every merged Item, and its expected bytes are their sum.
Different configs give different Steps, and every other op keeps its grouping.

For a gated Step, `Step::display()` is now built from the Step's own op, so a
merged Step shows `/usr/bin/snapper --config root delete 412 413`, which no
single Item's command equals. That is the command the review sheet shows and
the helper runs.

Rejected:

- **One Step per snapshot**, one polkit launch and one `snapper delete` per
  snapshot, where snapper deletes several in one call.
- **Merging across configs**: one `snapper delete` names one config.

## 2026-10-30 — D249: without snapper, the raw btrfs listing is read-only

When the helper lists through `btrfs subvolume list -s` (D240's snapper-absent
rule), the screen renders one read-only panel per filesystem, named
`Subvolumes on <mount>`, with each subvolume's ID and path in mono. It has no
toggle, no Include control and no Will run line. A filesystem whose listing
failed shows its error inside its own panel. No Items are inserted into the
Scan, so no Plan can name one, and raw `btrfs subvolume delete` stays off the
allowlist (D12).

Rejected:

- **Deleting raw subvolumes**: without snapper Leteo cannot tell a snapshot a
  tool still manages from one the system boots, and D12 keeps the command off
  the allowlist.
- **Hiding the listing**, which would leave the user unable to see what may be
  pinning deleted data.

## 2026-10-30 — D250: the stale gated note leaves Will run (amends D189)

D189 had Will run add a note, "Gated Steps are not available yet — Leteo
cannot run them in this release.", when any listed line was gated. That has
been false since gated Steps run through `pkexec` (D172). `CategoryTable` no
longer shows it, on every screen. A gated line keeps its lock in place of `$`
and its verbatim command, as D189 says.

Rejected:

- **Rewording the note**: the review sheet and the Run already show each Gate
  before it runs, so Will run needs no note of its own.

## 2026-11-06 — D251: a snapshot is selectable only on the Volume its config is on (amends D247)

A Run reads the space it frees on the scanned Volume, and a snapshot Item's
path, `snapper:<config>/<n>`, names no mount, so the Reconciliation measured
the Volume's first mount whatever filesystem the snapshot was on. Scanning an
ext4 data Volume and deleting `root` snapshots read "actually freed" on the
data disk.

The user asked, in this rework, for the helper to read each config's
`SUBVOLUME`, a root-side change. `snapshot-list` now reads, for each config it
lists, that config's file in `/etc/snapper/configs`: the same validated name,
looked at without following a symlink and read only when what was opened is
that same regular file, at most 64 KiB. It runs no new command, and there is no
new op, polkit or capability change; `SNAPPER_LIST_COLUMNS` and the
`snapper-delete` re-check are unchanged. The text is parsed in core by
`adapters::snapper::config_subvolume`, which takes one exact
`SUBVOLUME="<absolute path>"` line, and the document's `ConfigListing` carries
it as `subvolume`, `null` when the file cannot be read or the line is missing,
repeated or malformed. A document from an older helper has no `subvolume`, and
parses with every config's placement unknown.

`list_snapshots` places each config against the stored Scan's Volume with the
pure `config_placements`: the config's subvolume belongs to the deepest mount
point of `/proc/self/mountinfo` that holds it, and the config is on the Volume
only when that mount is one of the Volume's mounts and the Volume is btrfs.
Every snapshot of a config that is not on the Volume is still listed, amber,
with `unavailable` set after any protected reason:

- on another Volume: "Its config's subvolume is on another Volume; scan that
  Volume to delete it.";
- a Volume that is not btrfs: "The scanned Volume is not btrfs; scan the Volume
  this snapshot is on to delete it.";
- no subvolume, or a mount table that cannot be read: "Leteo can't tell which
  Volume this config is on."

`Plan::from_selection` refuses an unavailable Item, so a deletable snapshot is
always on the scanned Volume, and the Volume's first mount measures the right
filesystem. D247's path is unchanged: only the mount point is read, never a
subvolume path.

Rejected:

- **Measuring the snapshot's own mount in the Reconciliation**, which would
  have a Run read and report a Volume the user did not scan.
- **Adding snapper's `subvolume` column**, an `SNAPPER_LIST_COLUMNS` change
  unverified against the installed snapper.
- **Hiding off-Volume snapshots**, which would leave the user unable to see
  what may be pinning space.

## 2026-11-10 — D252: a FileEntry is sized on disk and carries its mtime

`FileEntry`, the input of the file post-passes (D238), was sized by the file's
own length. It is now sized as the walk and D79 count, on disk:
`st_blocks * 512`, read from the `lstat` the walk already makes. It gains
`modified: Option<i64>`, the file's mtime in Unix seconds, `None` when it was
not read. The walk sets both for every file it keeps, with no extra syscall.

- `vm_image` and `large_file` give an Item the staleness
  `EvidenceMtime { file: <file name>, at: <mtime> }` when `modified` is set,
  and Unknown otherwise. The Items are amber, so the mtime is shown, never used
  to pre-select (D16).
- **A sparse VM image is measured by what it holds.** One whose length is over
  1 GiB but whose blocks on disk are 1 GiB or less is no longer a `vm-image`
  Item. Removing it frees only its blocks, and that is the figure the
  Reconciliation reads; listing it by its length would promise space no Run
  can free.
- No serialised shape changes: the mtime travels in the existing
  `Staleness::EvidenceMtime`, and `SCAN_CACHE_SCHEMA_VERSION` stays 4.

Rejected:

- **Ranking by length**, as `ls -l` does, which a sparse disk image inflates
  and which `unclaimedBytes` (D79) never counted.

## 2026-11-10 — D253: the largest unclaimed files are the 50 largest over 512 MiB on disk

`large_file::largest` is a pure post-pass, like `vm_image` (D238), that lists
the files no other Item holds, under **Large files & games**:

- **Threshold.** A file is listed only when its on-disk size (D252) is
  strictly above `THRESHOLD_BYTES`, 512 MiB. Exactly 512 MiB is not.
- **Limit.** At most `LIMIT`, 50, Items: the largest by on-disk bytes, equal
  sizes ordered by path, ascending.
- **Hard links.** A file with more than one link is never a candidate. Its
  bytes count once, for the owner it is first seen under (D76), and removing
  one name frees nothing while another name holds it.
- **Claimed paths.** A file inside a claimed Item, by path component (so
  `/a/b2` is not inside `/a/b`), is that Item's and is left out. So is every
  vm-image Item: the engine adds them to `claimed` first, so no file is two
  Items. Files inside a directory a detector claimed, or a `~/.cache` entry,
  never reach the pass at all (D254).
- **Display safety.** A path that is not valid UTF-8, or that holds a control
  or bidi formatting character (`is_unsafe_display_char`), is left out, as
  `classify_with` refuses such a directory. The user could not be shown the
  exact path.
- **Item.** Each is amber `YourCall`, `detector: "large-file"`, removed by
  `RemoveTree`, so its command reads `rm -rf --one-file-system -- <path>`, and
  carries a note that no tool owns the file. It is **never pre-selected**: the
  user opts in, file by file (D16, AGENTS.md §2).

Rejected:

- **Every file over the threshold**, unbounded, which grows with the Volume
  and would hold every candidate in memory during the walk.
- **Emerald for old files**: nothing regenerates a file no tool owns, so its
  age says nothing about whether it is safe to remove.

512 MiB and 50 are the spec's defaults. Its Open Question 2 leaves other
values, such as 1 GiB or 20, to the user; changing them edits only the two
constants and their tests.

## 2026-11-10 — D254: the walk feeds vm-image and large-file, which Settings can turn off

This closes D238's follow-up for `vm_image`; `libvirt` is still not fed, and
nothing runs `virsh vol-list`.

- **Bounded candidates.** While it lists a directory no detector claimed,
  the walk keeps each single-link regular file on the Scan's device, outside
  every excluded path and above a floor (`FileFloors`), as a `FileEntry`. A
  file with a `vm_image::EXTENSIONS` extension over 1 GiB is an image
  candidate, kept by path; any other file over 512 MiB is a large-file
  candidate. The large-file candidates are a top-`LIMIT`, kept per directory
  and merged on the coordinator, so their number never grows with the Volume.
  Only a candidate's path is allocated, and symlinks are never followed.
- **Order.** After `claimed` is built and the `~/.cache` remainder has run,
  `vm_image::images` runs first, over the image candidates, then
  `large_file::largest` over both lists, with every vm-image Item claimed.
  An image `vm_image` leaves out, such as one in a libvirt images directory,
  may still be listed by `large-file` while `libvirt` is not fed.
- **Settings** (D197). `detector_infos()` lists `vm-image` and `large-file`
  after `cache-remainder`, both amber under Large files & games, so the
  Settings screen offers a toggle for each and `disabled_detectors` may name
  them. A disabled pass has no result in the report. A disabled `vm-image`'s
  images are still claimed, so they do not move into `large-file`.
- **Report.** Each enabled pass gives one `CategoryResult` after
  `cache-remainder`, `vm-image` then `large-file`, listed even when it found
  nothing. Every Item is one file, so its size is complete.
- **`unclaimedBytes`** (D79). Their Items are files the walk counted, so they
  are subtracted, as `cache-remainder`'s are. A disabled pass subtracts
  nothing.

Rejected:

- **A `Vec` of every file the walk reached**, which grows with the Volume.

## 2026-11-10 — D255: a rescan of vm-image or large-file is an unknown Category

`rescan` of `vm-image` or `large-file` returns `ScanError::UnknownCategory`, as
for any id that is neither a registry detector nor `cache-remainder`. A rescan
starts from a Category's last Item paths and its detector's known roots (D80),
but these files are found by the whole walk: a file that grew elsewhere on the
Volume would never be seen. A new Scan refreshes them.

Rejected:

- **A partial re-walk from the last Items**, which would show a list that
  can miss a larger file, under a heading that promises the largest. No
  screen calls `rescanCategory` today.

## 2026-11-10 — D256: a file Item is removed as a tree, a known risk left for a Gate

A `vm-image` or `large-file` Item is removed by `CleanMethod::RemoveTree`,
`rm -rf --one-file-system -- <path>`, the method every walked Item uses.
Preflight checks that the path still exists, is not a symlink, is on the
scanned Volume and is not protected, but not that it is still a file. If a
listed file is replaced by a directory between the Scan and the Run, that
directory is removed recursively.

This feature leaves the Run and preflight code unchanged: a file-kind check in
preflight, or a file-only `CleanMethod` such as `rm --`, is a new deletion code
path, which AGENTS.md §6 gates. Spec Open Question 1 records the choice for
the user: accept and document the risk, or approve one of those in a
follow-up.

Rejected:

- **Changing the deletion path in this feature** without the §6 approval.

## 2026-11-10 — D257: a disabled detector's subtree offers no file candidates (amends D254)

D254 had the walk keep file candidates in every directory no detector
claimed. A directory a disabled detector would claim is one of those (D197),
so turning `ollama` off moved its multi-GiB blobs into `large-file`, with a
`rm -rf` command that bypasses D190's refusal. Now:

- **A disabled detector's directory** (`claimed_by_disabled`) still keeps its
  bytes unclaimed, as D197 says, but offers no file in its subtree to
  `vm-image` or `large-file`. An enabled detector may still claim inside it.
- **`~/.cache` with `cache-remainder` off.** A `~/.cache` entry that is not
  sized as a remainder entry offers no file in its subtree either, so turning
  the remainder off does not move those files into `large-file`.
- The walk carries this as `offers_files` on each `Unit`, which a
  `Decision::Descend` can only turn off for the subtree below it.

This implements D197's "a disabled detector is as if absent" for the file
passes: the space the user turned off stays out of every Category.

Rejected:

- **Letting the file passes list a disabled detector's files**, which D197
  already rejected for the remainder: it brings back the space the user turned
  off, under a command its own detector would refuse.
- **Claiming the disabled detector's directory** so its bytes leave
  `unclaimedBytes`, against D197: bytes nothing enabled claims count there.

## 2026-11-10 — D258: large-file leaves out Steam's files and both libvirt images directories (amends D253, D254)

D17 says Leteo never edits Steam's library files, and no detector claims them,
so D253 listed every game asset over 512 MiB as a largest unclaimed file, with
a note that no tool owns it. `large_file::largest` now leaves out:

- **Steam's files** (D17): any path with a `steamapps` component, matched
  ignoring ASCII case, which every Steam library folder keeps its games under,
  the Flatpak's included; and anything under `~/.local/share/Steam` or
  `~/.steam`. `libraryfolders.vdf` is not parsed, so a file Steam keeps in a
  library folder outside a `steamapps` component would still be listed.
- **Both libvirt images directories**, `libvirt::session_dir(home)` and
  `/var/lib/libvirt/images`, as `vm_image` already does, so a file whose pool
  libvirt tracks is never removed behind its back. This closes D254's caveat
  that such an image may be listed by `large-file` while `libvirt` is not fed.

Rejected:

- **A D-entry superseding D17** to let the user remove a game's files, which
  breaks the game and which Steam would re-download.
- **Parsing `libraryfolders.vdf`**, a reader of another app's state for a case
  the `steamapps` component already covers.
- **Listing Steam's files under the note that no tool owns them**, which is
  wrong: Steam owns them.

## 2026-11-10 — D259: only a file home's owner owns is a large-file candidate

A whole root Volume offered `/swapfile` and package files under `/usr` or
`/opt` as largest unclaimed files: wrong to say no tool owns them, and the
user's unprivileged `rm` cannot remove them. The walk now keeps a file as a
large-file candidate only when its `st_uid`, read from the `lstat` it already
makes, is the owner of `input.home` (`FileFloors::uid`). The engine always sets
it; a home that cannot be `lstat`ed filters nothing. Image candidates and every
byte count ignore it.

Home's owner stands in for the user because `std` has no `getuid`, and `libc`
is a new dependency, an AGENTS.md §6 Gate.

Rejected:

- **Adding `libc` for `getuid`** without the §6 approval.
- **Leaving out `/usr`, `/opt` and `/boot` by path**, which misses system
  files elsewhere, such as `/swapfile`, and keeps nothing the user owns there
  out.

## 2026-11-10 — D260: vm-image and large-file share one staleness helper

`vm_image` and `large_file` each had a private copy of the same function: a
file Item's staleness is `EvidenceMtime { file: <file name>, at: <mtime> }`
when the walk read its mtime, and Unknown otherwise (D252). Both now call
`detectors::file_staleness(&FileEntry)`, beside `FileEntry`, so the two
passes cannot drift apart.

Rejected:

- **A copy in each pass**, which a change to one would leave behind in the
  other.

## 2026-11-11 — D261: a Move Step's final `rm -- <source>` is the one deletion path this feature's §6 approval covers

The feature was commissioned as "copy, verify, then remove". That is the
user's approval at the AGENTS.md §6 Gate for one new deletion code path, as
D172 recorded for `pkexec`: the final `rm -- <source>` of a Move Step. It
runs only after `cp`, `sync` and `cmp` have all exited 0 in the same Step, and
only on a `vm-image` or `large-file` Item's own file. This carries out D17's
user-level copy-verify-remove Steps, and ends DESIGN Departure 62's wait for
approval.

The approval does **not** cover:

- **deleting a partial or failed destination file** (D267);
- **a file-only `rm` for ordinary removals**: a removed file Item still uses
  `RemoveTree`, and D256 stands as it is;
- **any `leteo-helper` or `PrivilegedOp` change**;
- **any new dependency**, npm or cargo;
- **any change to `src-tauri/capabilities/`**.

Each of these still needs its own approval at the Gate. If the user did not
mean to approve the `rm`, the remove argv and its tests are dropped and the
Step stops at copy and verify (spec Open Question 1).

Rejected:

- **Reading the approval as covering every file removal**, which would quietly
  replace D256's `RemoveTree` without the user deciding it.

## 2026-11-11 — D262: a Move Step runs as the user and is approved at the Review sheet

A Move Step runs as the user: `needs_root()` is `false`. It is not counted as
gated in any summary, and its copy never mentions polkit or admin rights. The
UI draws it in the amber "user's decision" tone with a **Move** badge. The
user approves it at the Review sheet, where its exact argvs are shown, and the
Plan fingerprint binds that approval to those argvs and the destination. There
is no new pause inside the Run, and `GateCard` is unchanged.

Rejected:

- **An in-Run Gate before the `rm`**, a second approval of argvs the user has
  already seen, and a Gate that today means polkit (D172).
- **Counting the Move as gated**, which would tell the user it needs admin
  rights when it does not.

## 2026-11-11 — D263: root-owned images cannot be moved

No `PrivilegedOp` carries a path (D12), and adding one is a `leteo-helper`
change D261 does not cover. So a Move runs only with the user's own rights,
and an image the user cannot remove, such as one under
`/var/lib/libvirt/images`, cannot be moved. Those system images are not listed
at all (D258).

Rejected:

- **A `move-file{source, destination}` op in the helper**, the first op to
  take a path, against D12.

## 2026-11-11 — D264: a Move Step runs four pinned argvs

`<src>` is the Item's path and `<dst>` is `<targetDir>/<file name of src>`.
The programs are bare names, as the existing `USER_PROGRAMS` rows use, run in
this order, with no shell, cwd `/`, `PATH=/usr/bin` and stdin null:

1. `cp --no-dereference --no-target-directory --no-clobber --sparse=auto --preserve=timestamps -- <src> <dst>`
2. `sync --data -- <dst>`
3. `cmp --silent -- <src> <dst>`
4. `rm -- <src>`

The Run stops at the first non-zero exit, so `rm` runs only after the other
three succeed.

- **`--no-clobber`, not `--update=none-fail`.** `--update=none-fail` needs
  coreutils 9.5 or later, and CI's `ubuntu-22.04` runner has 8.32. On 9.7
  `--no-clobber` prints a deprecation warning, and it may exit 0 when it skips
  an existing file. That stays safe: preflight refuses an existing `<dst>`,
  and if a file appears there after preflight, `cmp` finds it differs and
  fails, so `rm` never runs.
- **`--preserve=timestamps`, not `mode`.** `chmod` fails on exFAT and vfat
  targets, which are common on removable drives.
- **`--no-dereference` and `--no-target-directory`** keep `cp` from following
  a symlink or copying into a directory that happens to be named `<dst>`.
- **`sync --data`** flushes the copy before `cmp` reads it back.

These argvs are admitted only inside a Move Step, never as an Item's
`CleanMethod`.

Rejected:

- **`mv`**, which across filesystems copies and removes with no verify step
  between them.
- **`rsync`**, a new runtime dependency for one copy.

## 2026-11-11 — D265: the user picks the target Volume, and the folder must already exist

The user picks an eligible target Volume: not the scanned Volume, not one
mounted read-only everywhere, not a pseudo-filesystem. The Folder field is
pre-filled with that Volume's first mount target and can be edited. The folder
must already exist; Leteo never runs `mkdir`.

Rejected:

- **A native folder dialog**, which needs `tauri-plugin-dialog` and a
  `src-tauri/capabilities/` change, both AGENTS.md §6 Gates.
- **Creating the folder**, a write the user was never shown as a Step.

## 2026-11-11 — D266: a file fits when its size plus 64 MiB is at most the free space

The fit rule lives in `leteo-core`, pure: a file fits when
`needed + MOVE_HEADROOM_BYTES <= avail`, with `MOVE_HEADROOM_BYTES` 64 MiB, so
a move never fills the target to the last byte. On `vfat` a file whose
`needed` is over 4 GiB − 1 never fits, whatever the space.

- **In the picker**, `needed` is the Item's `size_bytes` from the Scan.
- **In preflight**, `needed` is the source's current `st_len` from a fresh
  `lstat`, its apparent length, which covers a sparse file that grows on the
  target, and `avail` is a fresh `df::avail` of the target folder.

`Item` and `FileEntry` do not change, so `SCAN_CACHE_SCHEMA_VERSION` stays as
it is.

Rejected:

- **Trusting the picker's numbers at Run time**: the file or the target may
  have changed since the Scan.
- **Allocated size as `needed`**, which undercounts a sparse file the target
  filesystem stores in full.

## 2026-11-11 — D267: a partial or failed destination file is never deleted

A destination left by a copy, sync or verify that failed, or by a Stop during
the move, is never deleted. `StepOutcome::MoveFailed` and `MoveStopped` carry
its `destination`, the Run shows that path, and the file is left for the user
to inspect or remove. The source is always kept in these cases.

Deleting it would be a deletion path D261 does not cover, on a path the user
was not shown as something to remove (AGENTS.md §2).

Rejected:

- **Removing the partial copy automatically**, which is tidier but deletes a
  file that was never listed for removal and may, after a race, not be the
  copy Leteo wrote.

## 2026-11-11 — D268: a Move lstats its destination after copy and again before `rm`

D264's argument for `--no-clobber`, "if a file appears after preflight, `cmp`
finds it differs and fails, so `rm` never runs", does not hold for a symlink to
the source. If `<dst>` becomes a symlink to `<src>` after preflight,
`cp --no-clobber` skips it and exits 0. `cmp` then follows it, compares the
source with itself and exits 0, and `rm -- <src>` removes the only copy. This
was reproduced with the pinned argvs on coreutils 9.7.

The four argvs stay exactly as D264 pins them. `run_move` in
`src-tauri/src/adapters/run/exec.rs` adds two checks of its own. It `lstat`s
the source before `cp` and keeps its device and inode. Neither check follows a
symlink:

- **After copy exits 0**, the destination must be a regular file, not a
  symlink. Its device and inode must differ from the source's, and it must not
  be on the source's filesystem by the preflight's `same_device`. Its device
  and inode are kept.
- **After verify exits 0**, the destination must still be a regular file with
  those same device and inode. The source must still be a regular file with
  its device and inode from before `cp`.

A check that fails ends the Step `move-failed` at `copy` or `verify`, with no
exit code and one line saying why. `rm` never runs, and the destination is left
as it is (D267). No new outcome or preflight result is needed.

The source's safety therefore no longer depends on `--no-clobber`'s exit
status when it skips an existing file. That status is 0 on 8.32 and on 9.5 and
later, and 1 on 9.2 to 9.4. Either way the Step fails before `rm`: at copy
when `cp` exits non-zero or the destination is not a separate regular file,
and at verify when `cmp` finds a planted file differs. A test runs the real
argvs against a planted destination on whichever coreutils the build uses.

On coreutils 9.3 and later, `-n` prints "behavior of -n is non-portable and may
change in future" on every Move. The warning appears in the Move's live output.
This is accepted while CI runs coreutils 8.32, because the replacement,
`--update=none-fail`, needs 9.5.

What is left open: a swap between the last `lstat` and `rm`. See
OPEN_QUESTIONS §18.

Rejected:

- **Verifying through a no-follow file descriptor**, e.g.
  `cmp -- <src> /proc/self/fd/N`. It would change D264's pinned argvs, the
  Review sheet and the fingerprint, and the swap window before `rm` would
  remain.
- **`--update=none-fail`**, which CI's coreutils 8.32 does not have.

## 2026-11-11 — D269: a Stop after `rm` removed the source ends the Move `done`

A Stop that lands while `rm -- <src>` runs may come after `rm` has already unlinked
the source. Until now the Step then ended `move-stopped` at `remove`, counted 0
deleted bytes, and the Run screen said "source kept; copy left at …", which was
false.

When the remove stage ends stopped, `move_stages` in
`src-tauri/src/adapters/run/exec.rs` now `lstat`s the source, without following it:

- **Nothing there (`NotFound`):** the Step ends `done`. Copy, sync and verify all
  exited 0 and both of D268's checks held, so the move is complete. `execute`
  counts its expected bytes as deleted, and `moved_bytes` counts them as moved.
- **Anything else** — the source is still there, or the `lstat` fails some other
  way: the Step stays `move-stopped` at `remove` and counts 0 bytes.

A `move-stopped` or `move-failed` at `remove` never promises the source is kept,
because `rm` may have removed it before it ended. The Run screen says "the source
may already be removed; copy left at `<destination>`". At `copy`, `sync` and
`verify`, it still says "source kept; copy left at `<destination>`", because no
command that removes the source has run yet.

**Process groups.** Each of a Move's four argvs is spawned in its own process
group, the way any Step's argv is. There is no single group for the whole Move.
A Stop signals the group of the stage that is running, and no later stage starts.

Rejected:

- **One process group for the whole Move.** Every stage is a separate program that
  starts only after the one before it has exited. So only one group is ever alive,
  and signalling it already stops the Move.
- **Making a `rm` that failed at `remove` with no source left `done` as well.** An
  `rm` that exits non-zero has reported an error. Its outcome stays `move-failed`,
  and its wording no longer promises the source is kept.

## 2026-11-11 — D270: a typed Move folder is held to the picker's pseudo-filesystem rule

`move_targets` leaves pseudo filesystems out of the target picker: `tmpfs`, `ramfs`
and every `fuse.*`, as `is_pseudo_fs` names them. But the Folder field can be edited
to any path after a target is picked (D265). Nothing after that checked the folder's
filesystem. `/tmp`, `/dev/shm` or `/run/user/<uid>` is often `tmpfs` on another
`st_dev` with room to spare, so all four stages exited 0 and `rm` removed the source.
The only copy then lived in RAM and was gone at the next reboot.

The rule is enforced at preflight, the one point every folder passes through,
however it was entered. `preflight_fit` in `src-tauri/src/adapters/run/preflight.rs`
already reads the folder's filesystem type from the live mount table at the folder
as resolved. It now refuses a type for which `is_pseudo_fs` holds, with
`destination-pseudo-fs` naming the folder and its type, before the size and space
checks. It still fails closed: a folder that no live mount holds stays
`unreadable`.

`fuseblk`, the type of FUSE-backed block filesystems such as NTFS through ntfs-3g,
is not `fuse.*` and stays an eligible target, as it is in the picker.

Rejected:

- **Checking the folder only in `MovePanel`.** A queued move reaches `build_plan`,
  `preflight` and `start_run` as IPC input, so a frontend check binds nothing.
- **Requiring the folder to lie on the Volume the user picked.** The Plan carries
  only the folder, not the picked Volume, so this would need a new IPC field and a
  fingerprint change. It is still open; the pseudo-filesystem rule closes the case
  that loses data.

## 2026-11-11 — D271: a Move folder on another subvolume of the source's filesystem is the same device

`destination-same-device` compared `lstat`'s `st_dev` of the source and the target
folder. Each btrfs subvolume reports its own anonymous `st_dev`, so a folder on
another subvolume of the source's filesystem passed. On Arch, `@` and `@home` are a
common layout: moving an image from `/home` to a folder under `/srv` copied it within
one filesystem and removed the source. No data was lost, but the Move freed nothing
while its Step reported `deleted_bytes`.

The third field of `/proc/self/mountinfo`, `major:minor`, is the device of the
filesystem's superblock. Every subvolume and bind mount of one btrfs filesystem
shares it. The pure parser in `crates/leteo-core/src/adapters/mountinfo.rs` now keeps
it verbatim as `Mount::device`, and `mount_at` picks a path's mount by the same rule
`fs_type_at` uses. The production `same_device` in
`src-tauri/src/adapters/run/preflight.rs` holds when the `st_dev`s are equal **or**
the live mounts that hold the source's resolved parent and the resolved folder have
the same device. It fails closed: when the `st_dev`s differ and the table cannot be
read or names no mount for either path, the result is the `unreadable` of
`/proc/self/mountinfo`.

The check after `cp` in `run_move` uses the same seam. It reads the live mount table
again just before the Move starts, so the copy is judged by the mounts of that moment.

Rejected:

- **Comparing filesystem UUIDs from `findmnt`/`lsblk`.** This would run two
  processes per preflight. The mountinfo device names the same filesystem and comes
  from the table preflight already reads.
- **Comparing the mountinfo source (`/dev/...`).** Two filesystems can show the same
  source string, such as `none` or `tmpfs`. The superblock device names one
  filesystem.

## 2026-11-11 — D272: a Steam game is an unavailable Item that only Steam removes

Steam games are listed in Large files & games, but Leteo never removes or edits
them (D17). `detectors::steam::games` is a pure pass over the text of each
library's `appmanifest_<appid>.acf` (parsed by `adapters::vdf`). It makes one
amber Item per game:

- its path is `<library>/steamapps/common/<installdir>`, shown only;
- its size is the manifest's `SizeOnDisk`, and its staleness the manifest's
  `LastPlayed`, or Unknown for a game never played;
- its `clean` is the new `CleanMethod::InSteam { actions }`, which has no
  command: "Uninstall in Steam" opens `steam://uninstall/<appid>` and "Move in
  Steam" opens `STEAM_MOVE_URL`;
- it is `unavailable` ("Uninstall or move it in Steam."), so it has no toggle,
  is never pre-selected, and a Plan refuses it. Were it ever marked available,
  its empty argv would still stop the Plan (`EmptyArgv`);
- it carries `Item::game`: the app id, the manifest's name and the library.

The pass can be turned off like the other passes, as `steam-game`. No engine
feeds it yet.

`STEAM_MOVE_URL` is `steam://open/storage`, Steam's storage manager, as the
ticket suggested. DESIGN.md draws `steam://nav/games/details/<appid>`. Neither
was checked against a real Steam client; the steam-opener-actions ticket
checks it, and it lives in one const so the fix is one line.

Rejected:

- **Listing a game with a `RemoveTree` clean**, which breaks the game behind
  Steam's back (D17, D258).
- **Leaving games out**, which hides the largest Items most gamers have.
- **A `ToolCommand` running `steam steam://uninstall/<appid>`**, which would
  make Leteo run Steam, and put it in a Plan.

## 2026-11-11 — D273: Proton prefixes and shader caches are claimed in every Steam library (amends D258)

Two registry detectors claim a directory named by an app id directly inside a
library's `steamapps/<dir>`, through the new `Signature::SteamLibraryChild`
(specificity 3):

- `proton-prefix`, `steamapps/compatdata/<appid>`: the game's Wine prefix.
  It holds the game's Windows user profile, where many games keep their
  saves, so it is amber with the note "Can hold save games.", and removed as
  a tree. It is orphaned — "game not installed" — only when
  `HostContext::steam_apps` is `Some` and lacks the app id. With `None`, the
  manifests were not read, and nothing is called orphaned. An app id with the
  high bit set is a non-Steam game added as a shortcut, which never has a
  manifest, so it is never orphaned. Being amber, an orphaned prefix is still
  never pre-selected.
- `steam-shader-cache`, `steamapps/shadercache/<appid>`: emerald, since Steam
  rebuilds it the next time the game runs, removed as a tree, and never
  orphaned. It is the one emerald detector in Large files & games. Its
  staleness is Unknown, so it is never pre-selected either.

The libraries are `steam::library_roots`: `~/.local/share/Steam`,
`~/.steam/steam` and the Flatpak's
`~/.var/app/com.valvesoftware.Steam/.local/share/Steam`, then
`HostContext::steam_libraries`, which the engine fills from
`libraryfolders.vdf` through `vdf::library_paths`. A relative path, one with
`..` or with an unsafe display character is dropped. The walk never follows
symlinks, so `~/.steam/steam` linking to the native root lists nothing twice.

This amends D258, which rejected parsing `libraryfolders.vdf`: the
`steamapps` component was enough to keep `large-file` out of every library,
but a prefix in a second library can only be found by knowing the library.
`large-file` is unchanged.

Rejected:

- **A `PathPattern` on the default roots**, which misses the prefixes and
  shader caches of a second library, where Steam keeps them beside the game.
- **Calling a prefix orphaned when the manifests were not read**, which would
  say "game not installed" of every prefix.
- **Calling a shader cache with no manifest orphaned**, which would pre-select it,
  as it is emerald. Left for when the engine reads the manifests.
- **Staleness from the newest child mtime**, which could pre-select a shader
  cache of a game played last week.

## 2026-11-11 — D274: a rescan refuses a root reached through a symlink (amends D273)

A rescan builds its roots by joining names: `known_roots` patterns, expanded
with `read_dir`. `read_dir` follows a symlink anywhere in the path, and
`lstat` only refuses one as the last component. So the `~/.steam/steam`
pattern reached the native library through the link, and a rescan of
`proton-prefix` or `steam-shader-cache` listed each directory a second
time, under the link. D273's "lists nothing twice" held for the walk only.

`walk_root_of` now `lstat`s every component between the walk root and the
rescan root and refuses the root if any is not a real directory. This covers
every detector's patterns, not only Steam's, and makes a rescan match the
walk, which never follows symlinks (AGENTS.md §2).

`appid` also refuses a zero-padded name: `compatdata/0570` is not app 570.

Rejected:

- **Dropping `.steam/steam` from the default roots**, which fixes only this
  one link and leaves every other pattern able to follow one.

## 2026-11-11 — D275: a Run on btrfs waits for the space to settle (supersedes D146's no-wait rule)

Supersedes the paragraph of D146 headed "btrfs is flagged, not waited for". The
rest of D146, and D147, are unchanged. btrfs returns freed extents to `statfs`
free space only at its next transaction commit, so a reading taken just after
the last Step under-reports what a btrfs Run freed.

**When it waits.** After the after reading, a Run waits for the space to settle
unless one of these holds, in which case it publishes at once, as before:

- the Volume captured at Scan time is not btrfs;
- `deleted_bytes` is 0;
- the before or the after reading has no value on any mount point;
- a Stop was already requested.

**How long: the deadline.** The commit interval C of a mount is the value of its
last `commit=<n>` option. It is 30 s when `commit=` is absent, `0` (btrfs's own
"use the default") or not a decimal `u64`. A bare `commit` and other keys, such
as `nocommit=`, are ignored. C is the largest interval across the mount points
the Run read, so the wait covers the slowest of them, and 30 s when none of the
Volume's mounts is among them. The deadline is C + 10 s. `commit=` is not
capped: `commit=300` waits 310 s, and a Stop always ends the wait.

**The poll.** Elapsed time comes from a monotonic clock (`Instant`), starting at
the first after reading, never from the Unix clock. Every 5 s the shell re-reads
`df` through `read_on_volume`, on the same mount points and devices as the
before reading; it never detects the Volume again. The last poll is clamped to
the deadline, so one reading is always taken at exactly the deadline, even when
5 s does not divide it. The wait sends a `RunEvent::Settling` with the interim
Reconciliation at its start and after each re-read that does not end it. Each
carries `settleBy`, the Unix time of the first after reading plus the deadline,
and `commitSecs` and `deadlineSecs` for the Run screen's countdown. Its
`mayStillBeSettling` is always true. Settling events never enter the Run's
output and are never recorded.

**When it ends: stability.** Core's pure `settled` ends the wait at the deadline,
or when a reading equals the one just before it and both were taken at least C
in. The match is exact equality of the first `Some` avail; there is no
tolerance. A failed re-read, with no value on any mount point, never replaces
the last good reading and never agrees with any reading, so without good
readings the wait runs to the deadline, which still ends it.

**Stop.** The wait sleeps in slices of at most 1 s and checks Stop before each,
so a Stop ends it within about a second. The Run then publishes the last good
reading, and `mayStillBeSettling` is true.

**What is published.** The `RunReport` and its `RunRecord` hold the final
reading; `measuredAt` and `endedAt` are the Unix time of that reading.
`start_run` resolves only after the wait, and the Run holds both busy slots
throughout, so a rescan or a new Run is refused meanwhile. `stop_run` works
during the wait.

**The flag's new meaning.** `mayStillBeSettling` is true only when, on a btrfs
Volume with something deleted, a Stop cut the wait short or a Stop requested
earlier skipped it: the numbers were published before btrfs settled. It is false
when the Volume does not settle, nothing was deleted, or the wait completed.
Records written before D275 keep their stored true for every btrfs Run, since
those Runs never waited. The `Reconciliation` shape and
`RUN_HISTORY_SCHEMA_VERSION` are unchanged. This answers OPEN_QUESTIONS §11
Question 2: a Run that freed nothing is no longer flagged. A Run that has ended
never reads Settling, and an all-Done Run reads Finished (amends D165); the
pill reads `Settling · N s` only during the live wait.

**df only.** `btrfs filesystem usage -b` is not adopted as a second figure. Run
unprivileged, with btrfs-progs v7.3, it exits 0, writes exactly one line to
stderr (`WARNING: cannot read detailed chunk info, per-device usage will not be
shown, run as root`) and still prints its `Overall:` block. That block's
`Free (statfs, df)` was byte-identical to `df -B1 --output=avail` read moments
later, so the only new number would be `Free (estimated)`, an estimate, not a
measurement of freed space. df stays the one figure, so `gainedBytes` and History
stay comparable with every past Run.

Rejected:

- **No wait, as D146 had it**, which reports most of a btrfs Run's freed space
  as not yet returned.
- **A tolerance for stability** (for example 1 MiB). Readings must agree, and a
  tolerance would call two readings agreeing while a commit is still pending. On
  a busy system df drifts, the early end rarely fires, and the deadline governs.
- **A cap on `commit=`** (310 s, since btrfs warns above 300 s), which would
  break "one commit interval plus 10 s" on such mounts. A Stop bounds the wait.
- **Waiting whenever the Volume is btrfs**, which holds up a Run that deleted
  nothing, or has no reading to compare, for an effect it cannot show.
- **Elapsed time from the Unix clock**, which can jump, and which tests hold
  constant, so the wait would never end there.
- **`btrfs filesystem usage` as a second figure**, for the reason above. If it
  is wanted later, it is a pure parser in core, `/usr/bin/btrfs` by absolute
  path, `None` on any failure, and an optional field.

## 2026-11-11 — D276: Steam moves and uninstalls its own games through `steam://` URLs

This carries out D17's Steam half. A `steam-game` row on Large files & games
(D272) hands the game to Steam: "Uninstall in Steam" opens
`steam://uninstall/<appid>` and "Move in Steam" opens `steam://open/storage`.
Leteo never moves a game's folder, deletes it, or edits Steam's library files;
Steam does the work, in its own window.

- **The grant.** `tauri-plugin-opener` (2.7.3) is registered, with its npm
  package `@tauri-apps/plugin-opener`. `src-tauri/capabilities/default.json`
  grants `core:default` plus `opener:allow-open-url` scoped to `steam://*`, and
  nothing else: no other scheme, no file path, no `open-path` or
  `reveal-item-in-dir`, and no `app`, so `openWith` is refused. Both §6 Gates,
  the dependencies and the capability change, were approved for this feature. A
  Vitest test pins the exact `permissions` array, so any widening fails the gate.
- **Move opens the storage manager.** Steam has no documented URL that moves one
  game. `steam://open/storage` is core's `STEAM_MOVE_URL`, where the user moves
  a game to another library; the artboard's `steam://nav/games/details/<appid>`
  only opens the game's page (DESIGN.md Departure 61). Neither URL has been
  checked against a real Steam client.
- **Is Steam installed.** A new read-only command, `steam_installed() ->
  Result<bool, String>`, answers from a `src-tauri` adapter: true when an
  executable `steam` is in an absolute `PATH` entry, or when
  `com.valvesoftware.Steam` is a directory under `/var/lib/flatpak/app/` or
  `$HOME/.local/share/flatpak/app/`. It runs no process. The screen asks it once
  on mount, so a cached Scan never decides it, and a rejection counts as
  installed. When it is false, both buttons are disabled with a cyan hint. It is
  not a `ScanReport` field, so core, the scan cache format and the fixtures are
  unchanged.
- **URLs are built in one place.** Only `src/lib/steam.ts` builds a `steam://`
  URL: the storage URL is a fixed string, and the uninstall URL is built from an
  app id that must be an integer from 1 to 4294967295 written in plain digits,
  or the call rejects before opening anything. The row takes its labels and
  their order from `item.clean.actions` and its app id from `item.game`, but
  never opens an action's `url`. Biome's IPC rule bans
  `@tauri-apps/plugin-opener` outside `src/lib/` and tests, as it bans
  `@tauri-apps/api`.

No engine feeds `steam-game` Items yet (D272), so the running app shows no game
rows until it does.

Rejected:

- **Leteo moving a game's folder and rewriting `libraryfolders.vdf`.** That
  edits another app's files behind its back (D17), and Steam already moves a
  game between libraries itself.
- **A broader opener grant** (`opener:default`, or `http(s)` URLs). The app needs
  `steam://` only; anything wider lets a compromised webview open arbitrary
  links or paths.
- **Passing `clean.actions[].url` to the opener.** That URL arrives as data, from
  a Scan or the scan cache, so the opener would open whatever a tampered report
  held, limited only by the scope. The wrapper builds the URL from a validated
  app id instead.
- **A failed `openUrl` as the not-installed signal.** The opener hands the URL
  to `xdg-open`, which runs detached, so a missing `steam://` handler need not
  surface as a failure; the buttons would stay enabled with nothing to answer
  them.

## 2026-11-12 — D277: a finished Run checks for snapper snapshots that may pin its freed space

After a Run on btrfs, part of what was deleted may not come back because a
snapper snapshot still holds it. The Run screen now offers a check that lists
the snapper snapshots that may pin the space not yet returned, and lets the
user prune them through a new reviewed Plan. This builds the Reconciliation
board's "Pinned by snapshots" panel (DESIGN.md Departure 30, now retired).

- **A post-Run query-Gate row, not a Plan Step.** The check, "Check snapper
  snapshots pinning freed space", is the last row of the Run screen's Steps
  list, shown once `start_run` has resolved, so after D275's settle wait. It
  cannot be a Plan Step: a `Plan` is fingerprinted and built only from Scan
  Items, `RunReport.steps` is one per Plan Step, `RunRecord.planned_steps`
  mirrors the Plan, and a Plan never holds a query op (D18, D243). The row
  reuses the Snapshots screen's query Gate instead: its card is the Gate card
  with the `snapshot_listing_gate` launch and ops, and **Authenticate** calls
  `authenticateListing()`, which invokes `list_snapshots` and so launches
  `snapshot-list` then `qgroup-show`. No command, op or capability is added,
  and nothing is listed until the user presses Authenticate (D240, D242).
  **Skip** invokes nothing and the row reads Skipped, not Failed.
- **When it is offered.** `needsPinCheck` in `src/state/pinned.ts`: the Run is
  done, its Volume is btrfs, its Scan reported snapper configured, Not yet
  returned is measured and above 0, and at least one done Step deleted a path
  that is not a `snapper:` identifier. It is offered even when the Run is
  flagged `mayStillBeSettling`; the "may still change" line stays beside it.
- **The Run remembers its Volume.** `beginRun` copies the held Scan report's
  `volume` and `snapperConfigured` into `RunState`, so the check judges the
  Run's own filesystem even if the user switches Volume afterwards.
- **"Taken before the Run" is local time.** Snapper writes dates as local
  wall-clock `YYYY-MM-DD HH:MM:SS`. The webview parses them strictly with the
  local `Date` constructor (`snapperDateMs`; anything else, such as snapshot 0's
  empty date, is left out) and compares them with the Run's `startedAt`,
  truncated to its second. A snapshot dated in that same second counts as
  before, since it may pin. The webview and snapper are assumed to share one
  time zone: a date in the hour a DST change repeats, or a time zone changed
  between the snapshot and the Run, can be judged on the wrong side.
- **Coverage is by owning mount.** A snapper config covers a deleted path when
  its `SUBVOLUME` equals the deepest mount target of the Run's Volume that
  holds that path, compared component by component, the rule
  `deepest_mount` and `touched_mounts` use. So a file under
  `/var/cache/pacman/pkg` on its own mount is not covered by `root`
  (`SUBVOLUME=/`), and `/homes/x` is not under `/home`. A config whose
  subvolume is unknown covers nothing. For this, `SnapshotsView::Snapper`
  gains `configs`, every config of the listing with its subvolume, in listing
  order, failed ones included.
- **Prune is a new reviewed Plan** (D246). The "Pinned by snapshots" panel keeps
  its own selection, empty at first and never pre-selected; it does not touch
  the global selection. Every toggle is amber, and a snapshot `snapper-delete`
  refuses keeps its disabled toggle and reason. **Prune selected** hands the
  chosen `snapper:<config>/<n>` paths to App's review route, the one Retry uses,
  so the Overview opens the review sheet and `build_plan` merges them into one
  gated `snapper-delete` Step per config. Nothing runs until the user presses
  Start run, and the prune Run is an ordinary Run with its own Reconciliation
  and History record.
- **Sizes only with quotas already on.** With quotas on, a row shows its
  exclusive size when the reading is whole. Otherwise every row reads "may pin
  this", and the panel shows the Run's Not yet returned as the total, with the
  note that sizes need btrfs quotas, which Leteo does not enable (D18).
- **One listing store, a per-Run decision.** The row and the Snapshots screen
  share the listing store on purpose: a listing is a Scan-wide fact and both
  put the same Category into the Scan. The row keeps its own decision, pending,
  skipped or authenticated, keyed by the Run's `startedAt`, and the panel
  appears only after this Run's Authenticate, so a listing made before this Run
  is never shown as its result.
- **Not in History.** The check is not a Plan Step, so a Run's History record
  does not mention it. Only a prune Run is recorded.

Rejected:

- **A Step appended inside the backend Run.** It would change the fingerprinted
  Plan, `RunReport` and `RunRecord`, and put a query op in a Plan.
- **Enabling btrfs quotas** to size every snapshot. Leteo never turns quotas on
  (D18); with them off, every row says "may pin this".
- **A time-zone crate** to read snapper's dates in Rust. It is a new dependency
  (an AGENTS.md §6 Gate), and core may hold no date code; the webview already
  knows the local time zone.
- **A separate snapshot Plan path.** Pruning goes through `build_plan`, the
  review sheet and `start_run`, as the Snapshots screen's selection does, so no
  second deletion path exists.

## 2026-11-12 — D278: poetry's cache is removed by child; conda envs are pinned by `--prefix`

The Python detectors gain poetry and conda, as three pure detectors.

- **poetry.** `poetry` claims `cache/` and `artifacts/` of the cache dir,
  `~/.cache/pypoetry` by default or the path the host supplies under
  `POETRY_CACHE` (as `poetry config cache-dir` reports it; no host fills it
  yet), as one emerald Package caches Item each, removed with `rm`. Poetry has
  no flag that pins the cache dir it clears, so `poetry cache clear` would clear
  whatever its config or `POETRY_CACHE_DIR` resolves, which the Plan cannot
  check (D67). It also clears only `cache/repositories/<repo>`, never
  `artifacts/`, so the space shown and the space freed would differ.
  `virtualenvs/` is never claimed: its venvs hold `pyvenv.cfg` and no manifest,
  so `python-venv-unmanaged` lists each as the user's call. The `~/.cache`
  remainder skips `pypoetry/`, since it holds claimed Items.
- **conda package cache.** `conda-pkgs` claims `pkgs/` under each conda root in
  home (`~/miniconda3`, `~/anaconda3`, `~/miniforge3`, `~/mambaforge`,
  `~/.conda`) as an emerald Item, cleaned by `conda clean --all -y` with conda on
  the host, else by `rm`. That command names no tree, like `bun pm cache rm`
  (D221): the Plan's allowlist takes it with nothing after it, and two such
  Items merge into one Step.
- **conda environments.** `conda-env` claims each `envs/*` under the same roots
  as its own amber Item, never pre-selected. With conda on the host it is
  removed by `conda env remove -y --prefix <env>`; the allowlist row requires
  `--prefix` and admits nothing else, and the prefix goes through the
  remove-path rule. `-n <name>` is refused: a name resolves against the
  `envs_dirs` of whichever conda is on `PATH`, so with two roots each holding
  an env of that name it could remove the one not shown.
- **Roots under `/opt`** are root-owned and not claimed; removing them would
  need polkit, a §6 Gate.

Not verified: the poetry and conda command syntax was not checked against
their docs or a real install (no network, neither tool installed). A Step runs
with `PATH=/usr/bin`, so a `conda` only in `~/miniconda3/bin` is not found
there, as with uv today; and `CONDA_PKGS_DIRS`/`CONDARC` are not yet removed
from a Step's environment.

Rejected:

- **One poetry Item at the cache dir.** It would bundle every poetry venv into
  a pre-selectable emerald row.
- **`conda env remove -n <name>`.** See above.

## 2026-11-12 — D279: Gradle and Maven output is removed with rm; maven-target yields to cargo

The Java/Kotlin detectors add Gradle and Maven as five pure detectors in
`detectors/gradle.rs` and `detectors/maven.rs`, listed in `REGISTRY` right after
`cargo-target`. Every Item is emerald (Regenerates) and removed with
`rm -rf --one-file-system -- <path>`, which the Plan's `rm` row already takes.

- **Caches.** `gradle-cache` claims `~/.gradle/caches` and
  `~/.gradle/wrapper/dists` as one Package caches Item each, with a note to stop
  any running daemon (`gradle --stop`) first. `maven-repository` claims
  `~/.m2/repository`. `~/.gradle` and `~/.m2` themselves are never claimed: they
  hold `gradle.properties`, `init.d` and `settings.xml`, which nothing
  regenerates.
- **Project output.** `gradle-build` claims `build/` and `gradle-project-cache`
  claims `.gradle/` beside a `build.gradle` or `build.gradle.kts` regular file
  (a symlink or directory by that name does not count). `maven-target` claims
  `target/` beside a `pom.xml` regular file. All three are Build artifacts, so
  they get the Owner and ProjectGroup of their repository like any other.
- **`~/.gradle` refusal.** `gradle-project-cache` never claims `~/.gradle`, even
  beside a `~/build.gradle`: a stray build script in home would otherwise turn
  the Gradle user home, credentials included, into one pre-selected Item. The
  walk descends instead and finds the two caches.
- **The `target/` marker rule.** cargo also writes `target/`. `maven-target`
  refuses one whose parent holds a `Cargo.toml`, or that holds a `CACHEDIR.TAG`
  written by cargo, even beside a `pom.xml`; `cargo-target` lists it. It reads
  `CACHEDIR.TAG` through its own `files_to_read`, so it does not rely on
  `cargo-target` being registered. A tie at specificity 2 would also go to
  `cargo-target` by registry order.
- **Not followed yet.** `GRADLE_USER_HOME` and Maven's `maven.repo.local` /
  `settings.xml` `localRepository` can move the caches. No host probe fills a
  `tool_paths` key for them, so the fixed `~/` paths are used; a later probe
  can switch to `Signature::ToolPath`/`ToolPathChild` as poetry does (D278).
  A Gradle subproject with no build script of its own has a `build/` this rule
  does not claim: claiming one without a marker risks taking non-Gradle output.

Not verified: no Gradle or Maven install was available and there was no
network, so the paths are from the tools' documented defaults, not a real
home.

Rejected:

- **`./gradlew clean`.** Executability is not in `DirEvidence`, so the core
  cannot tell a `gradlew` is runnable. The Plan admits only bare program names
  or `/usr/bin/<name>`, and a Step runs from `/`, so `./gradlew` would resolve
  to `/gradlew`. It runs the repository's own build scripts and may download a
  distribution. And `clean` removes what the build configures, every
  subproject's `build/` but never `.gradle/`, so the tree removed would differ
  from the tree shown (D64, D278).
- **`mvn clean`.** The same: it runs the project's plugins and removes what the
  build configures rather than the claimed path.
## 2026-11-13 — D280: Go's build and module caches, cleaned by `go clean` only at a probe-reported path

`go-build` claims `~/.cache/go-build` and `go-mod` claims `~/go/pkg/mod`, each as one
`Regenerates` Item in Package caches with Unknown staleness, never orphaned, beside
uv and pip.

- **Tool-path keys and a pure probe parser.** Each is a `ToolPath` with its own key,
  `GO_BUILD_CACHE` (`go-build-cache`) and `GO_MOD_CACHE` (`go-mod-cache`), and the
  default above. `adapters::go_env::path` reads one `go env GOCACHE` or
  `go env GOMODCACHE` line into the path to put under the key: one non-empty,
  absolute line with no `..` and no unsafe display character, else `None`
  (`off`, empty output, a relative path, several lines). Core runs nothing, and no
  shell probe fills either key yet (OPEN_QUESTIONS §16), so until one does every
  Item takes the fallback below.
- **`go clean` needs the probe's path.** `go clean -cache` and `go clean -modcache`
  take no path: go removes whatever cache its environment and
  `$XDG_CONFIG_HOME/go/env` resolve. So the detectors use them only when `go` is on
  `PATH` **and** the host reported the claimed path under the key. With `go` but no
  probe path, go would remove a tree nobody was shown, so the Item falls back.
- **`CleanMethod::ToolCommandAt { argv, path }`.** A tool command that names no
  tree, carrying the tree the probe reported. Its `commands()` is `[argv]`; its
  `display()` is the quoted argv then `  # <quoted path>`, a shell comment, so the
  line runs the same in a shell and still shows the path. The Plan reads `path` as
  the removed tree, so it passes the remove-path refusals (home, `/`, a mount
  point, relative, `..`) and the overlap check, and the argv's own trees are
  checked too unless the program is `go`. A bare `ToolCommand` running `go` names
  no tree and is refused as `MissingOperand`.
- **`CleanMethod::RemoveReadOnlyTree { path }`**, the module cache's fallback.
  go writes the module cache read-only, so `rm -rf` alone fails partway. It runs
  `chmod -R u+w -- <path>` then `rm -rf --one-file-system -- <path>`, shown joined
  by ` && `. The build cache is writable and falls back to plain `RemoveTree`.
- **`StepKind::UserCommands { argvs }`.** `build_step` used only the first argv of a
  user CleanMethod, so a two-argv method would have shown `chmod … && rm …` but run
  only `chmod`. A user CleanMethod with more than one argv now builds a
  `UserCommands` Step holding all of them, in order; one argv still builds
  `UserCommand`. The Run maps it to `RunStep { argv, then }` and runs each argv in
  turn through `run_command`, sharing one output, starting the next only once the
  one before ended done: the `rm` never runs when the `chmod` failed. Its removed
  operands are the union of its argvs' trees. It is fingerprinted under a new tag,
  `3`, which leaves every earlier encoding as it was, so `FINGERPRINT_VERSION`
  stays `v2`.
- **Three allowlist rows (Gate, approved).** `USER_PROGRAMS` gains
  `go clean -cache` and `go clean -modcache`, each `Tail::Empty`, and
  `chmod -R u+w --` with `Tail::Operands`; `command_trees` reads `chmod`'s operands,
  so they are path-checked. Each new runnable command is an AGENTS §6 Gate; the
  feature brief named `go clean -cache`, `go clean -modcache` and the
  `chmod -R u+w` + `rm -rf` fallback, which is the user's approval of these rows, as
  in D234. If the approval is withdrawn, the rows go and the detectors fall back to
  `RemoveTree`, which then fails partway on the module cache.

Known gaps:

- **Pinning.** `go clean` re-resolves its cache at Run time. If the user changes
  `GOCACHE` or `GOMODCACHE` between Scan and Run, a different tree goes; the same
  class of gap as `bun pm cache rm` (OPEN_QUESTIONS §7). A Run-time re-probe
  belongs to the future probe runner.
- **`chmod -R` crosses mounts.** chmod has no `--one-file-system`, so a filesystem
  mounted inside the module cache would get `u+w`: permissions only, since the
  `rm` that follows stays on one filesystem, and the Plan already refuses a path
  that holds a known mount point.

Rejected:

- **`env GOMODCACHE=<path> go clean -modcache`** to pin the tree: `env` is a
  wrapper the shell rule refuses.
- **`find <path> -xdev -exec chmod …`** to keep chmod on one filesystem: the `find`
  row refuses every `-exec`.
- **Two Steps for `chmod` and `rm`.** The Plan would need a dependency between
  them, and the user approves one removal, not two.

## 2026-11-17 — D281: Ruby, Composer and Dart/Flutter detectors; `Candidate::grandparent`

Seven pure detectors in `detectors/ruby.rs`, `composer.rs` and `dart.rs`, listed in
`REGISTRY` right after `maven-target`:

| id | claims | Category | Safety |
|---|---|---|---|
| `ruby-gems` | `~/.gem/ruby/*`, `~/.local/share/gem/ruby/*` | Package caches | YourCall |
| `bundler-vendor` | `bundle/` in a `vendor/` below a `Gemfile.lock` | Build artifacts | Regenerates |
| `composer-cache` | `COMPOSER_CACHE`, else `~/.cache/composer` | Package caches | Regenerates |
| `composer-vendor` | `vendor/` beside `composer.lock`, no `Gemfile.lock` | Build artifacts | Regenerates |
| `pub-cache` | `PUB_CACHE`, else `~/.pub-cache` | Package caches | Regenerates |
| `dart-tool` | `.dart_tool/` beside `pubspec.yaml` | Build artifacts | Regenerates |
| `dart-build` | `build/` beside `pubspec.yaml` | Build artifacts | Regenerates |

Every marker must be a regular file; a symlink or directory by that name does not
count. Project output takes the newest child dir as staleness and is removed with
`rm`.

- **One Item per Ruby ABI dir, the user's call.** `~/.gem` and
  `~/.local/share/gem` also hold `credentials` (the RubyGems API key) and
  `specs/`, and the `rm` fallback would delete them, the same reasoning as
  `~/.gradle` and `~/.m2` (D279). So each `ruby/<abi>` dir is its own Item, as in
  `nvm-node`. A user gem may be a tool the user installed on purpose, and nothing
  reinstalls it, so the Item is amber and never pre-selected.
- **`Candidate::grandparent`.** Bundler's `vendor/bundle` sits two levels below
  its `Gemfile.lock`, and a `Candidate` carried only the directory and its parent.
  A shape-only rule (`bundle/` in any `vendor/`) would claim one with no
  lockfile. So `Candidate` gains `grandparent`, the parent's parent, `None` when the
  parent is where the Scan started or the directory is inside a claimed Item. The
  walker's `Unit` carries it, and a rescan reads it from the disk unless the
  parent is the walk root.
- **A `vendor/` needs its lockfile, and only one.** `composer-vendor` refuses a
  `vendor/` beside a `Gemfile.lock` too: in a Rails app with a `composer.lock`,
  `vendor/` may also hold hand-vendored code such as `vendor/javascript`. The walk
  descends and claims `vendor/bundle` alone. A `vendor/` beside a `go.mod`, or
  beside nothing, is never claimed.
- **Tool commands only at a probe-reported path (D280).** `gem cleanup`,
  `composer clear-cache` and `dart pub cache clean` take no path: each acts on what
  its environment or config names. So each is a `ToolCommandAt` only when the host
  has the program **and** reported the claimed path under `GEM_USER_DIR`
  (`gem-user-dir`), `COMPOSER_CACHE` (`composer-cache`) or `PUB_CACHE`
  (`pub-cache`). Otherwise the Item is `RemoveTree`. No probe fills these keys yet
  (OPEN_QUESTIONS §16), so today every Item falls back to `rm`.
- **`gem cleanup` frees less than the Item.** It removes only older versions of
  each gem, so its Reconciliation frees far less than the ABI dir's size. It
  carries `--user-install` so it never touches `GEM_HOME` or `GEM_PATH` dirs that
  were never shown.
- **The pub cache's note.** The cache also holds tools installed with
  `dart pub global activate`, which nothing reinstalls; `dart pub cache clean -f`
  and `rm` both remove them, so the Item says so in its note.
- **Three allowlist rows (Gate, approved).** `USER_PROGRAMS` gains
  `gem cleanup --user-install`, `composer clear-cache` and
  `dart pub cache clean -f`, each `Tail::Empty`. `TREELESS_PROGRAMS` (`go`, `gem`,
  `composer`, `dart`) lists the programs whose argv names no tree: a bare
  `ToolCommand` of one is refused `MissingOperand`, and a `ToolCommandAt` of one is
  checked by its path alone. The feature brief named the three commands, which is
  the user's approval of these rows, as in D234 and D280.

Not verified: no `gem`, `ruby`, `composer`, `dart` or `flutter` was installed and
there was no network, so `gem cleanup --user-install` and `dart pub cache clean -f`
come from the tools' documentation and were not run.

Rejected:

- **Claiming `~/.gem` whole.** See above.
- **`composer-vendor` claiming a `vendor/` beside both lockfiles.** It would take
  hand-vendored code with it.
- **A `vendor/bundle` rule by shape alone.** It would claim one with no lockfile.

## 2026-11-17 — D282: .NET and C/C++ detectors; `dotnet` and `ccache` clean only at a probe-reported path

Two pure detector modules, `detectors::dotnet` and `detectors::cpp`, add six detectors
after `maven::TARGET` in the registry. Core runs nothing; no dependency or capability
changes.

- **NuGet (`nuget-packages`).** A `ToolPath` on the new key `NUGET_PACKAGES`
  (`nuget-packages`), default `~/.nuget/packages`: one `Regenerates` Item in Package
  caches, Unknown staleness, never orphaned. `adapters::nuget_locals::global_packages`
  reads `dotnet nuget locals global-packages --list` (`global-packages: <path>/`)
  into the path, by `go_env::path`'s rules once the label and one trailing `/` are
  stripped.
- **`global-packages`, never `all`.** The brief named `dotnet nuget locals all
  --clear`, but `all` also clears NuGet's HTTP cache, temp and plugins cache, which
  the Item never shows: an AGENTS §2 breach. `dotnet nuget locals global-packages
  --clear` removes only the shown tree. Should the other locals be wanted, each
  becomes its own Item with its own path.
- **`bin/` and `obj/` (`dotnet-bin`, `dotnet-obj`).** `DirNamed`, accepted when the
  parent holds a regular `*.csproj`, `*.fsproj` or `*.vbproj` (a symlink or directory
  by that name does not count) and the parent is not home, so a stray project file
  never turns `~/bin`, the user's own scripts, into a pre-selected Item. Build
  artifacts, `Regenerates`, newest-child-dir staleness, removed with `rm`. Never
  `dotnet clean`: it runs the project's own MSBuild targets and leaves `obj/`.
- **Out-of-source CMake builds (`cmake-build`).** `HoldsFile` on `CMakeCache.txt`,
  accepted only beside a `CMakeFiles/` directory and without a `CMakeLists.txt`:
  CMake configured it and no source tree shares it. `HoldsFile` already refuses the
  scan root, home and its ancestors, a Volume root and a repository root. Requiring
  `CMakeFiles/` goes beyond the brief's "identified by `CMakeCache.txt`", so a stray
  cache file never makes an arbitrary directory a pre-selected `Regenerates` Item.
  Removed whole with `rm`, newest-child-dir staleness.
- **In-source CMake builds (`cmake-in-source`).** A source tree configured in place
  mixes CMake's output with the user's files, so the source directory is never
  claimed. The `CMakeFiles/` directory beside both `CMakeCache.txt` and
  `CMakeLists.txt` is, as `Safety::YourCall`, never pre-selected. Its clean is one
  `rm -rf --one-file-system -- <src>/CMakeFiles <src>/CMakeCache.txt`; `command_trees`
  path-checks both operands. Because `cmake-build` refuses the source directory, the
  walk descends into it; inside an out-of-source build `CMakeFiles/` is never offered,
  its parent being claimed whole. The Item's size counts `CMakeFiles/` only; the
  removed `CMakeCache.txt` is tens of KB.
- **Never `cmake --build . --target clean`.** It runs the project's build rules,
  removes what the generator lists rather than the tree shown, and leaves the
  configured tree behind (D64, D279).
- **ccache (`ccache`).** A `ToolPath` on the new key `CCACHE_DIR` (`ccache-dir`),
  default `~/.cache/ccache`: one `Regenerates` Item in Package caches, Unknown
  staleness. Its specificity, 3, beats `cachedir-tag` on ccache's own `CACHEDIR.TAG`.
  `adapters::ccache::cache_dir` reads `ccache -k cache_dir` by `go_env::path`'s rules.
  The legacy `~/.ccache` is not claimed by default.
- **Tool commands only at a reported path, as D280.** `dotnet nuget locals
  global-packages --clear` and `ccache -C` take no path and re-resolve their own
  folder, so each is a `ToolCommandAt` chosen only when the host has the program
  **and** reported the claimed path under its key; otherwise the Item is a
  `RemoveTree`. The Plan's "names no tree" exemption becomes `PATHLESS_PROGRAMS`
  (`go`, `dotnet`, `ccache`): their `ToolCommandAt` checks only the reported path,
  and a bare `ToolCommand` running any of them is refused as `MissingOperand`.
- **Two allowlist rows (Gate, approved).** `USER_PROGRAMS` gains `dotnet nuget locals
  global-packages --clear` and `ccache -C`, each `Tail::Empty`. The feature brief
  named both tools' clean commands, which is the user's approval, as in D234 and
  D280; `global-packages` narrows the brief's `all` as above. If withdrawn, the rows
  go and both detectors use `RemoveTree` only.

Known gaps:

- **No probe fills `NUGET_PACKAGES` or `CCACHE_DIR`** (OPEN_QUESTIONS §16), so until
  one does every NuGet and ccache Item falls back to `rm`.
- **The probe fixtures are hand-written**, not captured from real `dotnet` and
  `ccache`; check the `global-packages: <path>/` and `cache_dir` formats against the
  real tools when the probe lands.
- **Nested in-source `CMakeFiles/`.** Subdirectories of an in-source tree hold their
  own `CMakeFiles/` with no `CMakeCache.txt` beside them; those are not claimed.

Rejected:

- **`dotnet nuget locals all --clear`**, above.
- **Claiming the in-source source directory**, or the generated Makefiles beside
  `CMakeFiles/`: they cannot be told from the user's own files.

## 2026-11-17 — D283: Zig, Haskell and Elixir detectors; `~/.stack/programs` is the user's call, `~/.hex` is never claimed whole

Three pure detector modules, `detectors::zig`, `detectors::haskell` and
`detectors::elixir`, add thirteen detectors after `dart::BUILD` in the registry. Every
Item is removed with `rm`: no tool command, no new tool-path key, no allowlist row, no
dependency and no capability change.

| id | claims | Category | Safety |
|---|---|---|---|
| `zig-global-cache` | `~/.cache/zig` | Package caches | Regenerates |
| `zig-cache` | `.zig-cache/` beside `build.zig` | Build artifacts | Regenerates |
| `zig-cache-legacy` | `zig-cache/` beside `build.zig` | Build artifacts | Regenerates |
| `zig-out` | `zig-out/` beside `build.zig` | Build artifacts | Regenerates |
| `stack-work` | `.stack-work/` beside `stack.yaml` | Build artifacts | Regenerates |
| `cabal-dist-newstyle` | `dist-newstyle/` beside `*.cabal` or `cabal.project`, not in home | Build artifacts | Regenerates |
| `stack-programs` | `~/.stack/programs` | Package caches | YourCall |
| `stack-cache` | `~/.stack/snapshots`, `~/.stack/indices` | Package caches | Regenerates |
| `cabal-store` | `~/.cabal/store`, `~/.local/state/cabal/store` | Package caches | Regenerates |
| `mix-build` | `_build/` beside `mix.exs` | Build artifacts | Regenerates |
| `mix-deps` | `deps/` beside `mix.exs` | Build artifacts | Regenerates |
| `hex-cache` | `~/.hex/packages` | Package caches | Regenerates |
| `mix-home` | `~/.mix` | Package caches | Regenerates |

Every marker must be a regular file; a symlink or directory by that name does not
count. Project output takes the newest child dir as staleness; the home caches are
Unknown.

- **All `rm`.** Zig has no clean command. `stack clean` and `cabal clean` run inside
  one project and need its config to load. `mix clean --deps` needs the project to
  load and its dependencies to compile, so it fails on exactly the broken or stale
  project the user wants to clear, and it removes what Mix decides rather than the
  tree shown.
- **`~/.stack/programs` is the user's call, one Item.** It holds the GHC installs
  Stack downloaded. Stack downloads one again only when a project's resolver asks
  for it, so whether each is still needed is the user's call, as `rustup` and
  `pyenv` are: amber, in Package caches, never pre-selected, with a note naming GHC.
  It is one Item, not one per GHC: the `*.installed` marker files beside each GHC dir
  would otherwise be left behind, and per-version Items would need
  `toolchains::identity` support.
- **`~/.stack` and `~/.cabal` are never claimed whole.** They also hold
  `config.yaml`, `global-project/` and `config`, which the user wrote, the same
  reasoning as `~/.gradle`, `~/.m2` (D279) and `~/.gem` (D281). Only the cache
  subdirectories are claimed; `~/.stack/pantry` is left for now.
- **`dist-newstyle` refuses home.** As `dotnet-bin` (D282), a stray `*.cabal` or
  `cabal.project` in home never turns `~/dist-newstyle` into a pre-selected Item.
  A `*.cabal` must have a name before the extension.
- **`~/.hex/packages`, not `~/.hex` (narrows the brief).** The brief named `~/.hex`,
  but `~/.hex/hex.config` holds the user's Hex API key (`mix hex.user auth`), which
  nothing regenerates, the same problem D281 solved for `~/.gem/credentials`. So the
  Item is the package tarball cache alone, as D282 narrowed `locals all`.
- **`~/.mix` is Regenerates, with a note.** It holds Hex, Rebar and any archive or
  escript installed with `mix archive.install` or `mix escript.install`. Mix offers to
  reinstall Hex and Rebar on the next `mix deps.get`, but not the user's archives or
  escripts, so the Item says so, as the pub cache does for `global activate` (D281).
- **`zig-out` carries a note.** It is the default install prefix, and a binary the
  user runs from `zig-out/bin` is gone until the next `zig build`.

Known gaps (OPEN_QUESTIONS §16):

- **Relocated roots are not honoured.** `ZIG_GLOBAL_CACHE_DIR`, `STACK_ROOT`,
  `STACK_XDG`, `CABAL_DIR`, `MIX_HOME`, `MIX_XDG` and `HEX_HOME` are not read; only
  the default paths are claimed.
- **Multi-package Stack projects.** Each package's own `.stack-work/` sits beside its
  `package.yaml` or `*.cabal`, not beside `stack.yaml`, so it is not claimed.

Not verified: no `zig`, `stack`, `cabal`, `ghc`, `mix` or `elixir` was installed and
there was no network, so the directory layouts come from the tools' documentation.

Rejected:

- **Claiming `~/.hex`, `~/.stack` or `~/.cabal` whole**, above.
- **`mix clean --deps`, `stack clean`, `cabal clean`**, above.

## 2026-11-18 — D284: Items that share a path are selected by a qualified key

D190 left every Item whose path another Item also has unselectable, because selection
and the Run request were keyed by path. On a real machine that left the whole
Containers screen inert: the Docker Items all sit at `/var/lib/docker` and the Podman
Items all at `~/.local/share/containers/storage`.

An Item's **selection key** is now its path, unless another Item of the report has the
same path; then it is `path\0detector\0label`. NUL never occurs in a Unix path, so the
two forms cannot collide. `ScanResult::ids_of` resolves both: a plain path to the one
Item at it, a qualified key to the one Item with that path, detector and label, and it
still refuses a key no Item, or more than one Item, has. The webview computes keys over
the whole report (`src/state/itemKey.ts`), and the selection store, the Category table,
the Overview and seeding all hold and compare keys. Only an Item with an identical twin
(same path, detector and label) stays unselectable, with the reason now shown under the
row as well as read out.

Keeping the plain path for every other Item leaves what is keyed by path as it was:
queued moves, the in-use retry and the snapper prune review, which only ever name
Items alone at their paths. A retry that named a shared path would be refused by
`ids_of`, never widened. A move queued at a path unticks every Item at it. Clearing an
Item also clears its bare path, which a selection made before the path became shared
may still hold; any other change of report drops a key no Item has.

This changes no command, allowlist row or privilege: it decides only which Items the
user's selection names. A Podman Item can now be ticked, but `podman` is still not in
`USER_PROGRAMS` (D238), so the Plan refuses it until that Gate is approved.

Rejected:

- **Always qualifying the key**, which would rekey moves, retries and pins, and every
  test and fixture that names a selection by path, for no gain on unshared paths.
- **Keys computed by the backend and sent on each Item**: a per-Category rescan would
  have to resend every key, and the webview already holds the whole report.
- **Selection by `ItemId`**: ids are Scan positions and are not stable across a rescan
  (D129).

## 2026-11-18 — D285: the review sheet can approve every gated Step of a Run

Each gated Step waited on its own Gate card (D172, D176), so a Plan with a dozen
orphan packages took a dozen Authenticate clicks. polkit was not the cost: the action
is `auth_admin_keep` (D11), so it asked for the password once. The clicks were Leteo's.

The review sheet now offers an amber checkbox, "Run the N gated Steps without asking
again", shown when the Plan has a gated Step and the dry run has not found the helper
missing. It is never ticked for the user. Start run sends it as `start_run`'s
`approveGates`, a bare yes or no: what runs as root still comes from the reviewed,
fingerprinted Plan, and every gated Step's `display` and helper op were on the sheet
when the user ticked it, so nothing runs that was not shown.

With the approval, `run_gated` opens no `GateWait` and sends no `GateWaiting`: it
launches the Step as an answered Authenticate does, one helper launch per Step under
`auth_admin_keep`, so D11 stands. A pending Stop still launches nothing, and a missing
helper still skips at once (D187). A polkit dialog the user dismissed or denied
withdraws the approval, so each later Gate waits on its card again rather than raising
one more dialog the user has just said no to. The approval lives on the Run's
`GateWait` and ends with the Run.

Amends D172 and D176: a Gate waits for an answer only when the Run was not approved,
or the approval was withdrawn.

Rejected:

- **"Authenticate all remaining" on the Gate card.** It still stops the Run at the
  first Gate, so the user-level Steps after it wait for the user to come back.
- **One Step for every orphan package.** One `pacman -Rn` transaction fails whole when
  one package does, the Run can no longer report each package, and it helps orphans
  only.
- **Keeping the approval after a dismissed dialog.** Each later Gate would raise a
  polkit dialog the user had just dismissed.
- **Ticked by default.** Running root Steps unattended is the user's call, made once
  per Run.

## 2026-12-15 — D286: an unanswered Gate times out as skipped, and a Stop skips a waiting Gate

A Gate waited for Skip or Authenticate with no timeout and no default (D176). A Run left
at "Waiting on you" therefore held the Run and Scan busy slots for as long as the window
stayed open, and no Scan could start (OPEN_QUESTIONS §15).

The wait now lasts at most `GATE_WAIT_TIMEOUT`, 10 minutes on the monotonic clock, so
suspend time does not count. Unanswered by then, the Gate ends `gate-skipped` with the
new reason `timed-out`: nothing is launched, it is drawn slate like every gate-skipped
Step (D177), never as a failure, and the Run goes on to its next Step. Silence still
never runs anything as root. The timeout closes the wait under its lock, so an answer
`answer_gate` accepted before it still counts, and no answer is accepted after it.
`RunEvent::GateWaiting` carries `timeoutSecs`, and the Gate card says "Left unanswered
for 10 minutes, this Step is skipped and nothing runs."

Stop run while a Gate waits now ends that Gate `gate-skipped` with the new reason
`stopped`, instead of `not-run` (`stopped`): it launched nothing and was the Step the
user was being asked about. The same holds for a Stop that lands between an accepted
Authenticate and the spawn. The Steps after it stay `not-run` (`stopped`).

A launched Gate is unchanged: a Stop never signals it (D174), and the timeout does not
apply once `pkexec` has started.

Amends D176: a Gate waits for an answer for at most `GATE_WAIT_TIMEOUT`.

Rejected:

- **Ending a timed-out Gate as `by-you`.** History and the Run screen would claim the
  user chose Skip.
- **Ending it `failed`.** Nothing went wrong and nothing ran; ruby is for errors.
- **Skipping every later Gate of the Run once one times out.** It would skip Gates the
  user never saw. Left open in OPEN_QUESTIONS §15.
- **A shorter timeout (1–2 minutes).** Too short to read the card, find a password and
  answer the polkit dialog.
- **Wall-clock time.** A laptop that slept through the wait would skip the Gate the
  moment it woke.

## 2026-12-15 — D287: emerald choices are remembered across Scans; amber opt-ins never are

Every completed Scan and cached load reseeded the selection, so a Rescan wiped the
user's choices. The selection store now keeps the user's explicit choices about
emerald Items, opt-ins and opt-outs alike, keyed by the qualified key
`path\0detector\0label` (`qualifiedKey`, `src/state/itemKey.ts`), which unlike the
selection key does not change when another Item comes to share a path. Toggles, bulk
toggles and leaving a Step out at review (D289) all record it. `seedSelection` uses a
remembered choice before `preselected`, under the same filters as before: emerald, not
protected, not unavailable, named alone. `reseedSelectionDelta` leaves a remembered
Item as it is. The Overview says how many seeded Items came from memory ("Kept N
choices from your last Plan").

Amber opt-ins are never remembered: AGENTS.md §2 says a judgement Item is never
pre-selected, and re-ticking an earlier opt-in on a new Scan would be exactly that.

The memory lasts for the webview session; persisting it across a restart is left open
(the webview stores nothing today, and Settings and the Scan cache are written by Rust).

Amends the "A Volume switch replaces the selection" rule.

Rejected:

- **Remembering amber opt-ins.** Breaks §2.
- **Keying by selection key.** A Docker or Podman path that becomes shared would lose
  the choice (D284).

## 2026-12-15 — D288: a finished Run deselects what it removed

When a Run ends, each selected key whose removal Steps at its path all ended `done` is
deselected and marked removed in last Run, by qualified key and Volume. A Plan Step
names Items by path only, so Items sharing a path count only when every Step there is
done; Move Steps are excluded. The marks make the selection refuse those Items and keep
the Overview from counting them in Selected to reclaim, Free after plan and Needs your
call. They last until a Scan of that Volume completes; a cached load predates the Run,
so it keeps them. A finished or failed Run offers Rescan now (`rescanAfterRun`), which
scans the Run's own Volume.

Rejected: dropping removed Items from the held report. A Run never changes the stored
Scan, and Rust's last Scan would no longer match the webview's report.

## 2026-12-15 — D289: one review host, and Steps can be left out at review

The review sheet is owned by one `ReviewProvider` in `App`, not by the Overview, so
Review plan opens from any screen: every header ends with a Plan tray ("Plan · N Items ·
size", queued moves included) and a Category screen's Update plan became Review plan,
opening the sheet in place. One host keeps one sheet, one inert boundary and one place
that starts the Run; the Overview's Retry and Prune requests go through it too. After
Start run focus is left to the Run view rather than returned to the opener.

Leaving a Step out edits the shared selection, never only the sheet's copy: the host
calls `deselectKeys` and `cancelMove`, and the Plan is rebuilt with `build_plan`, so
the fingerprint and what Start run sends always match a Plan the backend built. A
ticked approval of gated Steps (D285) is cleared on every leave-out, because the set of
gated Steps may have changed. "Won't run" after a dry run means any preflight result
other than `ok`, or `gate-asks-polkit` for a Gate, the backend's own rule for which
results let a Step start. Start run carries the sheet's current moves, so a move left
out can never reach `start_run`.

Nothing is ever ticked from the sheet: leaving out only removes.

## 2026-12-15 — D290: privilege is a separate mark, and text meets WCAG AA

Safety and privilege are two marks, never one colour. A Category or Item keeps its
safety tone (emerald when it regenerates, amber when it is the user's call), and a
privileged clean adds an amber lock beside it, on the Overview card ("gated · admin")
and the Category row alike. Once it is a Step, safety is settled, so the review sheet
and the Run draw a gated Step amber. Privilege is named one way: "gated" for the Step,
"admin rights" and "polkit" for what it asks, never "sudo", because Leteo never runs
sudo (§2). The Gate card folds the helper op and argvs under Details; the `pkexec`
line, the Step's `display` and the review sheet still show what root runs.

`--text-muted` is `#8b93a1`, not Demeteo's `#6b7280` (4.12:1 on `--bg-app`, under
AA's 4.5:1); the new value is 6.43:1 on `--bg-app` and 5.91:1 on `--bg-panel`, and
`styles.test.ts` recomputes the ratios. Content text is never under 12px:
`--text-xs` is 12px and `--text-2xs`, 11px, is only for uppercase mono labels and
badges. Unavailable header actions use `aria-disabled` with a rendered reason, so
the reason reaches keyboard users.

## 2026-12-16 — D291: the Reconciliation measures gained from used, not avail

Each touched mount is still read once per side (D146), now with
`df -B1 --output=avail,used`, and Free space gained is used before minus used after.
ext4 reports avail as free blocks minus the reserved ones, clamped at 0, so on a full
Volume deleting X raised avail by less than X, or not at all, and the difference was
shown as Not yet returned and blamed on settling or snapshots. Used, `f_blocks −
f_bfree`, is never clamped. A full disk is exactly when a disk cleaner is run.

The avail readings stay in the Reconciliation for display. Freed is still the `df`
delta, never a sum of Items (D20). The new `usedBeforeBytes` and `usedAfterBytes`
default to null, so older History records load with their avail-based gained and the
schema version is unchanged. The btrfs settle wait (D275) now compares used bytes.
Settles OPEN_QUESTIONS §11 Question 1.

Rejected: keeping avail and explaining a before reading of 0 in copy. It leaves the
figure wrong and only apologises for it.

## 2026-12-16 — D292: Not yet returned never exceeds what a Run deleted

Not yet returned is clamped to `0..deleted`. When other programs wrote more during
the Run than it freed, gained is negative; `otherWritesBytes` holds the excess
(−gained), and the Run screen names "other writers on this Volume during the Run"
as a cause, without claiming any share of the gap for them. Before, deleted 100 and
gained −10 read as 110 not yet returned. Records written before keep their stored
figure. Settles OPEN_QUESTIONS §11 Question 3.

## 2026-12-16 — D293: Not yet returned is attributed by cause, in core

The pure `attribute_gap` (`leteo-core`, `domain/gap.rs`) lists why Not yet returned
has not come back, in this order: btrfs still settling (a Stop cut the wait short,
D275), files the Run deleted that a running program still holds open (D294),
snapshots that may pin it (btrfs with snapper configured and a deleted path that is
not a snapshot, D277), compression (D219), other writers (D292), and what nothing
accounts for.

Only held-open files have a measured size. Every other cause carries no bytes rather
than an estimate, and the unexplained remainder is what the measured causes leave.
A snapshot's exclusive size from the pin check is not used, because it also holds
data deleted before this Run. A cause is drawn as pending, amber, only when it comes
back on its own: settling, and files that return when their program closes them. The
causes are stored in the Reconciliation (`gapCauses`, defaulting to empty), so a
History record keeps them.

Rejected: estimating snapshot or compression shares. A wrong number in the one panel
meant to explain the numbers is worse than "unknown".

## 2026-12-16 — D294: deleted-but-open files are found by reading /proc as the user

Once after settling, and only when space is not yet returned, the shell reads each
`/proc/<pid>/fd/<n>` link and stats the file through the link only when it ends
" (deleted)". It runs as the user, read-only, within 2 s, with no dependency and no
root. Core keeps only fds whose file has no name left and whose path is inside a path
one of the Run's done Steps deleted, counting each file once by device and inode, and
totals them per program. The Run screen then says "Closing <program> (pid N) frees
about X".

A process whose fd directory cannot be read, another user's or root's or one past
the budget, is counted and shown as "N processes could not be inspected", never
measured or guessed. Kernel threads and processes that exited are not counted. An
Item reached through a symlinked ancestor is not matched, so its held file lands in
"not accounted for": the result stays honest, if incomplete.

The record in `runs.jsonl` now holds the name and pid of each program that held a
deleted file. It stays on the machine, in the user's data dir, beside paths the file
already holds.

Rejected: `lsof` or a root query op. The first is a dependency, the second a new root
path (AGENTS.md §6), and the user's own programs are the ones they can close.

## 2026-12-16 — D295: History offers the pin check on a recorded Run (amends D277)

A Run's History record keeps what a later pin check needs, so the check D277 put on
the finished Run is also offered from History. `RunRecord` gains, additively and under
the same schema version, `volume.mounts` (each mount target with its btrfs
subvolume), `plannedSteps[].deletedPaths` (the Step's Item paths when it ended
`done`, `snapper:` identifiers included, else empty) and `snapperConfigured` (from the
Scan the Run was planned from). Older records read them as null and still load.

A record is checkable when its Volume is btrfs, snapper was configured, Not yet
returned is measured and above 0, and a done Step deleted a path that is not a
snapshot, the rule `needsPinCheck` applies to a finished Run. **Check pinned
snapshots**, in the record's expanded detail, opens the same listing Gate card
(`snapshot-list` then `qgroup-show`, no retry, D243) and the same Pinned by snapshots
panel. It is offered only while the record's Volume is the one shown, so the listing
never replaces another Volume's Scan. A btrfs record with space not yet returned that
predates the new fields says in a visible line that it can't be checked.

A decision is keyed by the finished Run's `startedAt` or the record's `id`, which
replaces D277's key. D277's "Not in History" no longer holds: the check is still not
a Plan Step and the record does not mention it, but History offers it. A record is
still display data; it only judges which freshly listed snapshots may pin.

Rejected: a schema bump, which would drop every older line; re-deriving the paths
from the fingerprint, which keeps no paths; offering the check for any Volume from
History, which would replace the shown Volume's Scan.

## 2026-12-16 — D296: Prune selected opens the review sheet in place

The review host works from any screen (D289), so **Prune selected**, on the Run
screen or in History, hands the chosen `snapper:` paths to the host over the current
screen instead of App's Retry route, which left the user on a possibly stale
Overview. A review is of the Volume shown, so Prune is disabled with a one-line
reason while another Volume is shown.

## 2026-12-16 — D297: the Snapshots screen marks snapshots that may pin a Run's space

The Snapshots screen takes the newest Run on the shown Volume that the pin check can
judge, the finished Run or a History record (D295), and marks the snapshots in that
Run's pinning set with the amber "may pin this" badge in a Pins column. A cyan note
names the Run's date and the Not yet returned it had when it ended, "some may have
come back since", because a History figure can be days old. Exclusive sizes still
show only with quotas already on (D18). History is read once per Volume; a failed
read marks nothing. Retires Departure 59.

## 2026-12-16 — D298: snapshots are listed after a cached Scan on a fresh Volume read

The Snapshots screen refused after a cached Scan, because listing needed a stored
Scan. It now lists right after launch, without making any cached Item Plan input
(keeps D127 and D128).

`list_snapshots(volumeId)` takes the Volume the webview shows. When the stored Scan
is of it, the listing goes into that Scan as before. Otherwise the Volume is read
fresh through `volumes::detect` (findmnt, as `list_volumes` reads it), never from the
cached report, after the busy slots are taken and before anything launches; a Volume
no longer mounted refuses the listing. Only a snapper listing then stores anything:
`LastScan::for_listing`, a stand-in whose report holds the listed Snapshots Category
alone, with no walked root and `walked: false`. `run_rescan` refuses a stand-in as
`NoPreviousScan`. A skipped or failed listing stores nothing.

Snapshot Items are freshly listed and never cached (D246), so they may enter a Plan;
no cached Item can, because Rust never holds one. After a listing on a cached report
the screen says in one line that only the snapshots just listed can be planned, beside
a one-click **Scan** and **Review N snapshots**, which reviews the selected snapshots
alone.

Accepted cost: listing on another Volume than the stored Scan's replaces that Scan,
so back on the first Volume its report is display only until a new Scan, and the
Plan tray's Review plan is refused as not in the Scan (open in OPEN_QUESTIONS §17).

Rejected: seeding the stored Scan from the cached report (D128); keeping the refusal,
when the listing needs only the Volume's mounts, which findmnt reads in milliseconds.

## 2026-12-16 — D299: early findings while the Scan walks

While the `-xdev` walk runs, `run_scan` sizes each enabled detector's known locations
on a separate thread with at most two workers: each detector's `known_roots` with
patterns expanded one level, every directory directly in `~/.cache` for the cache
remainder, then each probe. A location must pass the rescan's checks (`walk_root_of`:
a directory under a walked root, on its device, no symlink on the way, outside the
skip set and excluded paths; and `accept`), a location inside another is dropped, and
each is sized whole. Each Category is sent as a `FoundSoFar` total once measured. The
coordinator drains them only when the 100 ms progress throttle emits, so the walk
keeps its pace; the pass stops when the walk ends or the Scan is cancelled, and a
running probe is killed.

Early figures are display data. They never enter the report, the selection, a Plan
or the scan cache, and the completed Scan supersedes them; they can differ from it,
since a known location may sit inside a tree the walk claims by another signature.
Each probe, `docker system df` for one, now runs twice per Scan; a real-machine
timing is owed beside D78's.

Rejected: sizing known locations before the walk, which delays the walk on exactly
the full, cold disk this is for; planning from early results, which weakens D128 and
D129; reusing the early probe reading in the report.

## 2026-12-16 — D300: Scan progress is shown against the Volume's used space

`ScanProgress` gains `elapsedMs` and `usedBytes`, the Volume's used bytes when the
Scan starts. The Overview shows the walked bytes as "about N% of used space", rounded
down and held at 99% until the walk ends, because counted bytes differ from used
(hard links counted once, subvolumes and other mounts not walked, files changing),
and the elapsed time. It shows no ETA: the walk's rate is too uneven to promise one.
The share and the elapsed format are display rules in `src/state/scanProgress.ts`.

## 2026-12-16 — D301: a cancelled Scan keeps what it found, display only

Supersedes the promise "Nothing found so far is kept" and ARCHITECTURE's "a cancelled
Scan has no partial result". On cancel the webview keeps the last progress and the
early findings as the `cancelled` phase, shown on the Overview as "Incomplete — Scan
cancelled" with lower-bound figures; a Category screen says they are on the Overview.

They are never Plan input: they replace no report, seed no selection and are never
written to the scan cache, and the backend's `ScanOutcome::Cancelled` stays empty, so
D127's "only Completed writes" holds. Review plan stays disabled with the visible
reason "Finish a Scan to plan.", unless a completed report of that Volume is already
held, which stays shown and plannable as D80 and D127 keep it. A new Scan replaces the
partial.

Why: on a nearly full disk the user may cancel a long walk, and throwing away what
they have seen hides where the space went. Display only keeps D128 and D129: a Plan
is built only from a completed Scan.

Rejected: carrying the partial in `ScanOutcome::Cancelled`, which changes its wire
shape and the cache's input; hiding the last completed report on cancel.

## 2026-12-16 — D302: the Overview counts a Move by the Volume its folder is on (amends D98)

Selected to reclaim, the bar's reclaim and Free after plan include a queued Move's
scanned size only when its folder is on another Volume: the Volume whose deepest mount
target holds the folder, among every detected Volume and the scanned one. A tie goes
to the scanned Volume, so another subvolume of the scanned btrfs filesystem is the
same Volume (as in D271). A folder no known mount holds is counted as leaving, since
the Run's preflight refuses a Move within one filesystem (D271), so a Move that runs
leaves. A Move that stays is left out of the figures and named in a cyan line; the
Plan tray, which counts every queued Move, is unchanged. Display only: the path is not
resolved, and preflight stays the guard.

Rejected: storing the target Volume in the move queue, which changes its shape and
every consumer for a figure that is display only.

## 2026-12-16 — D303: Free after plan is an upper bound on btrfs with snapper or compression

When something is selected and the Volume is btrfs with snapper configured, or a
mount compresses (the `compress`/`compress-force` rule of D219), Free after plan
reads "up to": an amber qualifier on the stat, an amber edge and title on the bar's
reclaim segment, "up to" in its legend, and a line under the bar saying why
(snapshots may hold some of the space until they are deleted, amber; compression may
make it smaller, cyan). A selected or moved size that is a lower bound makes the
figures `≥`; when both hold, the figure carries no sign and the lines say why. No
number is estimated.

The compression test is a TypeScript port of core's `compresses` over
`Volume.mounts[].options`, tested with core's cases, because no flag crosses IPC.
Rejected: a `ScanReport` field computed in core, which would bump the scan cache's
schema for a flag the mount options already carry.

## 2026-12-16 — D304: a selected snapshot of unknown size is named, not silent

Snapshot Items stay in Selected to reclaim at their exclusive size. One whose size is
unknown (quotas off, D246) counts as 0 B, marks the plan figures `≥`, and gets an
amber line under the Capacity bar saying how many have no known size and that
deleting them may free more. How the exclusive sizes of several snapshots add up is
still not modelled; the Reconciliation reports what was freed. Settles the Overview
part of OPEN_QUESTIONS §17.

Rejected: leaving Snapshots out of the Overview totals, which would hide a selected
Step's effect from the figures.

## 2026-12-16 — D305: remembered choices survive a restart, in a file Rust writes

Supersedes D287's "persisting it across a restart is left open". The user's emerald
choices are kept in `<app_data_dir>/remembered-choices.json`, written by Rust through
`atomic_file::replace` like the Scan cache and Settings: a versioned envelope of
`{ key, chosen, seenAt }` by qualified key. A missing, unreadable, corrupt or
other-version file is no choices, logged in one line, never an error.

The file holds no safety class. A seed applies a choice only to an Item that is
emerald in the Scan being seeded and drops the choice of one that is not, so an
edited or stale file can never tick an amber Item (AGENTS.md §2). The pure
`prune_choices` bounds the list on every load and store: a choice whose Item was not
seen for 90 days goes, at most 5000 are kept (the most recently seen), and malformed
keys are dropped. The webview loads the file once, before the first seed, and writes
one second after the last change, never before the load lands. Settings → Remembered
choices shows the count and **Forget remembered choices**, which writes an empty list.

Rejected: webview `localStorage`, when every other piece of state is written by Rust;
"not seen in the last N Scans", which ages one Volume's choices out while another is
scanned; trusting a stored safety class; deleting the file to forget, which would add
a deletion code path (AGENTS.md §6). A choice made in the last second before the app
closes may be lost; a close-requested flush is left for later.

## 2026-12-17 — D306: snapshots can pin at most what a Run deleted from snapshotted subvolumes

Amends D293. A snapper snapshot holds data only of the subvolume its config
snapshots. On a typical Arch layout the root config covers `/@`, while `/@home` and
`/@cache`, where most caches live, have no config. A Run that deleted 80 GB from
`/home` and 0.66 GB of core dumps from `/` listed snapshots as a cause of its 39 GB
Not yet returned, and every root snapshot as "may pin this". None could hold more
than 0.66 GB.

When snapshots may pin (D277), the Run now reads each `/etc/snapper/configs/*`
`SUBVOLUME` as the user, through core's `config_subvolume`. snapper installs these
files world-readable. A deleted path is snapshotted when the deepest mount of the
Volume that holds it is a config's `SUBVOLUME`, the same rule the pin check's
`pinningSnapshots` uses. Core's `snapshotted_bytes` sums the deleted bytes of
every Step with a snapshotted path. A whole Step counts, so the figure can be high,
never low. The snapshots cause carries it as `atMostBytes`, capped at Not yet
returned, and is left out when it is 0. The gap panel reads "at most X". The Pinned
by snapshots panel shows "Snapshots can hold at most X" beside Not yet returned,
and says pruning cannot return the rest.

Any doubt about one config, such as an unreadable file, a symlink or an unparsed
`SUBVOLUME`, gives no cap rather than a short one. The cause then carries `null`,
and so do records written before this. Compression is now listed before snapshots:
on a compressing Volume it is the likelier cause.

Rejected: estimating which snapshot holds what without quotas. That stays a §6 Gate
(a new helper query op).

## 2026-12-17 — D307: a failed or stopped removal counts what it removed

Amends D135. `rm -rf` goes on past an entry it cannot remove, so a Step that fails
on one read-only folder may have removed almost all of its trees. Counting it as
0 B understated Deleted. For a grouped Item such as Other cache entries, one bad path
made forty removed folders read as nothing.

When an ungated Step with `removed_operands` ends `failed` or `stopped`, the Run
measures what is left of those trees: an `lstat` walk as the user that follows no
symlink, stays on each tree's device, counts each hard link once, and has a
2-second, 200 000-entry budget. The Step's `deletedBytes` is its scanned size less
what is left, saturating at 0. The Reconciliation sums the Steps' `deletedBytes`, as
before. Any unreadable entry, or a walk over budget, gives no figure, and the Step
counts 0, as before. Gates, Moves (D267) and commands that name no tree are not
measured.

The Run screen sizes a stopped Step only when this is above 0. History adds
"· X removed" to a failed or stopped Step.

Rejected: one Step per cache entry, which would turn one review line into forty;
measuring a Done Step, whose scanned size the user reviewed.

## 2026-12-17 — D308: Leteo never offers its own cache directory

`~/.cache/com.stvcloud.leteo`, named by the app identifier, holds the webview's
cache while Leteo runs. The `~/.cache` remainder offered it inside Other cache
entries, so a Run could remove it from under the running app. The remainder now
leaves it out, like an entry another detector claimed. A test ties the name to
`tauri.conf.json`'s identifier.

## 2026-12-17 — D309: a Scan flags Items that hold read-only folders, and the command stays the same

A Run's Other cache entries Step failed partway with `Permission denied`. A folder
inside one entry had mode `dr-xr-xr-x`, and `rm -rf` cannot unlink entries in a
directory its owner cannot write.

The walker now notes every non-empty directory whose owner-write bit is off. It reads
the bit from the `lstat` it already makes, and credits that directory to the owner
the visitor finally gave it, so a locked Item root counts toward its own Item. An
empty locked folder is not noted, because `rm` can remove it. Core's `mark_read_only`
sets `ScanItem.readOnlyDirs` on an Item that removes such a path through
`RemoveTree` or a `ToolCommand` that runs `rm`. A grouped Item is judged by each path it removes, so
Other cache entries is flagged when any entry it groups is. The Category row and the
review sheet's Step show a cyan hint: "Holds read-only folders, so removing it may
fail partway."

The flag changes neither pre-selection nor the command. The key is added under scan
cache schema 4, so an older cached Scan reads it as false. If such a Step does fail,
D307 counts what it removed.

Not flagged:
- `RemoveReadOnlyTree` and `ToolCommandAt` (such as `go clean -modcache`), which make
  the tree writable themselves.
- A `ToolCommand` that runs another tool, such as `podman image prune`, which
  removes through its engine: rootless container storage is full of read-only
  layers.
- `Privileged`, which runs as root.
- `InSteam`, which runs nothing.

Rejected for now: switching such Items to `RemoveReadOnlyTree` (`chmod -R u+w`, then
`rm`). That changes a deletion path, which needs the maintainer's approval
(AGENTS.md §6).

## 2026-12-30 — D310: a tool is installed only when it is in `/usr/bin`, and says where its cache is (implements D111; amends D39, D112, D280–D282)

`HostContext::commands` is now the executables in `/usr/bin`, the only `PATH` a Step
gets (D133), not the user's `PATH`. A rustup in `~/.cargo/bin` or a uv shim used to be
offered a command whose Step could not start; its Item now removes the exact directory
shown. The maintainer approved that change of deletion path.

- `scan/host.rs` asks each installed tool for its cache: in parallel, in `/`, 5 s per
  tool, for enabled detectors only. A failure is logged and never fails the Scan. The
  tool's environment variable is used next, then the detector's default.
- A path that is or holds home, `~/.cache`, `~/.config` or `~/.local/share` is refused.
- **No answer means no command** for go, dotnet, ccache, gem, composer, dart and yarn.
  All but yarn name no path, so the preflight asks again under the Step's own
  environment and refuses when the answer differs (`tool-cleans-elsewhere`) or is
  missing.
- yarn 2 and later has no `--cache-folder`, so only yarn 1 is used, and only when the
  root it deletes is the claimed directory or is named `yarn`.
- poetry and Composer are asked only when their config files exist, since asking
  creates them. Composer's command also needs its files, repo and vcs caches inside
  the directory shown.

Rejected: **running a tool found elsewhere on `PATH`**, which runs programs from the
user's home; **keeping the command**, whose Step always fails.

## 2026-12-30 — D311: toolchain uninstalls, Podman prunes and session `vol-delete` may run (Gate, approved; amends D91, D133, D190, D230, D238)

`USER_PROGRAMS` gains `rustup toolchain uninstall`, `mise uninstall`, `asdf uninstall`,
`pyenv uninstall -f`, the four `podman … prune` commands and `virsh --connect
qemu:///session vol-delete <path>`. All stay amber where they were. `ollama rm`,
`qemu:///system` and `sudo` stay refused.

- **An uninstall names a version, not a path**, so it passes only as a `ToolCommandAt`
  for which `uninstalls_exactly` holds; otherwise the directory is removed with `rm`.
  `rustup toolchain uninstall stable` removes `stable-x86_64-unknown-linux-gnu`, so the
  name must spell out its host. mise reads `nodejs` as `node`, runs rustup for `rust`
  and shares a root for `dotnet`, so those use `rm`.
- **Variables that move a tool's data are dropped per program** (`tool_env.rs`), in the
  Step and in the Scan's probe. Not globally: `gio` needs `XDG_DATA_HOME`.
- `mise uninstall` also clears the version's folder in `~/.cache/mise`; the Item's note
  says so.
- **A single file open in a program is not removed.** The preflight's `open-by`, once
  for Moves only, covers every Step that removes one file, so a running VM keeps its
  disk whether `virsh` or `rm` would delete it.

## 2026-12-30 — D312: the Scan reads each version manager's default, and the flag is shown (completes D230)

`scan/toolchain_defaults.rs` reads the files D230 lists. It also reads every global mise
config (`~/.config/mise`, `/etc/mise` and their `conf.d`), `/etc/rustup/settings.toml`
and rustup's `[overrides]`, since each can keep a version in use. A file that is a
symlink or below one, over the read bound, not UTF-8 or under an excluded path is "not
read", so that manager's versions are never flagged. A missing file is "no default".

`dir_mtimes` is filled only for the directories holding versions, for `installed_at`.
Filling it everywhere would change other detectors' staleness, and so what is
pre-selected. A rescan applies the flag again from the stored pins.

## 2026-12-30 — D313: the Scan finds the PKGBUILD directory (completes D86, D167)

`ProjectContext::pkgbuild_dir` is the nearest ancestor holding a regular file named
`PKGBUILD`, in a Scan and a rescan. It carries into a git checkout below `src/`, and a
PKGBUILD inside a repository keeps the repository.

## 2026-12-30 — D314: libvirt images come from the walk (completes D238)

Each file directly inside either images directory goes only to its libvirt pass,
whatever its size or owner, so no file is two Items. `virsh … vol-list` runs only when
the session directory holds a file.

| The listing | The image |
|---|---|
| lists it | `virsh … vol-delete` |
| does not list it, or `virsh` is not installed | `rm` |
| failed | shown, not selectable, with the error |
| lists the same name at another path | shown, not selectable |

Doubt never becomes an `rm`: removing a volume behind libvirt leaves its pool wrong.

## 2026-12-30 — D315: agent worktrees are Items, removed by `git worktree remove` (Gate, approved; extends D22, D64, D69)

Coding agents leave linked worktrees behind, often holding gigabytes. A linked worktree
is listed when it is under a `.claude/worktrees` folder, under `~/.codex/worktrees`, or
under an Agent checkout root. One made anywhere else is the user's own and never listed.
Codex documents its folder but not the depth below it, so any depth matches.

- **A post-pass (`agent-worktree`), not a registry detector.** A detector claims a
  directory whole, which would hide the `target/` and `node_modules` inside. The walk
  still descends; the worktree is one more amber Item, never pre-selected, sized whole.
- **`git -C <main> worktree remove -- <path>`, never `--force`.** `USER_PROGRAMS` pins
  that exact shape. Git refuses a dirty or locked worktree, and keeps the branch.
- **Git loses two things without a word**, so Leteo handles them: ignored files that are
  not known build output are listed before the user agrees, and a detached HEAD whose
  commit no branch or tag holds is blocked. An unknown name is shown, not assumed safe.
- **Anything git cannot answer blocks the Item**: no `/usr/bin/git`, a failed or
  unrecognised answer, a worktree its repository no longer lists, or one holding another.
- **Preflight asks git again.** It refuses (`worktree-blocked`) what is blocked by then,
  and any ignored file that was not in the reviewed list. It asks for untracked files by
  flag, since `status.showUntrackedFiles=no` also hides them from git's own check.
- **Overlap.** Ticking a worktree clears the Items and moves inside it; ticking one of
  those clears the worktree; Select all leaves them alone. The Plan refuses both together,
  and a move out of a tree another Step removes. Totals count shared bytes once.

Git runs with `--no-optional-locks` and `core.fsmonitor=false`, so a Scan takes no lock
and starts no monitor. A repository's own filter commands, such as Git LFS, may still run,
as they do for any `git status`.

Rejected: **`rm -rf` then `git worktree prune`**, which skips git's checks; **`--force`**;
**deleting the branch too**, which can lose commits. Left out: registrations whose folder
is already gone, which free nothing.
