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
