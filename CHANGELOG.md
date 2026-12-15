# Changelog

## Unreleased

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

