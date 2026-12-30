# Changelog

## Unreleased

- Find caches moved by config or environment: pnpm, yarn, uv, pip, poetry, Go, NuGet, ccache, gem, Composer and Dart. Tools that pick their own directory are asked again just before the Step, which is refused when it moved (D310).
- Remove the exact directory shown when a tool is not in `/usr/bin`, instead of offering a command that cannot start (D310).
- Allow rustup, mise, asdf and pyenv versions, Podman prunes and libvirt session images in a Plan (D311).
- Never remove a single file, such as a VM disk image, while a program has it open (D311).
- Flag toolchain versions that no project pins (D312).
- Show the Build leftover badge on real Scans (D313).
- List libvirt disk images on the Containers screen; system images show the command to run yourself (D314).

## [0.2.1] - 2026-12-21

### Fixes

- fix(release): bump every workspace crate in cargo.lock (#76) (b78b479)

## [0.2.0] - 2026-12-17

### Reconciliation

- Measure Free space gained from the Volume's used bytes, not its available bytes, so a full ext4 no longer hides what a Run freed behind its reserved blocks (D291).
- Never show more Not yet returned than a Run deleted. When other programs wrote more than the Run freed, the Run screen says so instead (D292).
- Explain Not yet returned: a "Why hasn't all of it come back?" panel lists each cause (btrfs still settling, files still open in a running program with what closing it frees, snapshots that may pin the space, compression, other writers, and what nothing accounts for), each with its size or "unknown" (D293, D294).
- Say how much snapshots can hold at most: what the Run deleted from subvolumes a snapper config snapshots. Leave snapshots out when that is nothing, as when everything deleted was under an unsnapshotted `/home` (D306).
- Count what a failed or stopped removal removed before it ended, measured from what it left, instead of 0 B (D307).

### Snapshots and History

- Check a past Run from History for snapper snapshots pinning its space not yet returned, with the same listing Gate and panel as the Run screen. Runs recorded before this release say they can't be checked (D295).
- Prune selected opens the review sheet in place, over the finished Run or History, instead of returning to the Overview (D296).
- Mark snapshots that may pin the last Run's space not yet returned with "may pin this" on the Snapshots screen, with that total (D297).
- List snapshots right after launch on a cached Scan: the Volume is read fresh, and only the snapshots just listed can enter a Plan (D298).

### Scanning

- Show "Found so far" totals for known locations (package caches, the journal, `~/.cache`, Docker and others) within seconds, while the full walk is still running. They are display only; you plan from the finished Scan (D299).
- Show how far a Scan has got as about a share of the Volume's used space, with the elapsed time and no time estimate (D300).
- Keep what a cancelled Scan found, marked "Incomplete — Scan cancelled", instead of discarding it. It is never planned from or cached (D301).

### Cleaning

- Never offer Leteo's own cache directory in Other cache entries (D308).
- Warn on the Item's row and its review Step when it holds read-only folders, so removing it may fail partway (D309).
- Search a Category by an Item's name and the folders its command removes, not only its path, so a grouped Item such as Other cache entries can be found.

### Overview

- Count queued Moves to another Volume in Selected to reclaim and Free after plan, matching the Plan tray, and name a Move that stays on the scanned Volume (D302).
- Read Free after plan as "up to" on btrfs with snapper or a compressing mount, with a line saying why (D303).
- Name selected snapshots of unknown size under the Capacity bar instead of counting them silently as 0 B (D304).

### Settings

- Remember your choices about safe Items across a restart, until their Item has not been seen for 90 days, with "Forget remembered choices" in a new Settings panel. Items that need your call are still never remembered (D305).

### Features

- feat: explain the gap between space deleted and space freed (#74) (721127b)

### Fixes

- fix: make the gap panel honest about snapshots and partial removals (#75) (74acf77)

## [0.1.0] - 2026-12-16

### Review and selection

- Add a Plan tray to every screen's header, "Plan · N Items · size" with queued moves included, and Review plan, so the Plan can be reviewed from any screen (D289). A Category screen's Update plan is now Review plan: it opens the review sheet in place, and its Selected panel shows the Plan total beside the screen's subtotal.
- Leave a Step out of the Plan from the review sheet: its Items are unticked or its move cancelled, the Plan is rebuilt with a new fingerprint, and the sheet says what was left out. After a dry run, "Leave out N Steps that won't run" drops every Step that would not start. A preflight error offers Back to review instead of a dead end.
- Put a gated Step's raw helper op behind Details in the review sheet; its readable command line stays in view.
- Keep your choices on emerald Items across a Rescan or cached load, with "Kept N choices from your last Plan" on the Overview. Items that need your call are never re-ticked (D287).
- Deselect the Items a Run removed and mark them until the next Scan, so Free after plan stops counting them; a finished Run offers Rescan now (D288).

### Accessibility and privilege

- Mark a privileged clean on the Overview card with an amber lock, "gated · admin", instead of a `sudo` tag, matching the review sheet and the Run (D290). The Gate card folds the helper op and commands under Details and keeps the `pkexec` line in view.
- Brighten muted text to `#8b93a1`, which meets WCAG AA on every panel, and never set content text under 12px.
- Keep disabled Rescan and Review plan reachable by keyboard, with their reason shown on focus, not only in a tooltip. The Run's Step list is one tab stop; arrow keys, Home and End move between Steps.

### Scanning

- List each toolchain version installed by nvm, SDKMAN!, pyenv, asdf or mise as its own amber Package caches Item, never pre-selected (D230). nvm and SDKMAN! versions are removed with `rm` of the exact directory; pyenv, asdf and mise show their `uninstall` command, which a Plan refuses until those programs are approved.
- Compute the "no project pins this" flag in `leteo-core` after the walk, from the pin index and each manager's global default. It fails closed on unread defaults, unknown or unresolvable pins, unmapped mise backends and denied project directories, and is not shown yet.
- Bump the Scan cache schema to 4, so older cached Scans are discarded.
- Find Python's reclaimable space (D231–D234): each venv as a Build artifacts Item, emerald beside a project manifest and amber, never pre-selected, without one; each repository's `__pycache__` directories as one Item whose `rm` lists every path; and the uv and pip caches in Package caches, cleaned with `uv cache clean` or `pip cache purge` with `--cache-dir` pinned, which the Plan now admits for pip.

### Large files & games

- Build the Large files & games screen, grouped by Section: VM images, AI models and Largest unclaimed files. Every row is amber and never pre-selected; it has no Steam, Proton or shader-cache rows.
- List the largest unclaimed files: the 50 largest single-link files over 512 MiB on disk that no other Item holds, each removed with `rm -rf --one-file-system -- <path>` (D253, D256).
- Feed VM image detection and the largest-unclaimed-files list from the real walk, so both now find files on a Scan; Settings can turn either off, and their Items leave `unclaimedBytes` (D252, D254).
- Leave Steam libraries, libvirt image directories, files you do not own and the trees of disabled detectors out of the largest-unclaimed-files list (D257–D259).
- Remove the "Coming soon" panel: every rail entry now opens its own screen.
- Move a VM image or a largest-unclaimed file to another disk (D261–D267). "Move…" opens a panel that lists the other Volumes with whether the file fits (its size plus 64 MiB of headroom) and takes an existing folder on the chosen one. The Plan gets a user-level, not-gated Move Step whose Review sheet shows its four commands: `cp` the file, `sync` the copy, verify it byte for byte with `cmp`, and only then `rm -- <source>`. Preflight refuses a file that is open, a destination that exists, a target without room or past vfat's 4 GiB file limit, and a folder on the source's own filesystem. A failed or stopped Move names its stage and never deletes the destination copy. The Reconciliation counts a done Move's bytes as deleted from the source Volume and also reports them as moved. The `leteo-bin` package now depends on `diffutils` for `cmp`.

### Snapshots

- Build the Snapshots screen (D242–D250). Nothing is listed until you answer its List snapshots Gate. Authenticate runs the helper's `snapshot-list`, then `qgroup-show`, through the new `list_snapshots` command; Skip launches nothing.
- List each snapper snapshot as an amber Item, never pre-selected, grouped by config. It shows number, type, date, cleanup and description, and its exclusive size only when btrfs quotas are already on. Leteo never enables quotas.
- Make snapshot 0, the running snapshot and the default unselectable. If the helper cannot tell which ones are running or default, every snapshot is unselectable.
- Review the selected snapshots of one config as one gated Step, such as `snapper --config root delete 412 413`.
- Show a config snapper could not list as an alert. Without snapper, list each btrfs filesystem's snapshot subvolumes read-only.
- Route the Snapshots rail entry and the Overview's Inspect snapshots to the screen.
- Capture a query Gate's stdout whole, up to 4 MiB. Put snapshot Items into the last Scan and never into the Scan cache.
- Drop the Will run note that said gated Steps cannot run yet (amends D189).

### Run

- Skip a Gate left waiting for Skip or Authenticate after 10 minutes, with nothing run, so a forgotten Run no longer blocks Scans and Runs; the Gate card says how long it waits. Stop run while a Gate waits now ends that Gate as Skipped instead of Not run (D286).
- Check for snapper snapshots that may pin the space a btrfs Run deleted but did not get back (D277). When Not yet returned is above 0, the Run screen ends its Steps with a "Check snapper snapshots pinning freed space" row; nothing is listed until you answer its Gate, and Skip launches nothing. The Pinned by snapshots panel lists the snapshots taken before the Run of the subvolumes it deleted from, with each one's exclusive size only when btrfs quotas are already on, and otherwise "may pin this" with the Not yet returned total. Every snapshot is amber and never pre-selected, and Prune selected opens the review sheet for a new Plan.

### Packaging

- Add the `leteo-bin` AUR recipe under `packaging/aur/leteo-bin/`, which installs the release `.deb`, and `scripts/aur-bump.mjs` for the maintainer's bump after each release (D229). The `.deb` hash is a placeholder until v0.1.0 is published, and the AUR push stays the maintainer's.

### Documentation

- Replace the scaffold status in `README.md` and AGENTS.md §1 with the pre-release status: what works, what is not there yet (no CLI, scheduled scans or undo; Arch only; no ZFS or multi-device bcachefs Volumes), and a note on the pending `leteo-bin` AUR recipe.
- Record D286–D290 and Departures 70–76, and amend Departure 11.
- Record decisions D10–D24 in `docs/DECISIONS.md`: the polkit `leteo-helper` and its closed op allowlist, audit log, snapshot listing, `leteo-bin` packaging (supersedes D7), selection defaults, Reconciliation in M2 and the 1.0.0 major override.
- Resolve the snapshot, privileged-helper and AUR questions in `docs/OPEN_QUESTIONS.md`, and add §5 on scheduled scans (post-1.0).
- Draw six M0 artboards in-repo under `docs/design/` for screens the canvas lacks: review plan, dry run, Run states, Run reconciliation, History and Settings.
- Specify those screens in `docs/DESIGN.md`: the review sheet (Start run never default-focused, Escape closes), dry-run results, every Step state and both Gate states (skipped is never ruby), the settling and snapshot-pinned Reconciliation, History with the audit log, and Settings with typed paths and no folder picker.
- Add departures 13 (Settings in the rail footer) and 14 (gated Steps show the helper op, not a shell line), and amend 2 (a review sheet before every Run).
- Draw the screens the design canvas lacks in `docs/design/`: Package caches, Containers, System & apps, Snapshots (btrfs quotas on and off), Large files & games, and the shared states (first run, scanning, empty, error, stale data, and the permission-denied and protected rows).
- Describe those screens and the shared table language in `docs/DESIGN.md` § Screens, and mark each file in `docs/design/README.md` as a canvas copy or drawn in-repo.
- Record the Snapshots decisions D242–D250 in `docs/DECISIONS.md`, and what the screen leaves open in `docs/OPEN_QUESTIONS.md` §17.
- Describe `list_snapshots` and the capture-mode query Gate in `docs/ARCHITECTURE.md`. Mark Snapshots built in `docs/DESIGN.md`, with Departures 57–60: one table grouped by config, `snapper:<config>/<n>` paths, no "may pin this" marks or not-yet-returned total, and no keyboard hints.

### Features

- feat: close the loop on plan review and selection (#60) (7bbf813)
- feat: approve every gated step of a run from the review sheet (631f2cf)
- feat: select items that share a path by a qualified key (0089023)
- feat(core): add zig, haskell and elixir detectors (102ae22)
- feat(core): add dotnet, cmake and ccache detectors (d9862fd)
- feat(core): add ruby gems, composer and dart/flutter detectors (e4ba667)
- feat(core): add go build cache and module cache detectors (4920814)
- feat(core): add gradle and maven detectors (f5c2fa6)
- feat(core): add poetry cache and conda detectors (e7834fc)
- feat: check snapper snapshots that may pin a btrfs run's freed space (036461a)
- feat: open steam's uninstall and storage manager from game rows (2964e91)
- feat: wait for btrfs to settle before the final reconciliation (39a5764)
- feat: move vm images and large files to another volume (eef1f9e)
- feat(core): add steam game, proton prefix and shader cache detectors (95816f5)
- feat: build the large files screen and list unclaimed files (16e93a8)
- feat(core): add the systemd journal and coredump detectors (09bc961)
- feat: add snapshot-list and qgroup-show helper ops with parsers (d5ac416)
- feat(core): add the podman, libvirt and vm disk image detectors (3f3b12c)
- feat(core): add the python venv, pycache, uv and pip detectors (85ef940)
- feat(core): detect toolchain versions no project pins (5929cb3)
- feat: add the leteo-bin aur recipe and its bump script (fb69d6e)
- feat: add hugging face, ollama and lm studio model detectors (68097dc)
- feat: ship the root helper and its polkit policy in the deb and rpm (e18939b)
- feat: add the pacman cache, paru and yay detectors (4090c2c)
- feat(core): detect orphan packages and unused flatpak runtimes (d31c5d9)
- feat(run): explain compression in the reconciliation (a8b20e7)
- feat(detectors): add zen browser cache detector (0d2bda1)
- feat: add history trends and the privileged-action audit view (6877b8f)
- feat: build the settings screen for exclusions, volumes and detectors (b213602)
- feat: run gated steps through pkexec with per-step skip or authenticate (e6c5677)
- feat: build the package caches, containers and system & apps screens (39f3b0f)
- feat: build the run screen with step states and reconciliation (6890a25)
- feat: add the category table and the build artifacts screen (829556b)
- feat: record every finished run and list past runs in history (fab0121)
- feat: add the plan review sheet and dry run before a run starts (e89d805)
- feat: add user-protected paths that scan marks and run refuses (610bbd5)
- feat: reconcile space deleted against space freed on every run (25a6519)
- feat: cache the last scan per volume and show its age (d31331a)
- feat: run user-level plan steps with live output, stop and preflight (1538939)
- feat: add the toolchain pin index and its pin-file parsers (6e83887)
- feat: add node_modules and node package cache detectors to core (14f1f7c)
- feat: add the docker detector from docker system df (f46f93f)
- feat: build the overview from real scan data (119f343)
- feat: add rust detectors with repo and worktree owner grouping (db2f8ad)
- feat: add the read-only scan engine with cancel and rescan (2cec54d)
- feat: build an ordered, fingerprinted plan from a selection in core (0cb6c4e)
- feat: add the polkit root helper with a closed op allowlist (a9cbc2a)
- feat: detect volumes and wire the volume picker (1c83823)
- feat: add system and apps cache detectors to core (73c0ff5)
- feat: add detector registry, domain types and fixture harness to core (b4f9b7a)
- feat(bench): settle oq1 with a std walker benchmark against du (1f84c70)
- feat: align the shell rail, header and tokens with the design canvas (94a40f8)
- feat: scaffold leteo app shell, checks gate, ci and agent docs (ad4f408)

### Fixes

- fix(ci): accept deb entries without a ./ prefix in the bundle check (0806ed2)
- fix(core): skip cloud models when reading ollama list (095a88c)
- fix(bench): compare apparent size with du across coreutils versions (9587069)
- fix(core): claim a venv only when it is shaped like one (fd0ad3e)
- fix: read pacman -Qi fields by label and run tools in the c locale (970d2ce)
- fix(core): claim cachedir tags only under the home directory (7efa67a)
- fix(ui): widen the review sheet and stretch it to full height (3f07fea)
- fix(core): accept the pinned build dir in the cargo clean allowlist (53a0ab0)
- fix: disable nvidia explicit sync before the webview starts (0112648)
- fix(checks): isolate the checks.sh probe from git hook variables (1cd808c)

### Other

- ci: skip the push-side commit lint for dependabot's squash commits (#73) (53a5955)
- build: bump the npm-minor-patch group with 9 updates (#72) (413d2d1)
- build: bump tauri from 2.12.5 to 2.12.7 in the cargo-minor-patch group (#71) (fc9b5f3)
- ci: move tauri minor releases by hand, crate and npm together (#70) (e7fd274)
- ci: bump the actions group across 1 directory with 4 updates (#62) (718b98b)
- build: bump the cargo-minor-patch group across 1 directory with 4 updates (#63) (f581225)
- ci: make the gates pass dependabot's pull requests (#68) (676f646)
- build: bump vitest from 4.1.11 to 5.1.2 (#67) (668279b)
- build: bump @testing-library/jest-dom from 7.0.1 to 8.0.0 (#66) (e03eeee)
- build: bump jsdom from 30.1.1 to 31.2.0 (#65) (a169a8e)
- chore: harden the repository for public contributions (#61) (f1e9452)
- chore: build the snapshots screen with (e7c69d1)
- docs: add hub-minted token provenance line to readme (9754818)
- ci: publish a github release with checksums on version tags (a0fcbe5)
- docs: draw review sheet, dry run, run states, history and settings (fd208a0)
- docs: draw the undrawn category screens and their shared states (b16223e)
- docs: record v1 discovery decisions and resolve OQ2-OQ4 (6f75328)
- ci: grant pull-requests read to commitlint job (3cb8ebd)
- Initial commit (28c7d0e)
