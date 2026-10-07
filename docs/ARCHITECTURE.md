# Architecture

Leteo is a Tauri 2 desktop app: a React UI in a webview, a thin Rust shell, and a
pure Rust domain core. It is laid out as a hexagon (ports and adapters). The domain
sits in the middle, and everything that touches the outside world plugs into it
through a port.

## The hexagon

```
  React UI                      src/App.tsx, src/components/
     │  calls a typed function, never invoke()
     ▼
  typed IPC wrappers            src/lib/          (one file per area, e.g. volumes.ts)
     │  invoke('list_volumes')
     ▼
  Tauri IPC
     │
     ▼
  commands (thin mapping)       src-tauri/src/commands/
     │  IPC args → core calls, core results → IPC values
     ▼
  ┌──────────────── leteo-core ────────────────┐
  │  domain/     value types and rules         │
  │  detectors/  the registry and classify     │
  │  ports/      synchronous traits it needs   │◄──── adapters
  └────────────────────────────────────────────┘      pure:  crates/leteo-core/src/adapters/
                        ▲                              I/O:   src-tauri/src/adapters/
                        │ depends on                          crates/leteo-helper/src/system.rs
  ┌─────────── leteo-helper (root) ────────────┐
  │  a separate process, launched only as      │
  │  pkexec /usr/lib/leteo/leteo-helper        │
  │  stdin:  one PrivilegedOp as JSON          │
  │  out:    streamed stdout/stderr, exit code │
  └────────────────────────────────────────────┘
```

Requests flow down from the UI. Dependencies point inward: `domain/` and `ports/`
depend on nothing outside `leteo-core`, and adapters implement the traits in
`ports/`. Today two paths run through it: `get_app_info` and `list_volumes`.
`list_volumes` runs `findmnt` and `lsblk` in `src-tauri/src/adapters/volumes.rs`
and hands their text to the pure `leteo_core::adapters::volumes::volumes`, which
parses it into `domain::Volume`s. That adapter calls a pure function, not a
trait, so `ports/` is still a documented, empty module. Add a port only when a
domain rule needs one.

`leteo-helper` is not part of the app process. It is a separate binary that runs
as root, and the app reaches it only by spawning
`pkexec /usr/lib/leteo/leteo-helper`. The app writes one `PrivilegedOp` as JSON to
its stdin. It reads back the op's stdout and stderr, streamed live, and the
helper's own exit code. The helper depends on `leteo-core` for `PrivilegedOp`,
its `validate()` and `commands()`, and the pure parsers. Nothing in `src-tauri`
calls it yet: the Run ticket wires the app side.

## Directory layout

```
.
├── Cargo.toml                 workspace: members, shared version, lints
├── Cargo.lock
├── rust-toolchain.toml        pinned Rust toolchain (clippy, rustfmt)
├── package.json               npm scripts and frontend deps
├── package-lock.json
├── tsconfig.json
├── tsconfig.node.json
├── vite.config.ts             dev server on :1420 for Tauri
├── vitest.config.ts
├── biome.jsonc                format + lint, including the IPC import rule
├── .commitlintrc.json         conventional commits
├── .gitattributes
├── .gitignore
├── .vscode/
│   └── extensions.json
├── index.html
├── README.md
├── CHANGELOG.md
├── AGENTS.md                  agent constitution: invariants, gates, commit contract
├── CLAUDE.md                  pointer to AGENTS.md
├── CONTRIBUTING.md            PR flow and commit spec
├── LICENSE                    MIT
├── crates/
│   ├── leteo-bench/           scanner benchmark (OQ1), never an app dependency
│   │   ├── Cargo.toml
│   │   ├── src/
│   │   │   ├── lib.rs         walk, walk_std, WalkOptions, Totals, peak_rss_kb
│   │   │   └── main.rs        the bench binary: std walker vs du
│   │   └── tests/
│   │       └── walkers.rs
│   ├── leteo-helper/          polkit root helper, a separate binary run by pkexec
│   │   ├── Cargo.toml         depends on leteo-core and serde_json only
│   │   ├── src/
│   │   │   ├── lib.rs         run(), Refusal; the process contract and exit-code table
│   │   │   ├── main.rs        the leteo-helper binary: hands run() the real process
│   │   │   ├── exit.rs        Exit: the helper's own exit codes
│   │   │   ├── input.rs       no arguments; one op from stdin, capped and re-validated
│   │   │   ├── recheck.rs     root-side re-checks of orphans and snapper snapshots
│   │   │   ├── system.rs      the System port, RealSystem and its probes (I/O adapters)
│   │   │   ├── runner.rs      the Runner port, OpRunner and the && execution loop
│   │   │   ├── audit.rs       the root-owned audit log: prepare, rotate, append
│   │   │   └── test_support.rs  test-only fake System, fake Runner and fixtures
│   │   └── tests/
│   │       └── refuses_non_root.rs  the real binary refuses a normal user
│   └── leteo-core/            pure domain crate
│       ├── Cargo.toml
│       └── src/
│           ├── lib.rs
│           ├── domain/
│           │   ├── mod.rs
│           │   ├── app_info.rs
│           │   ├── category.rs        Category: the rail screen an Item is listed under
│           │   ├── safety.rs          Safety: regenerates (emerald) or your call (amber)
│           │   ├── staleness.rs       Staleness: when an Item was last used
│           │   ├── privileged_op.rs   PrivilegedOp: the closed helper allowlist (D12)
│           │   ├── clean_method.rs    CleanMethod: how an Item is removed, and its display
│           │   ├── item.rs            Item, RecurrenceTip
│           │   ├── owner.rs           Owner, OwnerKind, WorktreeActivity, stale_worktree (D56, D57)
│           │   ├── evidence.rs        DirEvidence, Entry, EntryKind, ProjectContext, HostContext
│           │   ├── settings.rs        Settings and agent-checkout-root matching
│           │   ├── preselect.rs       preselected(): which Items start ticked (D16)
│           │   └── volume.rs          Volume, VolumeMount, the pseudo-fs and home rules (D40)
│           ├── detectors/
│           │   ├── mod.rs             Detector, Signature, Candidate, Claim, REGISTRY, classify
│           │   ├── cachedir_tag.rs    the generic CACHEDIR.TAG detector
│           │   ├── thumbnails.rs      ~/.cache/thumbnails
│           │   ├── trash.rs           ~/.local/share/Trash, emptied by gio or find (D39)
│           │   ├── jetbrains.rs       ~/.cache/JetBrains/*, one Item per IDE version
│           │   ├── vscode.rs          Code, Code - OSS and VSCodium caches
│           │   ├── firefox.rs         each profile's cache2
│           │   ├── chromium.rs        Chromium, Chrome and Brave caches
│           │   ├── cargo_registry.rs  ~/.cargo/registry, rm of its cache subdirs (D55)
│           │   ├── cargo_git.rs       ~/.cargo/git, rm of its cache subdirs (D55)
│           │   ├── rustup.rs          ~/.rustup/toolchains/*, one amber Item per toolchain (D61)
│           │   ├── cargo_shared_target.rs  the configured shared target dir (D54)
│           │   ├── cargo_target.rs    target/ and the scope_recurrence_tip post-pass (D53, D60)
│           │   ├── cache_remainder.rs the ~/.cache remainder post-pass (D38)
│           │   ├── fixture.rs         test-only in-memory tree and pure walk
│           │   └── walk.rs            the descent rule: may_enter, Visit, visit, visit_with
│           ├── ports/
│           │   └── mod.rs
│           └── adapters/
│               ├── mod.rs
│               ├── pairs.rs           util-linux -P tokenizer, ParseError
│               ├── findmnt.rs         findmnt -P -b output into mount rows
│               ├── lsblk.rs           lsblk -P -b -s output; is a source on LUKS
│               ├── volumes.rs         volumes(): findmnt + lsblk text into Volumes
│               ├── pacman.rs          orphans(): pacman -Qdtq output into orphan names
│               ├── snapshots.rs       running_snapshots(), default_snapshot(): snapper numbers
│               ├── cargo_config.rs    target_dir(): build.target-dir from a cargo config (D59)
│               └── fixtures/          findmnt.txt, lsblk.txt (sanitised, hand-written in real lsblk/findmnt shape)
├── src-tauri/                 Tauri shell (package `leteo`, lib `leteo_lib`)
│   ├── Cargo.toml
│   ├── build.rs
│   ├── tauri.conf.json        window `main`, CSP, bundle targets
│   ├── capabilities/
│   │   └── default.json       core:default only
│   ├── icons/
│   └── src/
│       ├── main.rs
│       ├── lib.rs             Builder: registers commands, runs the app
│       ├── adapters/          I/O adapters (D5)
│       │   ├── mod.rs
│       │   └── volumes.rs     detect(): runs findmnt and lsblk, reads $HOME
│       └── commands/
│           ├── mod.rs
│           ├── app_info.rs    get_app_info
│           └── volumes.rs     list_volumes
├── src/                       React frontend
│   ├── main.tsx
│   ├── App.tsx
│   ├── App.test.tsx
│   ├── nav.ts                 NAV_ITEMS
│   ├── vite-env.d.ts
│   ├── components/            Rail, Header, Overview, ComingSoon, VolumePicker, icons (+ tests)
│   ├── lib/
│   │   ├── appInfo.ts         typed wrapper for get_app_info
│   │   ├── appInfo.test.ts
│   │   ├── volumes.ts         Volume types and the typed wrapper for list_volumes
│   │   ├── volumes.test.ts
│   │   ├── format.ts          formatBytes(): SI sizes as the canvas shows them
│   │   └── format.test.ts
│   ├── styles/
│   │   ├── tokens.css         design tokens; the only place hex colours live
│   │   ├── fonts.css          @font-face rules
│   │   ├── app.css
│   │   └── styles.test.ts
│   ├── assets/
│   │   └── fonts/             Inter, Outfit, Fira Code .woff2 + OFL.txt
│   └── test/
│       └── setup.ts           jest-dom, cleanup, Tauri invoke mock
├── scripts/
│   ├── checks.sh              the gate: npm run checks
│   ├── checks.test.mjs        probes checks.sh's own control flow
│   ├── check-versions.mjs
│   ├── check-core-purity.mjs  leteo-core source and dependency gate
│   ├── check-core-purity.test.mjs
│   ├── check-ipc-rule.test.mjs  probes biome.jsonc's IPC import rule
│   ├── release-version.mjs    Promote Release's version policy
│   └── release-version.test.mjs
├── .githooks/
│   ├── commit-msg             commitlint
│   └── pre-push               scripts/checks.sh
├── .github/
│   └── workflows/
│       ├── pr-checks.yml      runs scripts/checks.sh
│       ├── lint-commits.yml   commit messages and PR title
│       ├── build.yml          Linux bundles (deb, rpm, AppImage)
│       └── promote.yml        manual release promotion
└── docs/
    ├── ARCHITECTURE.md        this file
    ├── DECISIONS.md           why things are the way they are (append-only)
    ├── DESIGN.md              tokens, semantic colours, type, screens
    └── OPEN_QUESTIONS.md      unresolved questions
```

`target/` (Cargo), `dist/` (Vite) and `node_modules/` are build output and are
git-ignored. The default branch is `main`, and every workflow and `checks.sh`
targets it.

## Crate ownership

| Crate | Path | Owns |
|---|---|---|
| `leteo-core` | `crates/leteo-core/` | The pure domain: `domain/` types and rules, the `detectors/` registry, `ports/` traits, and pure `adapters/` (parsers, formatters: `pairs`, `findmnt`, `lsblk`, `volumes`, `pacman`, `snapshots` and `cargo_config`). Synchronous only. No `async fn`, no async runtime, no filesystem, process or network access. Its only dependency is `serde`. |
| `leteo` (`leteo_lib`) | `src-tauri/` | The shell: Tauri setup, the `commands/` layer and the I/O `adapters/`. |
| `leteo-bench` | `crates/leteo-bench/` | Scanner benchmark (OQ1). `publish = false`. **Never an app dependency**: neither `src-tauri` nor `leteo-core` may depend on it, on `jwalk` or on `rayon`. |
| `leteo-helper` | `crates/leteo-helper/` | The polkit root helper: a library holding `run()` and a binary, `leteo-helper`, launched only as `pkexec /usr/lib/leteo/leteo-helper`. It runs one `PrivilegedOp`, after checking it again as root, and keeps the audit log. `publish = false`. It depends on `leteo-core` and `serde_json` only, **never on `tauri`**, and the `depends_only_on_leteo_core_and_serde_json` test fails the gate if another dependency appears. It is **never a dependency** of `src-tauri` or `leteo-core`: the app runs it as a process, not a library. |

**Purity is enforced.** The compiler doesn't stop an import or a dependency, so the
rust half of `scripts/checks.sh` runs `scripts/check-core-purity.mjs`, which fails the
gate with a `path:line` listing on either of two things:

- **Source.** It reads every `.rs` file under `src/`, `tests/`, `benches/` and
  `examples/`, plus `build.rs`. Comments and the contents of string and char literals
  are blanked first, so prose may name what it forbids. Matching runs over the whole
  file, so an import split across lines still counts. It rejects:
  - any `std::` or `core::` path into `fs`, `io`, `net`, `process`, `os`, `env`,
    `future` or `task`, spaced, absolute (`::std::`) or grouped and nested
    (`use std::{fs, io::Read}`);
  - a glob import of `std` and renaming `std`;
  - the `async` and `await` keywords, which covers `async fn`, blocks and closures,
    plus `Future` and `IntoFuture`, `tokio` and `async_trait`;
  - `print!`, `println!`, `eprint!`, `eprintln!` and `dbg!`;
  - `extern`, which covers `extern crate` and FFI blocks;
  - `#[path = …]` and `include!`, which pull in source from outside the scanned tree.
- **Dependencies.** Every entry in `[dependencies]`, `[build-dependencies]`, their
  `[target.*.…]` forms and `[dependencies.<name>]` tables of the crate's own
  `Cargo.toml` must be on the allowlist, which is `serde` alone. That holds for both
  the key and any `package =` rename, and the entry must not use `path` or `git`.
  `[dev-dependencies]` is not restricted. It doesn't follow `workspace = true` into
  the root manifest.

`scripts/check-core-purity.test.mjs` runs first in the same step. It plants each of
these in a scratch copy of the crate and checks that the gate catches it. It also
checks that comments and strings don't trip the gate.

**Where adapters go (D5).** `crates/leteo-core/src/adapters/` holds pure adapters
only. An adapter that does I/O (walking the filesystem, running a process)
lives in `src-tauri/src/adapters/` or in a later crate, and implements a trait
from `leteo-core`'s `ports/` when a domain rule needs one. The first is
`src-tauri/src/adapters/volumes.rs`: it runs `findmnt` and `lsblk` by absolute
path, with a fixed argv and no shell, and passes their text unparsed to the pure
`leteo_core::adapters::volumes::volumes`. It needs no port, because no domain rule
calls back into it.

`crates/leteo-helper` is that later crate. Its I/O adapters are the probes in
`src/system.rs`: `RealSystem` runs `pacman -Qdtq`, `findmnt -no FSROOT /` and
`btrfs subvolume get-default /` the same way, by absolute path with a fixed argv and
no shell, and returns their text unparsed. `recheck.rs` hands it to the pure
`leteo_core::adapters::pacman::orphans` and
`leteo_core::adapters::snapshots::{running_snapshots, default_snapshot}`. The
probes sit behind the helper's own `System` port, not one in `leteo-core`'s
`ports/`, because the re-check rule that calls them lives in the helper.

**Commands stay thin.** A command in `src-tauri/src/commands/` maps IPC arguments to
`leteo_core` calls and maps the results back. No business logic lives there. It
returns `Result<T, String>` so the frontend gets a rejected promise, not a panic.

## Detectors

A detector is one rule for recognising a kind of reclaimable space. Detectors are
pure: they read evidence the Scan collected and never touch the disk themselves.

**Module layout.**

- `domain/` holds the value types the detectors produce and read: `Category`,
  `Safety`, `Staleness`, `PrivilegedOp`, `CleanMethod`, `Item`, the evidence types
  (`DirEvidence`, `ProjectContext`, `HostContext`), `Owner` and the
  `stale_worktree()` rule, `Settings` and the `preselected()` rule.
- `detectors/mod.rs` holds the registry types (`Detector`, `Signature`,
  `StalenessSignal`, `Candidate`, `Claim`), the `REGISTRY` list, and `classify`.
- `detectors/walk.rs` holds the descent rule: `may_enter`, `Visit` and `visit`.
- One file per detector, each exporting a `pub const DETECTOR: Detector`, such as
  `detectors/cachedir_tag.rs`.
- `detectors/cache_remainder.rs` is not a detector but the `~/.cache` remainder
  post-pass, `remainder()` (D38). `detectors/cargo_target.rs` holds a detector
  and a second post-pass, `scope_recurrence_tip()` (D60).
- `REGISTRY` in `detectors/mod.rs` lists every detector. Its order is the tie-break.
- `detectors/fixture.rs` is compiled only under `#[cfg(test)]`. It holds an
  in-memory directory tree and a pure walk that drives the detectors the way the
  scan engine will, so detector tests never touch the real filesystem.

`detectors/` may import from `domain/`; `domain/` never imports from `detectors/`.

**The flow: evidence → classify → claim → Item.**

1. Before the walk, the engine fills the `HostContext` once per Scan (see
   [The engine contract](#the-engine-contract)). The walker in `src-tauri` (not
   written yet) then walks one Volume and fills a `DirEvidence` per directory, plus
   a `ProjectContext` for the repository it is in. It records file mtimes only for
   `files_of_interest()`, records `dir_mtimes`, the mtime of every child directory
   (from `lstat`, so a symlink is never one), and reads contents only for
   `files_to_read()`. It also records `nested_dir_mtimes`: for every child
   directory on the Scan's device, the `lstat` mtime of each directory inside it
   whose name is in `nested_dirs_of_interest()` (today `deps`, `.fingerprint` and
   `incremental`), keyed `"<child>/<name>"` such as `"debug/deps"`; only a
   directory on the same device counts, never a symlink (D64). All three are
   unions over `REGISTRY`, so a new detector tells the walker what to collect just
   by declaring it. Each call builds a new set, so the walker computes them once
   per Scan, not once per directory. It reads only the
   first `MAX_READ_BYTES` of each file to read and decodes them lossily
   (`String::from_utf8_lossy`): a `CACHEDIR.TAG` is defined by its first 43 bytes,
   and `read_to_string` would miss a valid tag with a non-UTF-8 tail and could read
   an unbounded file.
   `ProjectContext` holds the repository root, the main repository when this is a
   linked worktree (`worktree_of`), whether it sits under an agent checkout root,
   `last_commit_at` (the newest entry of the checkout's own reflog), whether a
   worktree's gitdir is missing (`gitdir_missing`, prunable in git's terms, D23)
   and the nearest ancestor holding a `PKGBUILD` regular file (`pkgbuild_dir`).
2. `classify` offers the directory, as a `Candidate` (the directory, its parent's
   evidence, the project, the home directory and the `HostContext`), to every
   detector in `REGISTRY`. `HostContext` is plain data the engine fills once per
   Scan: the commands found on `PATH`, and `cargo_target_dirs`, the directories
   configured as cargo's shared target dir. The core never reads `PATH`, a cargo
   config or the environment itself (D39, D59).
3. Among the detectors whose `Signature` matches, the most specific wins:
   `KnownPath`, `PathPattern` and `ConfiguredTargetDir` (3) > `MarkerBeside` and
   `NamedTag` (2) > `CacheDirTag` (1) > `Probe` (0). A tie goes to the detector
   listed first in `REGISTRY` (D29). A `PathPattern` is a list of paths in which a
   `*` component stands for exactly one name (D37). A `NamedTag` matches a
   directory with the given name that holds a valid `CACHEDIR.TAG` containing the
   given text, whatever sits beside it; `cargo-target` uses it for a `target/`
   holding cargo's tag (D53, D62). A tag-less `target/` beside `Cargo.toml` is not
   claimed, since `cargo clean --target-dir` refuses it; the walk descends into
   it. The `Cargo.toml` beside a claimed `target/` decides only its clean method
   and whether it is an orphan. With it, the command is `cargo clean
   --manifest-path <parent>/Cargo.toml --target-dir <path> --config
   build.build-dir="<path>"`: `cargo clean` also removes cargo's build dir, so
   both are pinned to the shown path (D63). A
   `ConfiguredTargetDir` matches a directory listed in
   `HostContext::cargo_target_dirs` that holds cargo's tag, so the configured
   shared target dir goes to `cargo-shared-target`, never to `cargo-target` (D54).
   A `Probe` never matches a directory, and a path that is not valid UTF-8 is never
   claimed. A signature driven by a tag (`CacheDirTag`, `NamedTag`,
   `ConfiguredTargetDir`) never claims the scan root, a Volume root,
   the home directory or an ancestor of it, or a repository root; the walk descends
   into them instead (D35).
4. The winner returns a `Claim`. The walker sizes the claimed directory as a whole
   and does not run detectors inside it, so one directory is never counted twice.
   `Claim::item(size_bytes)` then builds the `Item`: staleness, the clean method and
   orphan status come from the detector's functions; Category, Safety, id, label,
   recurrence tip and note (a caution such as "Close Firefox first.") are copied
   from it. A `StalenessSignal::NewestMtime` takes the newest of the named files'
   mtimes, then, when asked, the `dir_mtimes`, then the `nested_dir_mtimes` whose
   inner name it lists in `nested_dirs`, from the claimed directory only, never
   its parent; a tie goes to the earlier one, and a nested winner is reported as
   its key, such as `debug/deps` (D58, D64). Both cargo detectors list `deps`,
   `.fingerprint` and `incremental`: `cargo check`, `cargo test`, clippy and
   rust-analyzer write only there, so a profile dir's own mtime would miss them. For a Build artifacts Item only, `Claim::item` also sets
   the `owner` with `Owner::of(project, path)` (D56): its kind is the first of
   Build leftover (below `<pkgbuild_dir>/src/`), Agent checkout, Worktree and Repo,
   and its group is the PKGBUILD dir for a Build leftover, else the main
   repository, else the repository root. A worktree's owner keeps its
   `gitdir_missing` and `last_commit_at`, which `stale_worktree(item, now,
   settings)` reads (D57).
5. Whether an Item starts ticked is decided by `preselected(item, now, settings)`
   (D16): only orphaned or stale emerald Items. Amber Items and Unknown staleness are
   never pre-selected.
6. After the walk, the engine sizes each directory directly inside `~/.cache` as a
   `CacheEntry` and calls `cache_remainder::remainder(home, entries, claimed)` with
   every Item the walk claimed. An entry that holds a claimed Item or lies inside one
   is left out. Each remaining entry over 50 MiB becomes an amber Item of its own; the
   rest become one emerald Item at `~/.cache` whose `rm` lists each path (D38).
7. Then the engine calls `cargo_target::scope_recurrence_tip(items)` once over
   the Scan's Items. It keeps the copy-only tip (D21) on a `cargo-target` Item only
   when its owner's group holds at least two `cargo-target` Items, one of them a
   Worktree or an Agent checkout, and clears it on every other `cargo-target` Item
   (D60).

**Descent and sizing are decided in the core.** The scan engine must use the
functions in `detectors/walk.rs` for both, and must not reimplement them:

- `walk::visit(candidate)` returns `Visit::Claimed(claim)` or `Visit::Descend`. On
  `Claimed`, the engine sizes the directory as its whole subtree and classifies
  nothing inside it. On `Descend`, it offers each child it may enter as a
  `Candidate` of its own.
- `walk::may_enter(kind, dev, scan_dev)` decides which children are entered, both
  when descending and when sizing a claimed directory: only a `Dir` on the scan's
  device. `kind` and `dev` come from `lstat`, so a symlink is never followed and
  another filesystem is never crossed (AGENTS.md §2).

`fixture.rs` decides descent and sizing through these same functions, so its tests
pin the rule the engine runs, not a copy of it.

### The engine contract

Some evidence needs reads the per-directory walk does not make. The engine makes
them itself, with no shell and without following symlinks, and hands the core
plain data:

- **The cargo config, before the walk.** Read the legacy `~/.cargo/config`
  when it exists, else `~/.cargo/config.toml`, as cargo does (D65), whole and
  at most 64 KiB, never through the `MAX_READ_BYTES` per-directory read: a
  `[build]` table past 4 KiB would be cut off and the shared dir would look
  orphaned. Pass the text to
  `adapters::cargo_config::target_dir(text, home)` and add the result to
  `HostContext::cargo_target_dirs`. Add the values of `CARGO_TARGET_DIR` and
  `CARGO_BUILD_TARGET_DIR` too, when set, since the recurrence tip suggests the
  first and no config file shows it (D59). `config.toml` is never in
  `files_to_read`.
- **The reflog tail, per checkout.** `ProjectContext::last_commit_at` is the time
  of the last line of `<gitdir>/logs/HEAD`, the checkout's own reflog: for a linked
  worktree, the worktree's, not the main repository's. The newest entry is the
  last line and the file can be long, so read its tail, not its head.
- **The gitdir and the PKGBUILD.** `gitdir_missing` is set when a worktree's
  `.git` file points at a gitdir that does not exist, and `pkgbuild_dir` is the
  nearest ancestor holding a regular file named `PKGBUILD`.

### Adding a detector

1. Add one file in `crates/leteo-core/src/detectors/` holding a
   `pub const DETECTOR: Detector` and its unit tests, and declare it with
   `pub mod` in `detectors/mod.rs`.
2. Add one entry for it to `REGISTRY`. Place it before any equally specific
   detector it should win against.
3. Add one fixture test in `detectors/fixture.rs` showing that it claims the
   directory it should, and nothing else.

No other file changes: the walker learns the new `files_of_interest`,
`files_to_read` and `NewestMtime` `nested_dirs` through the registry.

## The IPC rule

Components never call `invoke()`. Each area of the backend gets one typed wrapper
module in `src/lib/` (today `src/lib/appInfo.ts`, exporting `getAppInfo()`, and
`src/lib/volumes.ts`, exporting `listVolumes()`), and the UI imports that.

This is a gate, not a habit. `biome.jsonc` applies `noRestrictedImports` to all of
`src/**` except `src/lib/**`, so a new folder or a file at the `src/` root, such as
`src/main.tsx` or `src/nav.ts`, is covered without touching the config. It bans the
`@tauri-apps/api` package root as well as `@tauri-apps/api/core`, because the root
re-exports `core` and `import { core } from '@tauri-apps/api'` reaches `invoke()`
just the same. Other subpaths, such as `@tauri-apps/api/event`, are banned too: they
get wrappers in `src/lib/` when a feature needs them. `npm run lint` fails on any of
these. Tests are exempt (`src/test/**`, `*.test.ts`, `*.test.tsx`). `src/test/setup.ts`
mocks `@tauri-apps/api/core`, and an unmocked command throws.
`scripts/check-ipc-rule.test.mjs` plants each of these imports in a scratch copy of
the project and checks that Biome rejects it, and that `src/lib/` and tests pass.

To add a command:

1. Add the domain type or rule in `leteo-core`.
2. Add the command in `src-tauri/src/commands/` and register it in
   `src-tauri/src/lib.rs`.
3. Add or extend the wrapper in `src/lib/`, and its case in `src/test/setup.ts`.

## Capabilities and security

- `src-tauri/capabilities/default.json` grants **`core:default` only**, on window
  `main`.
- No Tauri plugins are registered: no filesystem, shell, opener, dialog or
  notification access.
- `tauri.conf.json` sets a strict CSP (`default-src 'self'`). Fonts are bundled
  locally, so nothing loads from a CDN.
- The production `csp` has `style-src 'self'` and no `'unsafe-inline'`: Vite emits
  the stylesheet as a file and no component uses a `style=` prop. `devCsp`, which
  Tauri applies only under `npm run tauri dev`, is the same policy plus
  `'unsafe-inline'` in `style-src`, because Vite's dev server injects `<style>` tags
  for HMR. `src/styles/styles.test.ts` keeps the two in step.

Changing `src-tauri/capabilities/` is a **gated action**. It needs explicit approval
before it is made, like adding a dependency.

### The root helper

Privileged work never runs in the app. It goes to `leteo-helper`, which runs as root
and is reached only through polkit, as `pkexec /usr/lib/leteo/leteo-helper`: polkit
decides whether it runs. The helper adds no Tauri capability or plugin, so the app
still grants `core:default` only. Its full contract is in the `//!` docs of
`crates/leteo-helper/src/lib.rs`. In short:

- **Intent only.** The helper takes no command-line arguments, and any argument is
  refused. stdin holds one `PrivilegedOp` as JSON, at most 64 KiB
  (`STDIN_MAX_BYTES`), with nothing after it. The caller never sends a path, an argv
  or a tool name: an op has no field for one, so it is refused as an unknown field
  or an invalid name.
- **Privilege first.** Before stdin is read, the effective uid, read from
  `/proc/self/status`, must be 0 and `PKEXEC_UID` must be a decimal `u32`. The audit
  line records `PKEXEC_UID` as **attribution, not authentication**: anyone already
  root can run the helper with any value, so polkit is the gate, not the variable.
- **Checked again as root.** The helper calls `validate()` again on the op it
  parsed, then re-checks it against the live system. `remove-orphans` may name only
  packages `pacman -Qdtq` lists now. `snapper-delete` must name an existing snapper
  config, and may not touch snapshot 0, the snapshot mounted as `/` or the btrfs
  default subvolume. A lookup that fails or prints output that does not parse
  refuses the op: the re-check fails closed.
- **Commands from core only.** The helper runs each argv of `leteo-core`'s
  `PrivilegedOp::commands()`, never the one-line `command()`, and stops at the first
  that fails. Every child runs by an absolute `/usr/bin/…` path with no shell, a
  cleared environment holding only `PATH=/usr/bin:/usr/sbin` and `LC_ALL=C` (plus
  `HOME=/root` for an op), a null stdin and `/` as its working directory. Probes
  also get a 10 s deadline. An op child's stdout and stderr are pipes the helper
  owns and relays live, so a caller that stops reading never kills a root tool
  with `SIGPIPE` part way through.
- **Its own exit codes.** The helper exits 0 to 9, each an `Exit` variant: `Ok`,
  `OpFailed`, `BadInput`, `NotRoot`, `NoCaller`, `Rejected`, `ProbeFailed`,
  `ToolMissing`, `AuditFailed` and `AuditIncomplete`. A child's exit code is never
  passed through; it goes to stderr and the audit line. 126 and 127 are pkexec's
  (dismissed, not authorised), 101 is a Rust panic and 128 and above is a signal,
  so the helper never returns any of them. The table, with each code's meaning, is
  in the crate docs.
- **The audit log.** `/var/log/leteo/audit.jsonl`, one JSON line per op, mode 0644
  in a root-owned directory of mode 0755, so History can read it without root. It
  is prepared before the op runs. The directory must be a real directory owned by
  root and writable by no group or others, and the file a regular file owned by root
  with one link. Anything else, a symlink included, is refused, never repaired. Once
  the file has reached 5 MiB it is renamed to `audit.jsonl.1`, replacing the copy
  there, so one old copy is kept. No variable, argument or cargo feature moves the
  log; only the crate's unit tests point it at a fixture directory. If the log
  cannot be prepared, the exit is `AuditFailed` and nothing is read, probed or run.
  Only preparation gates the op: the line is written after it, and if that write
  fails, as on a full disk where the file already exists, the op has run and the
  exit is `AuditIncomplete`. A `reason`, and a refusal's `args`, are cut to 1 KiB,
  so caller-sized text cannot rotate the log's history away cheaply.

Nothing in the app launches the helper yet. Installing it at that path, with its
polkit `.policy` file, comes with packaging.

## Versions

The product version lives in three fields, one per toolchain, and all of them ship:

| Field | Read by |
|---|---|
| `package.json` `.version` | npm |
| `Cargo.toml` `[workspace.package] version` | Cargo. Every member crate inherits it, `leteo-helper` included. |
| `src-tauri/tauri.conf.json` `.version` | Tauri, which names the bundles with it, and `get_app_info`, which reports it via `app.package_info().version` |

`scripts/check-versions.mjs` fails if they disagree. It also checks the `leteo` and
`leteo-core` entries in `Cargo.lock`, so a bump without a rebuild is caught. The
`leteo-bench` and `leteo-helper` entries are not checked yet. It
uses Node built-ins only and runs in both halves of `scripts/checks.sh`
(`frontend` and `rust`). To bump the version, change all three fields and
rebuild so `Cargo.lock` follows.
