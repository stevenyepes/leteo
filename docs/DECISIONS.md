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

## 2026-10-05 — D25: `commands()` is the single source for what is shown and run

`PrivilegedOp::commands()` returns every argv the helper runs, in order, and
`CleanMethod::commands()` wraps it. The Step's displayed command is rendered
from that list and nothing else, so what is shown is what runs (AGENTS.md §2).
`PaccacheTrim` is two passes, because `paccache` cannot apply `keep` and
`keep_uninstalled` in one call: `/usr/bin/paccache -r -k <keep>`, then
`/usr/bin/paccache -r -u -k <keep_uninstalled>`, displayed joined with `&&`.
`command()` is the first argv of `commands()`. D12's field list stays.

Rejected: **running only `command()` and dropping `keep_uninstalled` from v1**,
which loses the canvas's `paccache -rk1 && paccache -ruk0`.

## 2026-10-05 — D26: `CoredumpClean` is a hard-coded `find`

`CoredumpClean` runs `/usr/bin/find /var/lib/systemd/coredump -xdev -mindepth 1
-maxdepth 1 -type f -name 'core.*' -delete`. The directory is hard-coded inside
`commands()`, so the op still carries no path (D12). It matches the canvas's
`rm /var/lib/systemd/coredump/core.*` and stays on one filesystem.

Rejected: **`coredumpctl`**, which has no subcommand that deletes stored dumps.

## 2026-10-05 — D27: detector specificity, and ties go to registry order

When several detectors match one directory, the most specific `Signature` wins:
`KnownPath` (3) > `MarkerBeside` (2) > `CacheDirTag` (1) > `Probe` (0). A tie
goes to the detector listed first in `REGISTRY`. A known path names exactly one
directory, and a marker names its owner, so both beat a tag that only says
"cache".

Rejected: **ranking only marker > CACHEDIR.TAG > generic**, which leaves
`KnownPath` unordered against a marker.

## 2026-10-05 — D28: time is `i64` Unix seconds, and "now" is a parameter

Every timestamp in `leteo-core` (mtimes, parsed timestamps, `last_commit_at`)
is `i64` Unix seconds. "Now" is always passed in, never read, so the core stays
free of I/O and every staleness rule is testable with plain numbers. An age is
computed saturating: a timestamp ahead of now is age 0.

Rejected: **`std::time::SystemTime`**, which the core would have to read from
the clock.

## 2026-10-05 — D29: the generic CACHEDIR.TAG detector has Unknown staleness

The generic CACHEDIR.TAG detector reports `Staleness::Unknown` and is never
orphaned, so its Items are never pre-selected (D16); the user opts in. The tag's
mtime dates when the cache was created, not when it was last used, so it would
make a cache in daily use look stale. A more specific detector on the same
directory wins over it (D27) and can bring a real signal.

Rejected: **the tag's mtime as the staleness signal**, as the ticket's research
suggested.

## 2026-10-05 — D30: a snapper config name may not start with `-`

`SnapperDelete` rejects a `config` that is empty, has a character outside
`[A-Za-z0-9_-]`, or starts with `-`. The leading-`-` rule is stricter than the
character class alone, so a config name can never be read as an option by
`snapper`. Package names for `RemoveOrphans` follow the same rule.

Rejected: **the character class alone**, which lets `--help` or `-c` through as
a config name.

## 2026-10-05 — D31: `PaccacheTrim` requires `keep_uninstalled <= keep` (amends D25)

`PrivilegedOp::validate()` rejects a `PaccacheTrim` whose `keep_uninstalled` is
above `keep`, with `OpError::KeepUninstalledAboveKeep`. D25's first pass,
`paccache -r -k <keep>`, has no `-u`, so it trims every cached package to
`keep`, uninstalled ones included. The second pass can only trim further, so
`{keep: 1, keep_uninstalled: 3}` would leave one version of each uninstalled
package while the op claims three. The range check runs first, so a count of
`10` still reports `KeepOutOfRange`.

Rejected: **swapping the order of the passes**, which does not help, because
the pass without `-u` trims uninstalled packages too, whichever runs second.

## 2026-10-05 — D32: a `PrivilegedOp` validates itself, and runs only what it lists (amends D25)

Deserialising a `PrivilegedOp` validates it. It goes through a private
`RawPrivilegedOp` with `deny_unknown_fields`, then `validate()`, so the helper
cannot hold `snapper delete 0` or a package named `-Rdd` even if it forgets to
call `validate()`, and a stray field is an error, not silently dropped. The
serialised shape D25 pinned is unchanged. The field-less ops are empty struct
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

## 2026-10-05 — D33: a CACHEDIR.TAG never claims a protected root (amends D29)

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

## 2026-10-05 — D34: serde names are kebab-case, field names camelCase

The JSON the frontend reads uses one convention. Enum variant names, and the
tag values of internally tagged enums, are kebab-case. Field names, whether on
structs or inside enum variants, are camelCase. It covers:

- `Category` and `Safety`, whose variant names are kebab-case strings;
- `PrivilegedOp`, tag `op`, whose shape D25 and D32 pinned;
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
