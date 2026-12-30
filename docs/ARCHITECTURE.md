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
  │  pkexec --disable-internal-agent           │
  │    /usr/lib/leteo/leteo-helper             │
  │  stdin:  one PrivilegedOp as JSON          │
  │  out:    streamed stdout/stderr, exit code │
  └────────────────────────────────────────────┘
```

Requests flow down from the UI. Dependencies point inward: `domain/` and `ports/`
depend on nothing outside `leteo-core`, and adapters implement the traits in
`ports/`. Today seven paths run through it: `get_app_info`, `list_volumes`, the
Scan commands (`start_scan`, `cancel_scan` and `rescan_category`), the Run
commands (`build_plan`, `preflight`, `start_run`, `stop_run` and `answer_gate`),
`list_snapshots`, the settings commands (`get_settings`, `list_detectors` and one
per setting, see [Settings](#settings)) and the history commands (`list_runs` and
`list_privileged_actions`).
`list_volumes` runs `findmnt` and `lsblk` in `src-tauri/src/adapters/volumes.rs`
and hands their text to the pure `leteo_core::adapters::volumes::volumes`, which
parses it into `domain::Volume`s. The Scan commands call the engine in
`src-tauri/src/adapters/scan/`, which walks the disk itself and hands each
directory's evidence to the pure `leteo_core::detectors::walk::visit_with`, then
the findings to the pure `leteo_core::detectors::scan::report` (see
[The Scan engine](#the-scan-engine)). The Run commands call
`src-tauri/src/adapters/run/`, which rebuilds the Plan with the pure
`leteo_core::domain::Plan::from_selection`, preflights its Steps against the pure
`protected_reason` and spawns them, launching the helper for a Gate the user
authenticates (see [Runs](#runs)). `list_snapshots` calls
`src-tauri/src/adapters/snapshots.rs`, which launches the helper's read-only query
ops through the query Gate and hands their documents to the pure
`leteo_core::domain::snapshots_view` (see
[Listing snapshots](#listing-snapshots-the-query-gate)). The settings commands
call `src-tauri/src/adapters/settings_store.rs`, which keeps `Settings` in
`settings.json` and has the pure `Settings` setters, such as
`Settings::add_protected_path`, validate each change (see [Settings](#settings)). `list_runs` calls
`src-tauri/src/adapters/run_history.rs`, which reads back the pure
`domain::RunRecord`s a Run appended (see [Runs](#runs)). `list_privileged_actions`
takes no arguments and calls `src-tauri/src/adapters/audit_log.rs` on the fixed
`AUDIT_LOG` and `AUDIT_LOG_ROTATED` paths from `leteo-core`, which reads the
helper's audit log back into the pure `domain::AuditEntry` (see [Runs](#runs)).
`load_remembered_choices`, `save_remembered_choices` and `forget_remembered_choices`
call `src-tauri/src/adapters/remembered_choices.rs`, which keeps the user's remembered
emerald choices in `<app_data_dir>/remembered-choices.json`, bounded by the pure
`domain::prune_choices` (see [Remembered choices](#remembered-choices)).
These adapters call pure
functions, not traits, so `ports/` is still a documented, empty module (D78). Add
a port only when a domain rule needs one.

`leteo-helper` is not part of the app process. It is a separate binary that runs
as root, and the app reaches it only by spawning
`pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper` (D184). The app writes one `PrivilegedOp` as JSON to
its stdin. It reads back the op's stdout and stderr, streamed live, and the
helper's own exit code. A read-only query op's stdout is instead one JSON
document the helper writes itself (see [The root helper](#the-root-helper)).
The helper depends on `leteo-core` for `PrivilegedOp`, its `validate()` and
`commands()`, the query ops' argv builders and document types, and the pure
parsers. The Run engine is the
only caller: it launches the helper for a gated Step once the user authenticates
its Gate (the Gate flow in [Runs](#runs), D172). `src-tauri` never depends on the
crate.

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
│   │   │   ├── lib.rs         walk, walk_std, WalkOptions, Totals, peak_rss_kb (the Scan's walker is a copy, D71)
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
│   │   │   ├── system.rs      the System port, RealSystem, its probes and captures (I/O adapters)
│   │   │   ├── query.rs       the read-only query ops: root-side discovery, captures, the stdout document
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
│           │   ├── snapshot_query.rs  the query ops' argv builders, SnapshotListing, ProtectedSnapshots, QgroupReading, Quotas: their stdout document (D18, D245)
│           │   ├── snapshots.rs       snapshots_view, config_placements, SnapshotsView, SnapshotsOutcome, QuotaState, RawFilesystem: snapshot Items, placed against the scanned Volume, and the read-only btrfs view (D246–D249, D251)
│           │   ├── clean_method.rs    CleanMethod: how an Item is removed, and its display
│           │   ├── item.rs            Item (with unavailable, D220, and snapshot, SnapshotMeta), RecurrenceTip
│           │   ├── project_group.rs   ProjectGroup: the checkout an Item sits in (D113)
│           │   ├── owner.rs           Owner, OwnerKind, WorktreeActivity, stale_worktree (D86, D87)
│           │   ├── evidence.rs        DirEvidence, Entry, EntryKind, ProjectContext, HostContext, the tool_paths keys (PNPM_STORE, YARN_CACHE, UV_CACHE, PIP_CACHE, GO_BUILD_CACHE, GO_MOD_CACHE, HF_HUB and the rest)
│           │   ├── settings.rs        Settings and its setters, agent-checkout-root matching, protected and excluded paths: is_protected, protecting_entry, is_excluded, the *Error enums
│           │   ├── preselect.rs       preselected(): which Items start ticked (D16)
│           │   ├── scan.rs            ScanOutcome, ScanReport, CategoryResult, ScanItem, DeniedPath, ScanProgress, ProbeReading, ProgressThrottle, upsert_category
│           │   ├── volume.rs          Volume, VolumeMount, the pseudo-fs and home rules (D40), walk_mounts (D77, D81)
│           │   ├── scan_result.rs     ScanResult, ItemId: what one Scan found (D58)
│           │   ├── pins.rs            Pin, PinIndex, PinStatus, canonical_tool: the pin index (D15, D117–D119)
│           │   ├── toolchain.rs       Toolchain, ToolchainManager, ToolchainDefaults, UNPINNED_TOOLTIP: an installed version and its flag (D230)
│           │   ├── uninstall.rs       uninstalls_exactly(): whether an uninstall command removes only the directory shown (D311)
│           │   ├── plan.rs            Plan, Step, StepKind, MoveRequest, MovePath, PlanError: from_selection (D53–D56, D264)
│           │   ├── move_target.rs     MOVE_HEADROOM_BYTES, fits, too_large_for_fs, MoveTarget, MoveFit, move_targets (D265, D266)
│           │   ├── fingerprint.rs     Fingerprint, the FNV-1a 64 encoder, FromStr (D57)
│           │   ├── run.rs             StepOutcome, PreflightResult, RunEvent, RunReport, protected_reason, blocking_dependency
│           │   ├── gate.rs            PKEXEC, HELPER, PKEXEC_ARGS, gate_launch, POLKIT_ACTION, POLKIT_POLICY, AUDIT_LOG, AUDIT_LOG_ROTATED, GateDecision, GateSkipReason, gate_outcome (D172, D173, D177, D183, D184)
│           │   ├── reconciliation.rs  Reconciliation, DfReading, reconcile, touched_mounts (D146, D147), compresses, may_be_compressed (D219), commit_interval_secs, settle_deadline_secs, settle_window, settled, SettleWindow, SettleReading, DEFAULT_COMMIT_SECS, SETTLE_MARGIN_SECS, SETTLE_POLL_SECS (D275)
│           │   ├── gap.rs             attribute_gap, GapCause, GapCauseKind, GapEvidence, held_open, deleted_target, OpenFd, OpenFdScan, OpenFiles, HeldOpen: why Not yet returned has not come back
│           │   ├── audit.rs           AuditEntry, AuditResult: one line of the helper's audit log, as History shows it
│           │   ├── history.rs         RunRecord, RunVolume, RunMount, PlannedStep, RUN_HISTORY_SCHEMA_VERSION: one history line (D148)
│           │   └── remembered.rs      RememberedChoice, RememberedChoices, prune_choices, is_choice_key: the remembered emerald choices and their bound
│           ├── detectors/
│           │   ├── mod.rs             Detector, Signature, Candidate, Claim, REGISTRY, classify, classify_enabled, DetectorInfo, detector_infos
│           │   ├── cachedir_tag.rs    the generic CACHEDIR.TAG detector
│           │   ├── thumbnails.rs      ~/.cache/thumbnails
│           │   ├── trash.rs           ~/.local/share/Trash, emptied by gio or find (D39)
│           │   ├── jetbrains.rs       ~/.cache/JetBrains/*, one Item per IDE version
│           │   ├── vscode.rs          Code, Code - OSS and VSCodium caches
│           │   ├── firefox.rs         each profile's cache2
│           │   ├── zen.rs             each Zen Browser profile's cache2 (D218)
│           │   ├── chromium.rs        Chromium, Chrome and Brave caches
│           │   ├── node_modules.rs    each project's node_modules, scoped to projects (D109, D114, D115)
│           │   ├── python_venv.rs     a venv-shaped dir holding pyvenv.cfg beside a project manifest, emerald (D231, D232, D237)
│           │   ├── python_venv_unmanaged.rs  a venv with no manifest beside it, amber, never pre-selected (D231, D237)
│           │   ├── python_pycache.rs  each repository's __pycache__ dirs, and aggregate(): one rm Item per repository root (D233)
│           │   ├── npm.rs             ~/.npm/_cacache, cleaned by npm with --cache pinned (D112)
│           │   ├── pnpm.rs            the pnpm store, pruned by pnpm with --store-dir pinned (D111, D112)
│           │   ├── yarn.rs            the yarn cache, cleaned by yarn with --cache-folder pinned (D111, D112)
│           │   ├── bun.rs             ~/.bun/install/cache, cleaned by bun pm cache rm (D112)
│           │   ├── uv.rs              ~/.cache/uv, cleaned by uv cache clean with --cache-dir pinned (D234)
│           │   ├── pip.rs             ~/.cache/pip, cleaned by pip cache purge with --cache-dir pinned (D234)
│           │   ├── poetry.rs          ~/.cache/pypoetry/{cache,artifacts}, rm of each; POETRY_CACHE moves it (D278)
│           │   ├── conda_pkgs.rs      <conda root>/pkgs, cleaned by conda clean --all -y; CONDA_ROOTS (D278)
│           │   ├── conda_env.rs       <conda root>/envs/*, one amber Item per env, conda env remove -y --prefix (D278)
│           │   ├── go_build.rs        ~/.cache/go-build, go clean -cache only at a probe-reported path, else rm (D280)
│           │   ├── go_mod.rs          ~/go/pkg/mod, go clean -modcache only at a probe-reported path, else chmod -R u+w then rm (D280)
│           │   ├── pacman_cache.rs    /var/cache/pacman/pkg, a Probe sized by its find listing, the paccache-trim Gate (D213–D217)
│           │   ├── docker.rs          docker system df into Containers Items; claims /var/lib/docker (D103)
│           │   ├── podman.rs          podman system df into Containers Items; claims ~/.local/share/containers/storage (D238)
│           │   ├── libvirt.rs         session() and system(): the libvirt images post-passes over FileEntrys; system Items are unavailable sudo virsh commands (D238)
│           │   ├── agent_worktree.rs  is_agent_worktree(), judge(), changed_since_review(), item(): the agent worktrees post-pass over what git says of each (D315)
│           │   ├── vm_image.rs        images(): the loose VM disk image post-pass, over 1 GiB on disk, Large files & games (D238, D252, D254)
│           │   ├── large_file.rs      largest(): the largest-unclaimed-files post-pass, the 50 largest over 512 MiB on disk, amber, Large files & games (D253, D254)
│           │   ├── steam.rs           games(): the Steam games post-pass over app manifests, unavailable InSteam Items; PREFIX and SHADER_CACHE: compatdata/<appid> and shadercache/<appid> in every library_roots() library (D272, D273)
│           │   ├── journal.rs         journalctl --disk-usage into one amber gated journal-vacuum Item over 500 MiB; retarget(); claims /var/log/journal (D239)
│           │   ├── coredump.rs        /var/lib/systemd/coredump as the gated coredump-clean Item, coredumpctl list as a zero-byte count (D239)
│           │   ├── hugging_face.rs    each HF hub repo dir, one amber Item each; $HF_HOME through HF_HUB (D227)
│           │   ├── ollama.rs          ollama list into one amber Item per model, ollama rm <model>; claims ~/.ollama/models (D227)
│           │   ├── ollama_system.rs   /usr/share/ollama/.ollama as a denied reading naming ollama rm (D227)
│           │   ├── lm_studio.rs       each LM Studio publisher/model dir, one amber Item each (D227)
│           │   ├── cargo_registry.rs  ~/.cargo/registry, rm of its cache subdirs (D85)
│           │   ├── cargo_git.rs       ~/.cargo/git, rm of its cache subdirs (D85)
│           │   ├── rustup.rs          ~/.rustup/toolchains/*, one amber Item per toolchain (D91)
│           │   ├── nvm.rs             ~/.nvm/versions/node/*, one amber Item per Node version, always rm (D230)
│           │   ├── sdkman.rs          ~/.sdkman/candidates/*/*, one amber Item per candidate version, always rm (D230)
│           │   ├── pyenv.rs           ~/.pyenv/versions/*, one amber Item per Python version, pyenv uninstall -f (D230)
│           │   ├── asdf.rs            ~/.asdf/installs/*/*, one amber Item per tool version, asdf uninstall (D230)
│           │   ├── mise.rs            ~/.local/share/mise/installs/*/*, one amber Item per tool version, mise uninstall tool@version (D230)
│           │   ├── toolchains.rs      identity(), flag_unpinned(): a version dir's tool and version, and the post-walk unpinned flag (D230)
│           │   ├── cargo_shared_target.rs  the configured shared target dir (D84)
│           │   ├── cargo_target.rs    target/ and the scope_recurrence_tip post-pass (D83, D90)
│           │   ├── gradle.rs          CACHE: ~/.gradle/{caches,wrapper/dists}; BUILD and PROJECT_CACHE: build/ and .gradle/ beside build.gradle(.kts), never ~/.gradle; rm of each (D279)
│           │   ├── maven.rs           REPOSITORY: ~/.m2/repository; TARGET: target/ beside pom.xml unless cargo's; rm of each (D279)
│           │   ├── ruby.rs            GEMS: ~/.gem/ruby/* and ~/.local/share/gem/ruby/*, one amber Item per ABI dir; BUNDLE: vendor/bundle below a Gemfile.lock (D281)
│           │   ├── composer.rs        CACHE: ~/.cache/composer through COMPOSER_CACHE; VENDOR: vendor/ beside composer.lock and no Gemfile.lock (D281)
│           │   ├── dart.rs            PUB_CACHE: ~/.pub-cache through PUB_CACHE; DART_TOOL and BUILD: .dart_tool/ and build/ beside pubspec.yaml (D281)
│           │   ├── zig.rs             GLOBAL_CACHE: ~/.cache/zig; ZIG_CACHE, ZIG_CACHE_LEGACY and ZIG_OUT: .zig-cache/, zig-cache/ and zig-out/ beside build.zig; rm of each (D283)
│           │   ├── haskell.rs         STACK_WORK: .stack-work/ beside stack.yaml; DIST_NEWSTYLE: dist-newstyle/ beside *.cabal or cabal.project, never in home; ~/.stack/{programs (amber),snapshots,indices}, the Cabal store; rm of each (D283)
│           │   ├── elixir.rs          BUILD and DEPS: _build/ and deps/ beside mix.exs; HEX: ~/.hex/packages, never ~/.hex; MIX: ~/.mix; rm of each (D283)
│           │   ├── paru.rs            ~/.cache/paru/clone, rm of the exact path (D221)
│           │   ├── yay.rs             ~/.cache/yay, rm of the exact path (D221)
│           │   ├── cache_remainder.rs the ~/.cache remainder post-pass (D38); occupied() reads a grouped Item's rm operands (D233)
│           │   ├── scan.rs            known_roots, category_result (folds python-pycache per repository, D233), report, replace_category: Scan assembly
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
│               ├── pacman.rs          orphans(): pacman -Qdtq output into orphan names; package_info(): pacman -Qi blocks read by English label (D222); listing(), package_file(), vercmp(), reclaimable(): the cache listing (D213)
│               ├── snapshots.rs       running_snapshots(), default_snapshot(): snapper numbers; parse_subvolume_list(), parse_qgroup_show(), classify_qgroup_show(), exclusive_by_snapshot(): btrfs snapshots and their qgroups
│               ├── snapper.rs         parse_snapper_csv(): snapper --csvout list output into SnapperRows, columns found by header name; config_subvolume(): a config file's SUBVOLUME (D251)
│               ├── cargo_config.rs    target_dir(): build.target-dir from a cargo config (D89)
│               ├── git.rs             gitdir(), last_line(), reflog_time(), main_repo(): worktree .git file and reflog; status(), worktree_list(): git porcelain output
│               ├── go_env.rs          path(): one go env GOCACHE / GOMODCACHE line into the cache path (D280)
│               ├── docker.rs          parse_system_df(), parse_size(), classify_failure(): docker system df and its stderr
│               ├── podman.rs          parse_system_df(): podman system df, read by docker's row parser (D238)
│               ├── virsh.rs           is_volume(): whether virsh vol-list lists a path (D238)
│               ├── vdf.rs             parse(): Valve KeyValues text; library_paths(): libraryfolders.vdf; AppManifest::parse(): an appmanifest_<appid>.acf (D273)
│               ├── journalctl.rs      parse_disk_usage(), is_permission_denied(): journalctl --disk-usage and a journal denial (D239)
│               ├── coredumpctl.rs     count_listing(): the dumps coredumpctl list lists (D239)
│               ├── ollama.rs          parse_list(), parse_size(), manifest_path(): ollama list and a model's manifest (D227)
│               ├── df.rs              parse_avail(), parse_avail_used(): df -B1 --output=avail and --output=avail,used output, header dropped by position
│               ├── toml_subset.rs     the hand-written TOML subset cargo_config and the pin parsers share
│               ├── toolchain_defaults.rs  rustup_settings(), sdkman_current(): the managers' global defaults into Pins (D230)
│               ├── pins/              toolchain pin files into Pins, one parser per format (D116)
│               │   ├── mod.rs         PIN_FILES, pins_of(): one directory's evidence into its pins (D118); indexes_pins_at() (D123)
│               │   ├── tool_versions.rs  .tool-versions (asdf, mise)
│               │   ├── mise_toml.rs   mise.toml and .mise.toml [tools]; out-of-subset values are unknown pins
│               │   ├── nvmrc.rs       .nvmrc (node)
│               │   ├── python_version.rs  .python-version (python)
│               │   ├── rust_toolchain.rs  rust-toolchain.toml and plain rust-toolchain (rust)
│               │   └── sdkmanrc.rs    .sdkmanrc (SDKMAN! candidates)
│               └── fixtures/          findmnt.txt, lsblk.txt (sanitised, hand-written in real lsblk/findmnt shape), docker-*.txt, podman-*.txt, virsh-vol-list.txt, ollama-*.txt, df-avail*.txt, findmnt-btrfs.txt, snapper-csv-*.txt, btrfs-subvolume-list-s.txt, btrfs-qgroup-*.txt, journalctl-*.txt, coredumpctl-list.txt
│                   ├── defaults/      hand-written rustup settings files for toolchain_defaults
│                   └── pins/          hand-written pin files, named unlike the real ones so no tool reads them
├── src-tauri/                 Tauri shell (package `leteo`, lib `leteo_lib`)
│   ├── Cargo.toml         depends on leteo-core, tauri, tauri-plugin-opener and serde_json (D127)
│   ├── build.rs
│   ├── tauri.conf.json        window `main`, CSP, bundle targets
│   ├── capabilities/
│   │   └── default.json       core:default, plus opener:allow-open-url scoped to steam://*
│   ├── icons/
│   └── src/
│       ├── main.rs
│       ├── lib.rs             Builder: registers the opener plugin and the commands, manages the ScanSession, RunSession and SettingsLock, runs the app
│       ├── gpu_env.rs         configure(): WebKitGTK/NVIDIA env before the webview (D70)
│       ├── adapters/          I/O adapters (D5)
│       │   ├── mod.rs
│       │   ├── process.rs     run(): one tool, absolute path, no shell, C locale, deadline and cancel flag
│       │   ├── tool_env.rs    moving_vars(): the variables a program must not inherit, by program (D311)
│       │   ├── volumes.rs     detect(): runs findmnt and lsblk, reads $HOME
│       │   ├── worktrees.rs   inspect(), preflight(): asks git about an agent worktree, for a Scan and before a Step (D315)
│       │   ├── df.rs          readings(): one df -B1 --output=avail,used per touched mount point; avail(): one --output=avail for a Move's target; None when it fails
│       │   ├── snapper.rs     read-only, global /etc/snapper/configs presence probe; subvolumes(): each config's SUBVOLUME (D306)
│       │   ├── steam.rs       installed(): read-only probe for an executable steam on an absolute PATH entry or the com.valvesoftware.Steam Flatpak app directory; runs no process
│       │   ├── atomic_file.rs replace(): a synced temp file and a rename, shared by the JSON stores
│       │   ├── scan_cache.rs  store(), load(): each Volume's last completed Scan on disk (D127)
│       │   ├── settings_store.rs  load(), store(), SettingsLock: the user's settings.json (D139)
│       │   ├── run_history.rs append(), list(): one JSON line per finished Run, appended and synced (D149)
│       │   ├── remembered_choices.rs  load(), store(): the remembered emerald choices; a file that cannot be read is none
│       │   ├── audit_log.rs   list(): the helper's audit log and its rotated copy, read-only, bad lines skipped (D208, D209)
│       │   ├── snapshots.rs   list_snapshots(): the last listing's Category dropped, the query Gate's two launches, each config placed against the scanned Volume, then the Snapshots Category upserted into the last Scan (D243, D246, D251)
│       │   ├── scan/          the Scan engine
│       │   │   ├── mod.rs     scan(), rescan(), ScanSession, LastScan, ScanError, run_scan(), run_rescan()
│       │   │   ├── walker.rs  the parallel std walker, ported from leteo-bench (D71)
│       │   │   ├── evidence.rs  lstat kinds, mtimes, bounded reads, git context
│       │   │   ├── probe.rs   runs a Probe detector's argv and returns its stdout
│       │   │   ├── host.rs    host_context(), cleaned_dir(): commands in /usr/bin and each tool's own cache path (D310)
│       │   │   ├── toolchain_defaults.rs  read(): each version manager's global default (D312)
│       │   │   └── tests.rs   real-filesystem tests on temp-dir fixtures
│       │   └── run/           the Run engine: the first code path that deletes
│       │       ├── mod.rs     plan_for_selection(), preflight_selection(), start(), RunSession, RunStep, RunError
│       │       ├── preflight.rs  preflight_step(): lstat, st_dev, protected paths, /proc in-use; a Move's destination, open handles and fit
│       │       ├── exec.rs    execute(): Steps in order, process groups, streamed lines, stop, the Gate wait, a Move's four argvs
│       │       ├── open_files.rs  read(): /proc/*/fd links ending " (deleted)", stat'ed through the link, as the user and within 2 s; unreadable processes counted
│       │       ├── left_behind.rs  measure(): what a failed or stopped removal left of its trees, an lstat walk as the user within 2 s and 200 000 entries (D307)
│       │       ├── gate.rs    gate_command(), run_gate(), capture_gate(), helper_installed(), GateWait: the pkexec launch and its capture mode (D244)
│       │       └── tests.rs   real-process tests on temp-dir fixtures
│       └── commands/
│           ├── mod.rs
│           ├── app_info.rs    get_app_info
│           ├── history.rs     list_runs, list_privileged_actions
│           ├── remembered.rs  load_remembered_choices, save_remembered_choices, forget_remembered_choices
│           ├── run.rs         build_plan, preflight, start_run, stop_run, answer_gate
│           ├── scan.rs        start_scan, cancel_scan, rescan_category, load_cached_scan
│           ├── settings.rs    get_settings, list_detectors and one setter per setting
│           ├── snapshots.rs   list_snapshots
│           ├── steam.rs       steam_installed
│           └── volumes.rs     list_volumes, move_targets
├── src/                       React frontend
│   ├── main.tsx
│   ├── App.tsx
│   ├── App.test.tsx
│   ├── nav.ts                 NAV_ITEMS
│   ├── vite-env.d.ts
│   ├── components/            Rail, Header, Overview, Settings, History, VolumePicker, icons (+ tests)
│   │   ├── ReviewHost.tsx     ReviewProvider: the one review sheet over any screen, and the Plan tray's figures
│   │   ├── ReviewHost.test.tsx
│   │   ├── ReviewSheet.tsx    Plan review, leaving Steps out, dry run and Start run handoff
│   │   ├── ReviewSheet.test.tsx
│   │   ├── RunView.tsx        Run screen: status pill, Stop run, Step list, Reconciliation, output well
│   │   ├── RunView.test.tsx
│   │   ├── CategoryScreen.tsx Category screen state ladder: Header, no-Scan, scanning, stale, Not measured, empty state, table
│   │   ├── CategoryScreen.test.tsx
│   │   ├── PackageCaches.tsx  Package caches screen: grouped by Tool, rustup toolchains not selectable
│   │   ├── PackageCaches.test.tsx
│   │   ├── Containers.tsx     Containers screen: Docker readings, Docker error, gated prune, grouped by Kind
│   │   ├── Containers.test.tsx
│   │   ├── SystemApps.tsx     System & apps screen: app caches and Trash, grouped by Section
│   │   ├── SystemApps.test.tsx
│   │   ├── LargeFiles.tsx     Large files & games screen: VM images, AI models and the largest unclaimed files, grouped by Section, none pre-selected
│   │   ├── LargeFiles.test.tsx
│   │   ├── MovePanel.tsx      Large files' Move panel: target Volume radiogroup, fit lines, Folder field, the four commands
│   │   ├── MovePanel.test.tsx
│   │   ├── Snapshots.tsx      Snapshots screen: the List snapshots Gate, snapper rows grouped by Config, the quotas note, the read-only btrfs panels
│   │   ├── Snapshots.test.tsx
│   │   ├── GateCard.tsx       the amber "Needs admin rights" Gate card, shared by RunView and Snapshots
│   │   ├── GateCard.test.tsx
│   │   ├── TrendChart.tsx     History's inline SVG trend of space freed per Run
│   │   ├── TrendChart.test.tsx
│   │   ├── PrivilegedActions.tsx  History's aside: audit entries, loading, failure, empty and the Run link
│   │   └── PrivilegedActions.test.tsx
│   ├── lib/
│   │   ├── appInfo.ts         typed wrapper for get_app_info
│   │   ├── appInfo.test.ts
│   │   ├── volumes.ts         Volume and MoveTarget types and the typed wrappers for list_volumes and move_targets
│   │   ├── volumes.test.ts
│   │   ├── scan.ts            Scan types and the typed wrappers for start_scan, cancel_scan, rescan_category
│   │   ├── scan.test.ts
│   │   ├── run.ts             Run types, MoveRequest and the typed wrappers for build_plan, preflight, start_run, stop_run, answer_gate
│   │   ├── run.test.ts
│   │   ├── settings.ts        Settings, DetectorInfo, the validate*() mirrors and the typed wrappers for every settings command
│   │   ├── settings.test.ts
│   │   ├── remembered.ts      RememberedChoice and the typed wrappers for load_, save_ and forget_remembered_choices
│   │   ├── remembered.test.ts
│   │   ├── history.ts         RunRecord types, stepsRan() and the typed wrapper for list_runs
│   │   ├── history.test.ts
│   │   ├── audit.ts           AuditEntry types, the typed wrapper for list_privileged_actions and runOf() (D207)
│   │   ├── audit.test.ts
│   │   ├── snapshots.ts       SnapshotsOutcome, SnapshotsView types and the typed wrapper for list_snapshots
│   │   ├── snapshots.test.ts
│   │   ├── steam.ts           openSteamStorage(), uninstallInSteam(): steam:// URLs through the opener plugin, appid validated; the typed wrapper for steam_installed
│   │   ├── steam.test.ts
│   │   ├── format.ts          formatBytes(): SI sizes as the canvas shows them; formatDate(), messageOf()
│   │   └── format.test.ts
│   ├── state/                Scan/Run sessions, Item selection and pure view derivations; no invoke
│   │   ├── scan.ts            latest report and Scan progress across rail navigation
│   │   ├── selection.ts       selected Item keys, reseeded on each new report with the remembered emerald choices (loaded once at startup, written debounced), re-seeded by delta on a threshold change; the removed-in-last-Run marks
│   │   ├── moveQueue.ts       the raw queued-moves store, path → target folder; only selection.ts and moves.ts import it
│   │   ├── moves.ts           queueMove(), cancelMove(), getMoves(), useMoves(): a queued move unticks that Item's removal
│   │   ├── moves.test.ts
│   │   ├── settings.ts        the shared Settings and DetectorInfo[] store the Settings screen, App and BuildArtifacts read
│   │   ├── snapshots.ts       the List snapshots Gate's phase and listed view; merges the snapper Category into the Scan
│   │   ├── snapshots.test.ts
│   │   ├── overview.ts        pure cards, stats and Capacity values
│   │   ├── review.ts          pure Plan summary and preflight-result display mapping
│   │   ├── review.test.ts
│   │   ├── run.ts             reviewed Plan, Step states, output window, report and refusal across navigation; closes a Run's selection, rescanAfterRun()
│   │   ├── run.test.ts
│   │   ├── runSteps.ts        pure Step state mapping, Reconciliation bar and output scroll helpers
│   │   ├── runSteps.test.ts
│   │   ├── trend.ts           pure trend chart derivation: bars, ticks, total freed, summary (D211, D212)
│   │   └── trend.test.ts
│   ├── styles/
│   │   ├── tokens.css         design tokens; the only place hex colours live
│   │   ├── fonts.css          @font-face rules
│   │   ├── app.css
│   │   └── styles.test.ts
│   ├── assets/
│   │   └── fonts/             Inter, Outfit, Fira Code .woff2 + OFL.txt
│   └── test/
│       └── setup.ts           jest-dom, cleanup, Tauri invoke and Channel mock
├── scripts/
│   ├── checks.sh              the gate: npm run checks
│   ├── checks.test.mjs        probes checks.sh's own control flow
│   ├── check-bundle.sh        build.yml's deb/rpm check: helper, policy, tmpfiles, root:root 0755
│   ├── check-bundle.test.mjs  probes check-bundle.sh with stub tools; policy and files maps agree with gate.rs
│   ├── check-versions.mjs
│   ├── check-core-purity.mjs  leteo-core source and dependency gate
│   ├── check-core-purity.test.mjs
│   ├── check-ipc-rule.test.mjs  probes biome.jsonc's IPC import rule
│   ├── aur-bump.mjs           the maintainer's leteo-bin bump: pkgver, sha256sums, .SRCINFO (D229)
│   ├── aur-bump.test.mjs      runs the PKGBUILD's package() and the bump with a stub makepkg
│   ├── release-version.mjs    Promote Release's version policy
│   ├── release-version.test.mjs
│   └── fixtures/
│       └── aur-bump/          SHA256SUMS, a release's checksum file for the bump tests
├── packaging/                 files the deb and rpm install beside the app (tauri.conf.json `files`), and the AUR recipe
│   ├── aur/
│   │   └── leteo-bin/         PKGBUILD and .SRCINFO; installs the release deb (D229)
│   ├── polkit/
│   │   └── com.stvcloud.leteo.helper.policy  the helper's polkit action, auth_admin_keep
│   └── tmpfiles/
│       └── leteo.conf         /var/log/leteo, root-owned 0755, the helper's audit-log directory
├── .githooks/
│   ├── commit-msg             commitlint
│   └── pre-push               scripts/checks.sh
├── .github/
│   └── workflows/
│       ├── pr-checks.yml      runs scripts/checks.sh
│       ├── lint-commits.yml   commit messages and PR title
│       ├── build.yml          Linux bundles (deb, rpm, AppImage); GitHub Release on v* tags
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
| `leteo-core` | `crates/leteo-core/` | The pure domain: `domain/` types and rules, the `detectors/` registry, `ports/` traits, and pure `adapters/` (parsers, formatters: `pairs`, `findmnt`, `mountinfo`, `lsblk`, `volumes`, `pacman`, `flatpak`, `snapshots`, `snapper`, `cargo_config`, `git`, `docker`, `podman`, `virsh`, `journalctl`, `coredumpctl`, `ollama`, `df`, `toolchain_defaults` and `pins`). Synchronous only. No `async fn`, no async runtime, no filesystem, process or network access. Its only dependency is `serde`. |
| `leteo` (`leteo_lib`) | `src-tauri/` | The shell: Tauri setup, the `commands/` layer and the I/O `adapters/`, the Scan engine and the Scan cache among them. It depends on `leteo-core`, `tauri` and `serde_json`, which the Scan cache (D127), the settings store and the Run history use. |
| `leteo-bench` | `crates/leteo-bench/` | Scanner benchmark (OQ1). `publish = false`. **Never an app dependency**: neither `src-tauri` nor `leteo-core` may depend on it, on `jwalk` or on `rayon`. Its std walker won, so `src-tauri/src/adapters/scan/walker.rs` holds a copy of it, not an import (D71). |
| `leteo-helper` | `crates/leteo-helper/` | The polkit root helper: a library holding `run()` and a binary, `leteo-helper`, launched only as `pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper` (D184). It runs one `PrivilegedOp`, after checking it again as root, and keeps the audit log. `publish = false`. It depends on `leteo-core` and `serde_json` only, **never on `tauri`**, and the `depends_only_on_leteo_core_and_serde_json` test fails the gate if another dependency appears. It is **never a dependency** of `src-tauri` or `leteo-core`: the app runs it as a process, not a library. |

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
calls back into it. Its bounded runner is `src-tauri/src/adapters/process.rs`:
absolute path, fixed argv, no shell, stdin closed, `LC_ALL=C.UTF-8` so output
is never translated (D222), each pipe drained on its own thread, a deadline and an optional cancel flag that kill the tool. The Scan's
probes run through it too. The Scan engine, `src-tauri/src/adapters/scan/`, is
the second I/O adapter, and needs no port for the same reason (D78).

`crates/leteo-helper` is that later crate. Its I/O adapters are the probes in
`src/system.rs`: `RealSystem` runs `pacman -Qdtq`, `findmnt -no FSROOT /` and
`btrfs subvolume get-default /` the same way, by absolute path with a fixed argv and
no shell, and returns their text unparsed. `recheck.rs` hands it to the pure
`leteo_core::adapters::pacman::orphans` and
`leteo_core::adapters::snapshots::{running_snapshots, default_snapshot}`. The
same port serves the read-only query ops in `query.rs`: `snapper_installed()`
says whether `/usr/bin/snapper` is a regular file, `snapper_configs()` lists the
valid config names in `/etc/snapper/configs` without following a symlink, and
`capture(argv)` runs one argv from `leteo-core`'s snapshot-query builders and
returns its exit status, stdout and stderr, with a 30 s deadline
(`QUERY_TIMEOUT`). `query.rs` hands the findmnt text to the pure
`leteo_core::adapters::findmnt::parse_findmnt` and a qgroup read's result to
`leteo_core::adapters::snapshots::classify_qgroup_show`. The
probes sit behind the helper's own `System` port, not one in `leteo-core`'s
`ports/`, because the re-check rule and the query discovery that call them live
in the helper.

**Commands stay thin.** A command in `src-tauri/src/commands/` maps IPC arguments to
`leteo_core` calls and maps the results back. No business logic lives there. It
returns `Result<T, String>` so the frontend gets a rejected promise, not a panic.

## Detectors

A detector is one rule for recognising a kind of reclaimable space. Detectors are
pure: they read evidence the Scan collected and never touch the disk themselves.

**Module layout.**

- `domain/` holds the value types the detectors produce and read: `Category`,
  `Safety`, `Staleness`, `PrivilegedOp`, `CleanMethod`, `Item`, `ProjectGroup`,
  the evidence types (`DirEvidence`, `ProjectContext`, `HostContext`), `Owner` and
  the `stale_worktree()` rule, `Settings` and the `preselected()` rule.
  `domain/scan.rs` holds what a Scan reports (`ScanOutcome`, `ScanReport`,
  `CategoryResult`, …) and `ProgressThrottle`.
- `detectors/mod.rs` holds the registry types (`Detector`, `Signature`,
  `StalenessSignal`, `Candidate`, `Claim`), the `REGISTRY` list, and `classify`.
- `detectors/walk.rs` holds the descent rule: `may_enter`, `Visit` and `visit`.
- One file per detector, each exporting a `pub const DETECTOR: Detector`, such as
  `detectors/cachedir_tag.rs`.
- `detectors/cache_remainder.rs` is not a detector but the `~/.cache` remainder
  post-pass, `remainder()` (D38). `detectors/cargo_target.rs` holds a detector
  and a second post-pass, `scope_recurrence_tip()` (D90). `detectors/libvirt.rs`,
  `detectors/vm_image.rs` and `detectors/large_file.rs` are post-passes over
  the regular files the walk reached, `FileEntry`s, each sized on disk with
  its mtime (D238, D252). The walk feeds `vm_image`, `large_file` (D254)
  and `libvirt` (D314). `detectors/steam.rs` holds two detectors and
  `games()`, a post-pass over the Steam app manifests the engine reads, which
  nothing feeds yet (D272). `detectors/agent_worktree.rs` is a post-pass over the
  linked worktrees the walk reached, listed beside the Items inside them (D315). `detectors/gradle.rs` holds three detectors and
  `detectors/maven.rs` two (D279).
- `detectors/scan.rs` is not a detector either. It assembles a Scan's findings
  into a `ScanReport`, and gives the paths a rescan starts from (`known_roots`).
  It lives in `detectors/` because it reads the registry.
- `REGISTRY` in `detectors/mod.rs` lists every detector. Its order is the tie-break.
- `detectors/fixture.rs` is compiled only under `#[cfg(test)]`. It holds an
  in-memory directory tree and a pure walk that drives the detectors the way the
  Scan engine does, so detector tests never touch the real filesystem.

`detectors/` may import from `domain/`; `domain/` never imports from `detectors/`.

**The flow: evidence → classify → claim → Item.**

1. Before the walk, the engine fills the `HostContext` once per Scan (see
   [The engine contract](#the-engine-contract)). The walker in
   `src-tauri/src/adapters/scan/walker.rs` then walks one Volume and, through
   `scan/evidence.rs`, fills a `DirEvidence` per directory, plus a
   `ProjectContext` for the repository it is in. It records file mtimes only for
   `files_of_interest()`, records `dir_mtimes`, the `lstat` mtime of each child
   directory, only where the children are installed toolchain versions
   (`toolchains::holds_versions`, D312), and reads contents only for
   `files_to_read()`. The walker does not fill `nested_dir_mtimes` (D94) yet, so a
   detector that dates a build by its child directories sees none on a real Scan. The name lists are
   unions over the registry (`files_of_interest_with`, `files_to_read_with`), so a
   new detector tells the walker what to collect just by declaring it. The engine
   computes them once per Scan (`Wanted`), not once per directory. A full Scan
   also reads core's `adapters::pins::PIN_FILES`, which no detector declares, for
   the pin index (D116). A file is read
   only if its lstat says it is a regular file, checked again once it is open.
   The walker reads only the first `MAX_READ_BYTES` (64 KiB, D73) of each file to
   read and decodes them lossily (`String::from_utf8_lossy`): a `CACHEDIR.TAG` is
   defined by its first 43 bytes, and `read_to_string` would miss a valid tag with
   a non-UTF-8 tail and could read an unbounded file.
   `ProjectContext` holds the repository root, the main repository when this is a
   linked worktree (`worktree_of`), whether it sits under an agent checkout root,
   `last_commit_at` (the newest entry of the checkout's own reflog), whether a
   worktree's gitdir is missing (`gitdir_missing`, prunable in git's terms, D23)
   and the nearest ancestor holding a `PKGBUILD` regular file (`pkgbuild_dir`).

   A directory's `ProjectContext` is its parent's, replaced where the directory
   holds `.git`. A `.git` directory makes it a repository root. A `.git` file makes
   it a linked worktree: its `gitdir:` line is parsed by `adapters::git`,
   `gitdir_missing` is set when that gitdir does not exist, and the last commit
   time comes from the tail of the gitdir's `logs/HEAD`, read up to
   `MAX_READ_BYTES`. That gitdir may lie on another filesystem. Stat-ing it and
   reading one file there reads that filesystem; it never walks it, so `-xdev`
   still holds.
2. `classify` offers the directory, as a `Candidate` (the directory, its parent's
   and grandparent's evidence, the project, the home directory and the
   `HostContext`), to every
   detector in `REGISTRY`. `HostContext` is plain data the engine fills once per
   Scan: the commands in `/usr/bin`, the Run's only `PATH`; `tool_paths`, the paths tools reported
   for themselves, such as `pnpm store path` under `PNPM_STORE`; and
   `cargo_target_dirs`, the directories configured as cargo's shared target dir.
   The core never reads `PATH`, a cargo config or the environment, or runs a tool
   itself (D39, D89, D111). `scan/host.rs` asks each installed tool in
   parallel, then falls back to its environment variable, then to the detector's
   default (D310). `HF_HUB` comes from `$HF_HOME` (D227).
   The grandparent is `None` when the parent is a root or the directory is inside
   a claimed Item; it lets a rule read a marker two levels up, such as
   `vendor/bundle` below a `Gemfile.lock` (D281). The walker carries it on each
   queued `Unit`; a rescan reads it from the disk unless the parent is the walk
   root.
3. Among the detectors whose `Signature` matches, the most specific wins:
   `KnownPath`, `PathPattern`, `ToolPath`, `ToolPathChild`, `ConfiguredTargetDir`
   and a `Probe` that claims a path (3) > `MarkerBeside`, `DirNamed`, `NamedTag` and `HoldsFile` (2) >
   `CacheDirTag` (1). A tie goes to the detector listed first in `REGISTRY` (D29).
   A `PathPattern` is a list of paths in which a `*` component stands for exactly
   one name (D37). A `ToolPath` matches the path the host resolved under its key,
   when usable, else its default, never both (D111). A `ToolPathChild` matches a
   directory directly inside that same resolved path whose name its `accept`
   function takes (D227). A `DirNamed` matches a
   directory by name when its `accept` function holds, whatever sits beside it, so
   its detector can report an orphan (D109). A `NamedTag` matches a
   directory with the given name that holds a valid `CACHEDIR.TAG` containing the
   given text, whatever sits beside it; `cargo-target` uses it for a `target/`
   holding cargo's tag (D83, D92). A `HoldsFile` matches a directory of any name
   that holds a regular file with the given name when its `accept` function holds;
   the two venv detectors use it for `pyvenv.cfg` (D232). A tag-less `target/` beside `Cargo.toml` is not
   claimed, since `cargo clean --target-dir` refuses it; the walk descends into
   it. The `Cargo.toml` beside a claimed `target/` decides only its clean method
   and whether it is an orphan. With it, the command is `cargo clean
   --manifest-path <parent>/Cargo.toml --target-dir <path> --config
   build.build-dir="<path>"`: `cargo clean` also removes cargo's build dir, so
   both are pinned to the shown path (D93). A
   `ConfiguredTargetDir` matches a directory listed in
   `HostContext::cargo_target_dirs` that holds cargo's tag, so the configured
   shared target dir goes to `cargo-shared-target`, never to `cargo-target` (D84).
   A `Probe` matches only the one directory its `claims` names, and one that
   claims nothing never matches (D103). A path that is not valid UTF-8 is never
   claimed. A signature driven by a tag (`CacheDirTag`, `NamedTag`,
   `ConfiguredTargetDir`) never claims the scan root, a Volume root,
   the home directory or an ancestor of it, or a repository root; the walk descends
   into them instead (D35). `CacheDirTag` also claims only under the home
   directory: a tagged directory elsewhere is the system's (D195).
4. The winner returns a `Claim`. The walker sizes the claimed directory as a whole
   and does not run detectors inside it, so one directory is never counted twice.
   `Claim::item(size_bytes)` then builds the `Item`: staleness, the clean method and
   orphan status come from the detector's functions; Category, Safety, id, label,
   recurrence tip and note (a caution such as "Close Firefox first.") are copied
   from it. `project` is the checkout it sits in, from the candidate's
   `ProjectContext` (`ProjectGroup::of`, D113).
   A `StalenessSignal::NewestMtime` takes the newest of the named files'
   mtimes, then, when asked, the `dir_mtimes`, then the `nested_dir_mtimes` whose
   inner name it lists in `nested_dirs`, from the claimed directory only, never
   its parent; a tie goes to the earlier one, and a nested winner is reported as
   its key, such as `debug/deps` (D88, D94). Both cargo detectors list `deps`,
   `.fingerprint` and `incremental`: `cargo check`, `cargo test`, clippy and
   rust-analyzer write only there, so a profile dir's own mtime would miss them. For a Build artifacts Item only, `Claim::item` also sets
   the `owner` with `Owner::of(project, path)` (D86): its kind is the first of
   Build leftover (below `<pkgbuild_dir>/src/`), Agent checkout, Worktree and Repo,
   and its group is the PKGBUILD dir for a Build leftover, else the main
   repository, else the repository root. A worktree's owner keeps its
   `gitdir_missing` and `last_commit_at`, which `stale_worktree(item, now,
   settings)` reads (D87).
5. Whether an Item starts ticked is decided by `preselected(item, now, settings)`
   (D16): only orphaned or stale emerald Items. Amber Items and Unknown staleness are
   never pre-selected. Before that, `detectors::scan::category_result` sets
   `ScanItem.protected` when the Item's path is, is under, or holds an entry of
   `Settings::protected_paths` (`protecting_entry`, D137), and a protected Item is
   never pre-selected, whatever `preselected` says. For `python-pycache`,
   `category_result` first folds each repository's `__pycache__` Items into one
   Item at the repository root, `rm -rf --one-file-system -- <p1> … <pN>`, with
   `python_pycache::aggregate`, after the `~/.cache` remainder has read them
   unfolded. That Item's protection is judged over its operands, which
   `cache_remainder::occupied` returns as it does for the remainder's grouped
   Item, not over the repository root (D233).
6. The walk sizes each unclaimed directory directly inside `~/.cache` as a
   `CacheEntry`. After the walk, the engine calls `cache_remainder::remainder(home, entries, claimed)` with
   every Item the walk claimed. An entry that holds a claimed Item or lies inside one
   is left out. Each remaining entry over 50 MiB becomes an amber Item of its own; the
   rest become one emerald Item at `~/.cache` whose `rm` lists each path (D38).
7. Then the engine calls `cargo_target::scope_recurrence_tip(items)` once over
   the Scan's Items. It keeps the copy-only tip (D21) on a `cargo-target` Item only
   when its owner's group holds at least two `cargo-target` Items, one of them a
   Worktree or an Agent checkout, and clears it on every other `cargo-target` Item
   (D90).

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
  when it exists, else `~/.cargo/config.toml`, as cargo does (D95), whole and
  at most 64 KiB, never through the `MAX_READ_BYTES` per-directory read. Pass
  the text to
  `adapters::cargo_config::target_dir(text, home)` and add the result to
  `HostContext::cargo_target_dirs`. Add the values of `CARGO_TARGET_DIR` and
  `CARGO_BUILD_TARGET_DIR` too, when set, since the recurrence tip suggests the
  first and no config file shows it (D89). `config.toml` is never in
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

## The Scan engine

The engine is the I/O adapter `src-tauri/src/adapters/scan/`. It walks, sizes and
probes; every rule it applies is a pure `leteo-core` function, and no core rule
calls back into it, so there is no Scan port (D78). It is read-only: nothing in
it removes, truncates or writes a file, and nothing in it runs as root.

**Roots.** `run_scan` resolves the Volume by UUID through `volumes::detect()` and
walks the mounts `domain::walk_mounts` keeps: a mount whose fsroot lies under
the fsroot of another mount on the same subvolume is dropped, and of equal
fsroots only the first is kept. A btrfs snapshot container (fsroot ending in
`.snapshots`, `@snapshots` or `@.snapshots`) is never walked (D41, D77, D81). Each root is `lstat`ed, and its `st_dev` bounds everything below it.
Every mount target of every detected Volume goes into the skip set: a child
directory whose path is one of them is not entered, even on the same device,
which catches a bind mount of the same filesystem. A root is never skipped
itself, only reached from another root. Ignoring a Volume in Settings removes
none of its mounts from the skip set (D198). Beside `skip`, the walker takes an
`exclude` set built from `Settings::excluded_paths` (D196): a child whose path is
in it is neither counted nor queued, file or directory, with the same exact
lookup, but stays listed in its parent's evidence so the parent is classified
as without the exclusion (D203). The two sets stay apart because only `skip`, which holds
only mounts, becomes the Plan's mount points. Roots are not looked up in
`exclude`; a root at or under an excluded path (`is_excluded`) is dropped before
the walk instead.

**The walk** (`walker.rs`) is the benchmark's std walker, copied rather than
imported (D71): a LIFO queue, scoped worker threads (at most 8, never more than
the available cores) and one coordinator. Each directory is listed once and
every child `lstat`ed once; nothing is followed. An entry on another `st_dev` is
dropped before it is counted, queued or listed. Every entry counts
`st_blocks × 512`, directories included, and a directory's own bytes go to its
own owner, not its parent's. A non-directory with more than one link counts once
per `(dev, ino)` in the whole Scan, for the owner it is first seen under (D76).
The owner is `Unclaimed`, the `n`th claimed Item, or the `m`th unclaimed
directory directly inside `~/.cache`. A directory owned by an Item is only sized,
never classified.

**File candidates** (D254). While it lists an `Unclaimed` directory, the walk
also keeps the regular files the file post-passes may list, from the `lstat` it
already made: a single-link file on the Scan's device, not excluded, sized
`st_blocks × 512` with its mtime. One with a `vm_image::EXTENSIONS` extension
over `FileFloors::image` (1 GiB) is an image candidate, kept by path; any other
over `FileFloors::large` (512 MiB) is a large-file candidate. Only a candidate's
path is allocated. The large-file candidates are a top-`FileFloors::cap`
(`large_file::LIMIT`), largest first and ties by path, kept per directory and
merged on the coordinator, so their number never grows with the Volume. Files
inside a claimed Item or a `~/.cache` entry are never candidates.

**Unreadable directories** (D74). A directory that cannot be listed is still
offered to the registry with no entries. Claimed, it is an Item whose
`sizeComplete` is `false` and is not listed as denied. Unclaimed, it is a
`DeniedPath` (`permission-denied`, or `unreadable` for any other error), with its
owner and mode bits when an `lstat` still tells them. An unreadable directory
inside a claimed Item is never listed; it only clears that Item's
`sizeComplete`. A directory that vanished during the walk is ignored.

**After the walk.** The `~/.cache` remainder runs (D38). Then, with `claimed`
built, the walk feeds the file post-passes its candidates (D254):
`vm_image::images` first, over the image candidates, then
`large_file::largest` over both candidate lists, with every vm-image Item added
to `claimed`, so no file is two Items. A pass disabled in Settings has no
result, but a disabled `vm-image`'s images still stay out of `large-file`. Then each
`Signature::Probe` detector runs its argv through `adapters::process` with an
absolute program, no shell and a 10 s deadline. The engine hands what happened
(stdout, stderr on a non-zero exit, not installed, or another failure) and the
Items the walk claimed for that detector to its core `read`, with the Scan's
`HostContext` (D219), and the detector's findings are what `read` returns: Items,
readings, an `error` or a typed `denied`. The Scan still completes (D75, D103). A
Probe that `claims` a path runs only when the walk claimed it, so only on the
Volume holding it; otherwise its Category is empty, with no error
(`detectors::scan::probe_runs`, D105). A rescan follows the same rule. `docker`
and `pacman-cache` (D213) are the Probe detectors. Last,
`leteo_core::detectors::scan::report` assembles the `ScanReport`:
one `CategoryResult` per registry detector, keyed by its detector id and listed
even when empty, then `cache-remainder` (D72), then `vm-image` and
`large-file`, each listed even when empty (D254).

**Disabled detectors** (D197). Each directory goes through
`walk::visit_enabled(REGISTRY, &settings.disabled_detectors, …)`, which classifies
as if the disabled detectors were not in `REGISTRY`, so a lower-ranked one may win
and enabled ones may claim inside. The walk takes no `~/.cache` entry as a
remainder entry when `claimed_by_disabled` gives it to a disabled detector, nor any
when `cache-remainder` is off, so those bytes stay unclaimed. A disabled probe detector is not run, and `report` leaves
out every disabled id. A probe's Items at or under an excluded path are dropped, and
its readings too when the path it `claims` is excluded. Pre-selection, sorting, totals,
`denied` order and `unclaimedBytes` (D79) are decided there.

**The pin index** (`pins`) is complete by then: it is built during the walk. A
full Scan reads the `PIN_FILES` with the bounded reader (`Wanted::for_scan`).
`visit_dir` calls core's `pins_of` on every unclaimed directory the walk offers
whose pins core's `indexes_pins_at` keeps, on the worker that listed it, and
reports the pins with the directory's other result. The coordinator folds them
into one `PinIndex` under the directory's path. A claimed Item's own pin files
and those below it are not indexed, so the toolchain detectors' version
directories give none (D230). Neither are those below a `node_modules`,
`site-packages`, `dist-packages` or `.git` component, or under a home toolchain
install root, though the walk still descends into and measures those trees
(D123). A symlinked, unread or truncated pin file is an unknown pin (D116, D118).
`report` moves the index into `ScanReport::pins` unchanged. It covers only the
scanned Volume (D121). Before that, `report` runs `toolchains::flag_unpinned` once
over every detector's Items, with the index, the denied list, the home directory
and `ReportInput::toolchain_defaults` (D230). The engine
reads the defaults in `scan/toolchain_defaults.rs`, and a rescan applies the flag again
from the stored pins with `flag_rescanned` (D312).

**Progress and cancel.** Progress (`files`, `bytes`, `currentPath`, `elapsedMs`,
`usedBytes` and `found`) is sent from the coordinator after a directory is listed,
at most once per 100 ms (`ProgressThrottle`). `usedBytes` is the Volume's used space
as detected at the start; the webview shows `bytes` as *about* a share of it, held
below 100% until the walk ends, and the elapsed time, with no estimate of what is
left. The cancel flag is checked before each directory is taken,
after the walk, before and during each probe and before assembly. A cancelled
Scan returns `cancelled` with no partial report; the webview keeps the last
progress and early findings it was sent as an incomplete, display-only result
(`ScanRun` phase `cancelled`), which replaces no report, seeds no selection and is
never cached.

**Early findings** (the emergency fast path). Beside the walk, `run_scan` starts
`early_findings` on its own thread with at most two workers. It sizes each enabled
detector's `known_roots` (patterns expanded one level), every directory directly in
`~/.cache` for `cache-remainder`, then each probe, under the rescan's rules:
`walk_root_of` (under a walked root, on its device, no symlink on the way, outside
the skip set and excluded paths), `accept` (the Category still wins it), nested
locations dropped, then `size_whole`, the same `-xdev`, no-symlink walk a claimed
Item gets. Each Category is emitted whole as a `FoundSoFar` once measured, and the
coordinator attaches what arrived to the next throttled progress message, so the
walk pays one channel drain per emission. The pass stops when the walk ends or the
Scan is cancelled; what it had not sent is dropped. It never touches the report:
the Plan is still built only from a completed Scan.

**One Scan at a time.** `ScanSession`, managed by the Tauri `Builder`, holds one
busy slot that a Scan and a rescan share, with a fresh cancel flag per run. A
second run is refused with `a Scan is already running`, and the slot is freed
when the run ends, by error or panic too. The slot records what holds it: a
Scan or rescan, a Run or a snapshot listing. `cancel_scan` signals only a Scan or
rescan that holds it, and returns `false` while a Run or a listing does. A completed Scan's report and inputs are kept, in memory, for
rescans.

**Settings.** `start_scan` and `rescan_category` read the user's settings with
`settings_store::load` on the blocking thread, on every call, and hand them to
`run_scan` and `run_rescan`; the engine never builds `Settings::default()`. Settings
that cannot be read fail the Scan or rescan (D139). `run_scan` refuses a Volume in
`ignored_volumes` (`ScanError::VolumeIgnored`) before it detects Volumes, and
`run_rescan` refuses a disabled id (`ScanError::CategoryDisabled`), and an id the
held Scan has no row for (`ScanError::CategoryNotInScan`) before it walks. A rescan reads
excluded paths and disabled detectors from its own load, never from `LastScan`. A path added to the protected
list after a Scan is marked from the next Scan or rescan; the Run does not wait for
that, since its preflight reads the list itself (D138).

**The Scan cache** (D127). `start_scan` also hands a completed outcome to
`adapters/scan_cache.rs`, which writes it to `<app_cache_dir>/scans/<uuid>.json`
through `atomic_file::replace`: a synced temp file and a rename. A cancelled Scan
writes nothing, and a failed write is logged, never returned. `load_cached_scan`
reads that file back, on a blocking thread, for one Volume: its report as stored,
plus `staleAfterSecs` from the loaded settings' `scan_stale_after_secs()` and
`staleAfterDays`, which the webview re-applies to the report's pre-selection
(D199), so a corrupt settings file fails it too. A file that is missing, unreadable or of another
`SCAN_CACHE_SCHEMA_VERSION` or Volume is no cache, never an error. The schema is
version 4, since `Item` gained `toolchain` (D230); an older file is discarded, not
migrated, and the webview's `isScanItem` rejects an Item without `protected` or
`unavailable`. The engine
itself (`run_scan`) knows nothing of the cache. A cached load fills no
`ScanSession`, so `rescan_category` needs a full Scan in this app session first.

**Rescan** (D80). `rescan_category` needs a completed Scan in this app session.
It re-runs one Category without a full walk, starting from that Category's last
Item paths and its detector's `known_roots` (a `*` expanded one level), or every
directory directly inside `~/.cache` for `cache-remainder`. A root is kept only
if it is a directory under a walked root, on its device, outside the skip set,
not at or under an excluded path and outside every other Category's Items. Each is offered to the whole registry and
kept only if the named detector still wins it (for `cache-remainder`, only if no
detector claims it), then sized the way a claimed Item is. The result replaces that
`CategoryResult` in the kept report; `unclaimedBytes` is left as the Scan's walk
measured it (D82). A rescan reads no pin file (`Wanted::from_registry`), and
`pins` is kept as the Scan's walk built it; only a new full Scan rebuilds it
(D120). A rescan of `vm-image` or `large-file` fails with
`ScanError::UnknownCategory`: their files come from the whole walk, so there
are no roots to walk again, and a new Scan refreshes them (D255).

**What the tests cannot show.** `src-tauri/src/adapters/scan/tests.rs` runs the
real engine on fixtures under the temp directory. Behaviour on a real Volume
(btrfs `/.snapshots` not entered, `walk_mounts` on the real machine, cancel
latency on a large tree) and the walk's peak memory against D25's 300 MB ceiling
are checked by hand, not by `npm run checks`.

## Plans

A Plan turns the Items the user ticked, and the moves the user queued, into ordered
Steps. It is built in the core and is pure: nothing in `domain/plan.rs` runs, deletes
or checks the disk.

**The input is a `ScanResult`.** `domain/scan_result.rs` holds what one Scan found:
the Items in Scan order, the home directory and every mount point of every detected
Volume. An `ItemId` is an Item's position in that one `ScanResult`. Ids are not
stable across Scans (D58).

**The flow: `Plan::from_selection(scan, selected, moves)`.** `moves` is a list of
`MoveRequest { item, target_dir }`; every caller with no move passes `&[]`.

1. The Scan's context is checked before the selection is read: an unusable home
   or mount list is `InvalidScanContext`, whatever is selected. The selection is a
   set: order and repeats do not matter. An empty selection with no moves is
   `EmptySelection`; either may be empty alone. An id the Scan does not hold is
   `UnknownItem`.
2. Every selected Item is checked, in id order, and the first failure refuses the
   whole selection. The checks are below.
3. Items are grouped into Steps. Items merge when they share the key
   `(Category, CleanMethod::commands())`: same rail, same exact argvs. A
   `RemoveTree`, and a `ToolCommand` whose program is `rm`, `find` or `cargo`,
   never merges: each removes one tree, so it gets a Step of its own (D54). A Step
   that merges several Items must remove each of them: every covered Item's path
   lies under one of the trees its command removes, or the selection is
   `ItemOutsideStep`. `gio trash --empty` names no tree and is exempt (D68).
   `snapper-delete` Items key on `(Category, config)` instead: the Items of one
   config merge into one Step whose op holds the union of their ids, ascending
   and without repeats, and that Step's `display` is built from its own op, such
   as `/usr/bin/snapper --config root delete 412 413` (D248). Then no
   two user-level Steps may run the same command (`DuplicateCommand`) or remove
   equal or nested trees (`OverlappingRemoval`), since either would count the same
   bytes twice (D69).
4. Each move then becomes one `StepKind::Move` Step, in request order, after every
   selected Item has passed. A Move Step never merges and is never compared with
   the removal Steps for `DuplicateCommand` or `OverlappingRemoval`; the move
   refusals below cover it.
5. Steps are ordered: user-level Steps first, then gated ones. Inside each group
   they sort by Category (rail order), then expected bytes, largest first, then
   `display`, then their first Item id. That key is a total order, so the same
   selection always yields the same Plan. Steps are numbered from 1 in that order
   (D55).
6. The ordered Steps are fingerprinted (D57).

A Step's argv comes from `CleanMethod::commands()` and its `display` from
`CleanMethod::display()`, never rewritten after (D27). `StepKind` is
`UserCommand { argv }`, `Privileged { op }` or `Move { source, destination, argvs }`;
there is no kind that holds a shell string, and `needs_root` is true exactly for
`Privileged`, which makes the Step a Gate (D53).

**A Move Step** (D261–D264) copies one file to another Volume, verifies the copy, then
removes the source. It runs as the user and is not a Gate: `needs_root` is false
and the user approves it at the Review sheet (D262). `source` is the Item's path,
and `destination` is `target_dir` joined with the source's file name. `argvs` are
exactly four, in the order they run, built only by `move_argvs`:

1. `cp --no-dereference --no-target-directory --no-clobber --sparse=auto --preserve=timestamps -- <src> <dst>`
2. `sync --data -- <dst>`
3. `cmp --silent -- <src> <dst>`
4. `rm -- <src>`

The argvs are pinned. No `USER_PROGRAMS` row admits `cp`, `sync`, `cmp` or a bare
`rm --`, so no Item's `CleanMethod` can run one. Only a Move Step carries them, and
the `rm` has no `-r`, so it never removes a directory (D264). Its `display` is the
four argvs, each shell-quoted, joined by `\n`. `dry_run` joins them with ` && `.
Its `title` is the Item's label, and its `expected_bytes` are the Item's size.
`removed_operands` is the source alone: the destination is written, never removed.
Only `vm-image` and `large-file` Items may move (`MOVABLE_DETECTORS`, D261).

**Refusals.** `PlanError` names the Item and why:

- `InvalidScanContext`, checked before anything else and naming no Item: home is
  empty or relative, is `/` or holds `..`, the mount list is empty, or a mount
  point is relative. Each would silently switch off the `Home`, `HomeAncestor` or
  `MountRoot` refusal below, so the builder fails closed (D60).
- `NonUtf8ItemPath`: the path cannot be shown exactly.
- `Unavailable`: the Item's `unavailable` is set, such as the pacman cache on a
  host without `paccache`. Such an Item is also never pre-selected (D220).
- `InvalidOp`: a privileged op fails `PrivilegedOp::validate`.
- `EmptyArgv`, and `ShellString` for an argv that runs a shell (`sh`, `bash`, …), a
  command wrapper (`env`, `xargs`, `sudo`, `pkexec`, `watch`, `script`,
  `systemd-run`, `nsenter`, `unshare`, `flatpak-spawn`, `bwrap`, `setpriv`, `chrt`,
  `taskset`, …), an interpreter (`python`, `python3`, `perl`, `node`, `ruby`, `php`,
  `lua`, `awk`, `gawk`, `mawk`, `nawk`, `tclsh`), a `find` with `-exec`,
  `-execdir`, `-ok` or `-okdir`, a program name holding whitespace or shell
  characters, or an argument holding shell syntax (`$(`, `` ` ``, `${`, `&&`, `||`,
  `;`, `|`, `>`, `<`). A real path with such a name makes the selection unplannable
  (D56). This denylist runs on every argv, privileged ones included. For user-level
  argvs the closed `find` row already refuses the exec actions; the denylist keeps
  them as defence in depth (D66).
- `UnlistedProgram`, for user-level Items only: after the denylist, every argv must
  match a row of the closed allowlist `USER_PROGRAMS` in `domain/plan.rs`, which pins
  the whole argv shape, not a prefix (D64): exactly `rm -rf --one-file-system --`
  followed by one or more operands (D65), exactly `find <start>… -xdev -mindepth 1
  -delete` with one or more starting points, none starting with `-` or being `(`,
  `)`, `!` or `,` (D66), exactly
  `gio trash --empty`, `cargo clean` with `--manifest-path` and `--target-dir` only
  (each once, either order, `--manifest-path` required), and `uv cache clean` with
  exactly one `--cache-dir` (D67), and exactly
  `docker --host unix:///var/run/docker.sock` followed by `builder prune -f`,
  `image prune -f`, `image prune -a -f`, `container prune -f` or `volume prune -f`,
  with nothing after (D106, D107). The pinned `--host` keeps a prune off any daemon
  `DOCKER_HOST` or a context selects. The four `podman … prune` rows are exact too,
  `virsh --connect qemu:///session vol-delete` takes one absolute path, and the
  rustup, mise, asdf and pyenv uninstalls pass only as a `ToolCommandAt` whose
  directory `uninstalls_exactly` matches to the name (D311). The program is the bare name or
  `/usr/bin/<name>`; any other path fails. `/bin/<name>` is refused on purpose even
  though `/bin` links to `/usr/bin` on Arch, so a detector emits the bare name or
  `/usr/bin/<name>`. A detector that adds a tool command adds its row there.
  Privileged argvs are closed by the `PrivilegedOp` enum and `validate` instead
  (D59).
- `UnsafeRemovePath`, for user-level Items only: every operand of `rm` (every
  argument after its fixed `-rf --one-file-system --`), every starting point of `find`
  (every argument before its fixed `-xdev -mindepth 1 -delete`), every `--target-dir` of
  `cargo clean` and every `--cache-dir` of `uv` must be absolute, hold no `..`, be
  valid UTF-8, and not be `/`, home, an ancestor of home (`HomeAncestor`), a mount
  point (`MountRoot`) or an ancestor of one (`HoldsMountPoint`). Both flags are read as `--flag <v>` or `--flag=<v>`. A `rm` or `find` that
  names no path would act on the working directory (D56); its allowlist row already
  refuses it (D65, D66). A `cargo clean` with no `--target-dir`, or a trailing flag with
  no value, is refused here (`MissingOperand`). A flag whose value is another flag takes
  it as the value, so the argv usually fails its allowlist row (`UnlistedProgram`). A `uv` with no `--cache-dir` is off its
  allowlist row: uv would take the cache from config files and the environment (D67).
  cargo's build-dir has the same gap and no flag to close it, so the Run has to pin
  the working directory, environment and config files (OPEN_QUESTIONS §7).
  A `cargo` `--manifest-path` is not removed, so it only has to be absolute and hold
  no `..` (D61). A removed path that passes those checks must also be canonical — no
  trailing `/`, no `//`, no `.` component (`NotCanonical`) — because the checks
  compare a normalised `Path` but the raw string runs. The check is lexical, so a
  symlinked ancestor slips past it: if `/home` links to `/var/home`, `/var/home/ana`
  passes every check and is home. Resolving symlinks is the Run's preflight, and it
  is required, not optional (D62).
- `CrossesFilesystems`, for user-level Items only and after every path passes: a
  `find` without `-xdev` or `-mount`. No listed argv reaches it — the `rm` row pins
  `--one-file-system` (D65) and the `find` row pins `-xdev` (D66) — so the `find`
  check stays as defence in depth, should a row ever loosen.
  With `HoldsMountPoint` it carries the §2 rule that removals, like Scans, never
  cross filesystems: the operand may not hold a known mount, and the flag stops a
  mount made after the Scan (D63).
- `DuplicateCommand`, after grouping (step 3): two user-level Steps run the same
  commands — two Items that never merge, or equal argvs in different Categories,
  such as `gio trash --empty` on two rails. It names both lead Item ids, lower
  first (D54, D69).
- `OverlappingRemoval { outer, inner }`, after grouping (step 3) and after
  `ItemOutsideStep`: a tree one user-level Step removes equals or holds, component
  by component, a tree another removes — `RemoveTree ~/.cache` beside
  `uv cache clean --cache-dir ~/.cache/uv`, or a `/p/target` fallback beside the
  `cargo clean --target-dir /p/target` for the same project. Pairs are checked in
  lead-id order, first failure wins; for equal trees the lower id is `outer`. A
  command that names no tree, such as `gio trash --empty`, never overlaps, and gated
  Steps are not checked (D69).
- `ItemOutsideStep`, from grouping (step 3): a Step covering more than one Item
  whose command removes trees — the operands of `rm`, the starting points of `find`,
  the `--target-dir` of `cargo clean`, the `--cache-dir` of `uv` — claims an Item
  whose path lies under none of them. It names the Item and the Step's `display`.
  A Step covering one Item is not checked: the `~/.cache` remainder's Item is
  `~/.cache` itself while its `rm` names the children (D68).

Moves are checked after every selected Item, in request order (step 4), and the
first failure refuses the whole Plan. For each move, in this order:

- `MovedAndRemoved { id }`: the Item is also selected for removal. An Item is moved
  or removed, never both.
- `UnknownItem`, `NonUtf8ItemPath` and `Unavailable`, as for a selected Item.
- `MoveNotAllowed { id }`: the Item was not found by the `vm-image` or `large-file`
  detector.
- `UnsafeRemovePath`: the source fails the same remove-path refusals as an `rm`
  operand (`Relative`, `ParentComponent`, `Root`, `Home`, `HomeAncestor`,
  `MountRoot`, `HoldsMountPoint`, `NotCanonical`), since the last argv removes it.
- `UnsafeMoveTarget { id, reason }`: `target_dir` is not UTF-8 (`NonUtf8`), is
  relative (`Relative`), has a `..` (`ParentComponent`), is not canonical
  (`NotCanonical`), or holds shell syntax (`ShellSyntax`). `ShellSyntax` is used
  only for a move's target folder.
- `MoveOntoSource { id }`: the destination is the source or lies inside it.
- `ShellString`: any of the four argvs fails the shell rule.
- `DuplicateMoveDestination { destination }`: an earlier move already writes that
  destination.

These checks are lexical. The target folder's existence, type, device and space are
the Run's preflight (D265; see [Runs](#runs)).

**Fingerprint.** `domain/fingerprint.rs` hashes the ordered Steps with FNV-1a 64
over a versioned, length-prefixed encoding: for each Step its kind, its argvs, root,
Category, `display`, Item paths, expected bytes and dependencies. Titles and Item ids
are left out. It shows and serialises as 16 lower-case hex characters. It detects
drift; it is not a tamper seal (D57). The version tag is `leteo-plan-v2`
(`FINGERPRINT_VERSION` in `plan.rs`). `v2` added the Move kind, tagged `2`, which
hashes its source and destination before its four argvs. A reviewed approval of a
move is therefore bound to its exact commands and destination, and any Plan
reviewed under `v1` no longer matches.

**Dry run.** `Plan::dry_run()` renders one line per Step, `"{id}. {display}"`, with
`[gate] ` before the display of a gated Step. It renders only and checks nothing.

**The run engine never accepts a Plan from the webview.** `Plan` has no
`Deserialize`. The webview shows the Plan and sends back the selection, the queued
moves as `{ path, targetDir }` (`MovePath`) and the fingerprint the user reviewed. The run engine (`src-tauri/src/adapters/run/`, see
[Runs](#runs)) rebuilds the Plan with `from_selection` from the `ScanResult` the
reviewed Plan was built from, and runs it only if `Plan::check_fingerprint(reviewed)`
is `Ok`; otherwise it stops with `FingerprintMismatch`. A fresh Scan would not do:
the fingerprint hashes expected bytes, so any drift would refuse every Run. Drift in
bytes since that Scan is checked by preflight, not by the fingerprint.

Preflight **must** resolve every removed operand — each `rm` operand, `find`
starting point, `cargo clean` `--target-dir` and `uv` `--cache-dir`, following
symlinks in the operand and in its ancestors — and re-run the remove-path refusals
(`Root`, `Home`, `HomeAncestor`, `MountRoot`, `HoldsMountPoint`) on the resolved
path, against a resolved home too. Any hit refuses the whole Run before a Step
starts. The Plan's checks are lexical (D62), so without this a symlinked ancestor
of home lets `rm -rf --one-file-system` delete home. [Runs](#runs) describes how the
preflight does it. A Gate's paths get none of these refusals: its op names no path,
and the helper re-checks its operands as root (D178). They are resolved on the
user's side only to compare them with the user's protected paths (D180).

## Runs

A Run executes one reviewed Plan, Step by Step, as the user. It is the first code
path in Leteo that deletes files, and it was written under the AGENTS.md §6 deletion
Gate with the user's explicit approval. A gated Step runs as root only through
`pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper`, once the user
authenticates its Gate; that
root path was written under the same §6 Gate, with its own approval (D172). The
engine is the I/O adapter `src-tauri/src/adapters/run/`; its pure rules and types
are in `leteo-core`'s `domain/run.rs` and `domain/gate.rs`, and the five commands
in `src-tauri/src/commands/run.rs` only parse, call it and map errors.

**The input is a selection, the queued moves and a reviewed fingerprint** (D129).
The webview sends the selected Items' selection keys, as its selection store holds them
(D97, D284): an Item's path, or `path\0detector\0label` when another Item of the report
has the same path. The queued moves as `{ path, targetDir }`, and the 16-hex fingerprint of the Plan it
showed. The engine takes one snapshot of the stored Scan
(`ScanSession::last_scan()`), turns it into a `ScanResult` (`LastScan::scan_result`:
home, every walked root, skipped path and mount of the scanned Volume as mount
points, the Items in report order) and maps each key to the one Item that has it
(`ScanResult::ids_of`). Each move's `path` is mapped the same way, into a
`MoveRequest` with its `targetDir`. A key no Item has, or that two Items share,
refuses the request. `Plan::from_selection` then rebuilds the Plan, and
`check_fingerprint` refuses it unless it is the one reviewed. A move rebuilt with
another target folder has another destination and argvs, so its fingerprint
differs and nothing runs. A rescan that replaced a Category since
the review changes the Plan, so its fingerprint catches it.

- `build_plan(selection, moves)` returns that Plan, for review. Nothing runs.
- `preflight(selection, moves, reviewedFingerprint)` returns every Step's preflight,
  in Plan order. A dry run: it reads the disk and `/proc`, and runs `df` on a Move's
  target folder, and nothing else.
- `start_run(selection, moves, reviewedFingerprint, approveGates, onEvent)` runs the
  Plan and returns a `RunReport`, streaming `RunEvent`s over a `Channel`. With
  `approveGates` the user approved every gated Step on the review sheet, and each
  launches without waiting on `answer_gate` until a polkit dialog is dismissed or
  denied (D285).
- `stop_run()` asks the running Run to stop; `false` when no Run is running.
- `answer_gate(step, decision)` answers the Gate the Run is waiting on with `skip`
  or `authenticate`; `true` only when the answer was accepted (see
  the Gate flow below, D176).
- `list_runs()`, in `src-tauri/src/commands/history.rs`, returns the recorded Runs,
  newest first (see the history below). Read-only.
- `list_privileged_actions()`, in the same file, takes no arguments and returns
  the helper's audit log entries, newest first (see the audit log below).
  Read-only.
- `move_targets(path)`, in `src-tauri/src/commands/volumes.rs`, lists the Volumes
  the Item at `path` in the stored Scan could be moved to, each with its fit (see
  the Move preflight below). Nothing is moved.
- `list_snapshots(volumeId)`, in `src-tauri/src/commands/snapshots.rs`, launches
  the helper's read-only query ops and puts snapper's snapshots into the stored
  Scan of the Volume shown, or a stand-in for it (see
  [Listing snapshots](#listing-snapshots-the-query-gate)). Nothing is deleted.

**The user's protected paths are read fresh** (D138). `preflight` and `start_run`
load `settings.json` with `settings_store::load` on every call, on the blocking
thread, and pass `Settings::protected_paths` to `preflight_selection` and `start`,
which put it on the `PreflightContext`. Enforcement never reads
`ScanItem.protected` or the cached Scan, so an entry added after the Scan still
refuses its Items. Settings that cannot be read refuse the request before any Step
starts (D139).

**Whole-Run refusal, then a check per Step** (D132). Before any Step starts, every
Step is preflighted. If any result is `protected`, the whole Run is refused with
`RunError::Protected`, no Step starts and no event is sent. Each user-level Step is
preflighted again immediately before it would start, so a path that changed between
the two passes is caught (TOCTOU). At that second pass, anything but `ok` keeps the
Step from starting. A Gate is `protected` only by one of the user's protected paths,
which refuses the Run like any other (D180). It has no second pass: the protected
paths are fixed for the Run, and it waits for the user instead (D178).

**The preflight** (`preflight.rs`). A gated Step's paths are checked against the
user's protected paths only (D180). Each Item path, then each removed operand, as
named and, when `canonicalize` resolves it, as resolved, is compared with each entry
as stored and as resolved now: a path that equals, lies under or holds one is
`protected` with `Protected::User`, naming the entry as stored, and `resolved` is
the path as named when it cannot be resolved. None of the checks listed below
applies to a Gate, and neither does the live mount table: `unsafe_remove_path`, the
floor list and the device checks guard a removal made as the user and would refuse
system paths, and a Gate's helper acts on its paths as root and re-checks them there
(D178). A Gate no entry refuses is `gate-asks-polkit` when the helper probe finds
the helper installed and `gate-needs-package` when not (D175). The probe,
`helper_installed()` in `gate.rs`, is asked only for such a Gate. Any one of four
signals makes it false (D183): the `APPIMAGE` variable is set, whatever its value,
or `/usr/bin/pkexec`, `/usr/lib/leteo/leteo-helper` or
`/usr/share/polkit-1/actions/com.stvcloud.leteo.helper.policy` is not a regular
file owned by root, read without following a symlink. It reads `APPIMAGE` once and
passes it to `helper_installed_in`, so tests inject it. Older Runs in the
history may still hold `gate-not-available-yet`, which nothing produces any more
(D172). Otherwise each Item path, then each removed operand
(`Step::removed_operands`: the `rm` operands, `find` starting points, `--target-dir`,
`--cache-dir` or `RemoveTree` path), is checked in turn, and the first result that
is not `ok` is the Step's:

- `missing`: `lstat` finds nothing.
- `symlink`: `lstat` finds a symlink. It is never followed.
- `unreadable`: `lstat` or `canonicalize` fails otherwise.
- `protected`: the pure `protected_reason` refuses the path as named or as resolved
  by `canonicalize`, against home as named and as resolved. It re-runs the Plan's
  `Root`, `Home`, `HomeAncestor`, `MountRoot` and `HoldsMountPoint` refusals
  (`unsafe_remove_path`, shared with the Plan), then the floor list: a path that
  equals, lies under or holds `~/.ssh`, `~/.gnupg` or `~/.local/share/keyrings`
  (`FLOOR_DIRS`), then the user's protected paths: a path that equals, lies under
  or holds an entry is `Protected::User`, naming the entry as stored (D137). Each
  entry is checked as stored and as `canonicalize` resolves it now, so an entry
  typed through a symlinked ancestor still catches the resolved Item; an entry that
  cannot be resolved is checked as stored alone. Every form of the path is checked
  for `Unsafe` and `Floor` before any user entry, so those stay the reason when
  both apply. The resolved path only detects a protected target; the Step
  still acts on the path as named.
- `device-unknown` or `device-changed`, for an Item path only: its `st_dev` now is
  compared with the one recorded for it when the Scan was stored (`LastScan.item_devs`,
  read again for a rescanned Category). No recorded device fails closed (D130).

Once every path passes, `/proc` is read: a process other than Leteo whose
working directory is inside an Item path or one of the Step's project roots
(`Step::project_roots`: an Item's owner group, the directory of a `cargo`
`--manifest-path`) holds the Step as `in-use`, with its PID, `comm` and cwd. A
process Leteo may not inspect is passed over, and a cwd that was already removed
is not counted.

**A Move Step's preflight** (D265–D267). A Move's source is both its Item path and
its one removed operand, so it meets every check above first. `RunStep.moving` holds
its `RunMove { source, destination, argvs }`. Once the source's checks pass,
`preflight_move` checks the source and the target folder, the destination's parent.
Nothing but the folder's ancestors is followed, and nothing is created. The first
result that is not `ok` is the Step's:

- `not-a-file`: `lstat` finds the source is not a regular file.
- `destination-exists`: `lstat` finds anything at the destination. It is never
  overwritten.
- `destination-parent-missing`: the folder, or one of its ancestors, is not there.
  Leteo never runs `mkdir` (D265).
- `symlink`, naming the folder: the folder is a symlink.
- `destination-not-directory`: the folder is not a directory.
- `protected`, naming the folder: the folder, as named or as resolved, is or lies
  under a floor directory (`FLOOR_DIRS`) or one of the user's protected paths. Unlike
  a removal, a folder that only holds a protected path is not refused. This result
  refuses the whole Run like any other `protected`.
- `destination-same-device`: the source and the folder are on one filesystem, so the
  move would free nothing. They are when they share an `st_dev`, or when the live
  mounts that hold the source's resolved parent and the resolved folder have the
  same `major:minor`, the third field of `/proc/self/mountinfo`. Each btrfs
  subvolume has its own `st_dev`, but every subvolume and bind mount of one
  filesystem shares that device, so a folder under `/srv` (`@`) is refused for a
  source under `/home` (`@home`) (D271). When the `st_dev`s differ and either mount
  cannot be found, the result is the `unreadable` of `/proc/self/mountinfo`.
  `PreflightContext.same_device` is the seam tests replace.
- `unreadable`: any other `lstat` or `canonicalize` failure.

The live checks come after the cwd `in-use` check, in `preflight_live`, which both
the per-Step pass and the `preflight` dry run use. The whole-Run pass skips them, so
it neither reads `/proc` nor runs `df`:

- `open-by`, with the PID and `comm`: a process other than Leteo has the source open.
  `ProcCwds::holding` reads each listed process's `/proc/<pid>/fd` entries and
  compares each link with the source as `canonicalize` resolves it now. A running VM
  holds its disk image this way, not as a working directory. A process whose `fd`
  cannot be read, such as one owned by another user, is passed over.
- `destination-pseudo-fs`, with the filesystem type: the folder, as resolved, is on a
  pseudo filesystem that `is_pseudo_fs` names, such as `tmpfs`, `ramfs` or any
  `fuse.*`. These are the filesystems the picker leaves out. A typed folder is held to
  the same rule here, whatever its space or device (D270).
- `destination-too-large`, with `needed` and the filesystem type: the target is
  `vfat` and the source is over 4 GiB − 1, whatever the free space.
- `no-space`, with `needed` and `avail`: `needed + MOVE_HEADROOM_BYTES` (64 MiB) is
  more than `avail` (D266). `needed` is the source's current `st_len` from a fresh
  `lstat`, its apparent length, so a sparse file that grows on the target is
  covered. The filesystem type comes from the live mount table at the folder as
  resolved. `avail` is one fresh `df -B1 --output=avail` of the folder
  (`PreflightContext.target_avail`, the seam tests replace).

These checks fail closed. A source or folder that cannot be read, a folder that no
mount in the live table holds, or a `df` that returns no figure is `unreadable`,
never a fit.

`move_targets` applies the same fit rule ahead of time, with the Item's scanned size
as `needed` and the `findmnt`/`lsblk` free space it reads on every call. The pure
`leteo_core::domain::move_targets` leaves out the scanned Volume, any Volume with no
mount or whose mounts are all `ro`, and pseudo-filesystems. It returns the rest in Volume order,
each as `fits { leftAfterBytes }`, `short { shortBytes }` or `too-large-for-fs`. The
Run never trusts those figures: preflight reads them again (D266).

**Executing a Step** (`exec.rs`). Steps run in Plan order. Before each one:

- once a stop was requested, it is `not-run` (`stopped`);
- a Step it depends on that did not end `done` makes it `not-run` (`depends-on`,
  naming the Step that started the chain; the pure `blocking_dependency`);
- a gated Step waits for the user's decision instead of a preflight (see
  the Gate flow below);
- its preflight is `in-use` → the Step is `in-use`; any other result but `ok` →
  `skipped`, carrying the preflight result.

Otherwise the Step's argv is spawned exactly as the user was shown it, program
first; a `user-commands` Step's argvs, such as `chmod -R u+w` then `rm` (D280),
are spawned so one after another, each only once the one before ended `done`, and
the Step ends as the first that did not. Each runs with no shell and no
rewriting: `Command::new(argv[0]).args(&argv[1..])`, in its own process group (`process_group(0)`), with `/` as its working directory, stdin
closed, `PATH=/usr/bin`, so a bare `rm` or `cargo` finds the system's program and
nothing earlier on the user's `PATH`, and `BUN_INSTALL_CACHE_DIR`,
`CARGO_BUILD_BUILD_DIR`, `UV_CACHE_DIR` and `UV_CONFIG_FILE` removed from its
environment (D133, OPEN_QUESTIONS §7). Each pipe
is drained on its own thread, line by line as lossy UTF-8, holding at most 4 KiB of
a line: the rest of a longer one is read past, and the line is cut on a char
boundary. A Step's first 1000 lines are each sent as `RunEvent::Line` tagged with
the Step and its stream; later ones are only counted, and however the program ends
their number is sent as one `RunEvent::LinesOmitted` before the Step's
`StepFinished`. The child is polled every 25 ms. Exit 0 is `done`; anything else is
`failed`, with its exit code or signal and its last 20 stderr lines, sent or not,
each cut to 4 KiB. A program that cannot start is `failed`
with no code. A Step that fails, or does not start, never stops the Steps after it,
except those that depend on it.

**Executing a Move Step** (`run_move`, D264, D268). A Step whose `moving` is set has an
empty `argv`. Its four argvs run in order, as one Step, each spawned the way any
Step's argv is: same working directory, `PATH`, stdin, process group and line limits.
It sends one `StepStarted`, and all four commands share one Step's 1000-line budget.
The next command runs only once the one before it exits 0:

- All four exit 0 → `done`. Its deleted bytes are its expected bytes.
- The first that exits non-zero, is ended by a signal, or cannot start ends the Step
  `move-failed`. The outcome carries its `stage` (`copy`, `sync`, `verify` or
  `remove`), its exit code or signal, its own last 20 stderr lines and the
  `destination`. Nothing after it runs, so the `rm` runs only once `cp`, `sync` and
  `cmp` have all exited 0 (D261).
- A Step that does not hold exactly four argvs runs none of them and fails at `copy`
  with no exit code.
- Exit codes alone do not make `rm` safe: a destination that became a symlink to the
  source after preflight lets `cp --no-clobber` skip it and `cmp` compare the source
  with itself, both exiting 0 (D268). So `run_move` takes the `PreflightContext` and
  `lstat`s, never following a symlink:
  - **the source, before `cp`**, keeping its device and inode. It must be a regular
    file, or nothing runs;
  - **the destination, once `cp` exits 0**. It must be a regular file whose device
    and inode differ from the source's, and not on the source's filesystem by the
    context's `same_device` against the live mount table, read again for the Move.
    Its device and inode are kept;
  - **both, once `cmp` exits 0**. The destination must still be that regular file
    and the source the one read before `cp`.

  A check that fails ends the Step `move-failed` at `copy` or `verify`, with no exit
  code and one line naming the destination and why, and `rm` never runs. The Step's
  safety does not depend on `--no-clobber`'s exit status when it skips a file. A
  swap between the last check and `rm` stays open (OPEN_QUESTIONS §18).

The source is kept in every case but `done`. The destination, which may hold a
partial or unverified copy, is reported and never deleted. The Run screen shows its
path for the user to inspect or remove (D267). A failed Move never stops the Steps
after it, like any failed Step.

**A Gate** (`exec.rs`, `gate.rs`). A gated Step whose dependencies all ended
`done`, with no Stop pending, runs through `run_gated` (D172):

1. **Probe and wait.** The engine asks `helper_installed()` again. When it is
   false the Gate ends `gate-skipped` (`helper-missing`) at once: no wait opens,
   no `GateWaiting` is sent, nothing is launched, and the Run goes on to the next
   Step unattended (D175, D177, D187). Otherwise it opens the Run's
   `GateWait` on the Step, beside its stop handle, and sends
   `RunEvent::GateWaiting` with the Step, the `launch`
   `["/usr/bin/pkexec", "--disable-internal-agent", "/usr/lib/leteo/leteo-helper"]`
   from core's `gate_launch()`, the op's `commands`, so the Gate card shows
   exactly what root will run (D184), and `timeoutSecs`, the wait's limit. A Gate whose `RunStep` holds
   no op is `failed` before it waits.
2. **The answer.** `GateWait::await_answer` polls the Stop flag, then the wait,
   every 25 ms. The
   webview answers with `answer_gate(step, decision)`, which carries only a Step id
   and `skip` or `authenticate`, never an argv, a path or an op.
   `RunSession::answer_gate` accepts it, returning `true`, only when a Run is
   running, no Stop is pending for it, it waits on exactly that Step, no answer
   was accepted for that wait yet (D181). Anything else is `false`, never an error.
   Silence never runs anything, but it does not hold the Run forever: after
   `GATE_WAIT_TIMEOUT` (10 minutes, on the monotonic clock) with no answer the
   Gate ends `gate-skipped` (`timed-out`) with nothing launched, and the Run goes
   on to the next Step. The timeout closes the wait under its lock, so an answer
   accepted before it still counts. A Stop while the Gate waits ends it at once as
   `gate-skipped` (`stopped`), and the Steps after it `not-run` (`stopped`). The
   wait is closed however it ends, so a late answer reaches nothing.
3. **Skip** launches nothing: the Step is `gate-skipped` with reason `by-you`
   (D177).
4. **Authenticate** spawns `gate_command()`: the core constant `PKEXEC` with the
   arguments `PKEXEC_ARGS`, `--disable-internal-agent` then `HELPER`, nothing
   else, the same argv as `launch` (D184). Without its internal agent `pkexec`
   never asks for a password on a terminal, and with no polkit agent running it
   exits 127 at once. A Stop that lands after the wait took Authenticate but
   before the spawn is seen there, and the Gate ends `gate-skipped` (`stopped`)
   without launching. The launch runs with no shell, in its own process group,
   in `/`, with `PATH=/usr/bin` and the rest of the environment kept, since
   `pkexec` needs the session's to reach the polkit agent. `run_gate` in `gate.rs`
   sends `StepStarted`, writes `serde_json::to_string` of the Plan's own
   `PrivilegedOp`, taken from `RunStep::op`, to its stdin and closes it; a broken
   pipe is left to the exit status. Its output goes through the same `line` and
   `lines-omitted` path and limits as any Step's. The op comes from the Plan the
   Run rebuilt and checked by fingerprint, never from the webview (D129, D172).
5. **The outcome** is the pure `gate_outcome(exit_code, signal, stderr_tail)` in
   `domain/gate.rs` (D173): 0 is `done`; 126 is `gate-skipped`
   (`polkit-dismissed`); 127 is `gate-skipped` (`polkit-denied`), which also
   covers polkit being unable to ask, as with no authentication agent, since the
   launch disables `pkexec`'s internal agent (pkexec(1), RETURN VALUE; D184); 1–9, any
   other code, a signal or no status is `failed` with its stderr tail. A launch
   that cannot be spawned, or whose status cannot be read, is `failed` with no
   code and the error as the tail's last line. A `done` Gate's deleted bytes are
   its expected bytes (D135). For a Gate that figure is the scanned size of its
   Items, an estimate: an op such as `paccache -r -k 2` or
   `journalctl --vacuum-size=…` removes only part of what the Item measures, and
   the Reconciliation's measured freed figure corrects it. The pacman cache Item
   counts only the first paccache pass (D217).

**Outcomes.** These are DESIGN's Run states: `done`, `failed`, `skipped` (a path
changed, vanished or turned protected since the whole-Run pass), `in-use` (held, not
failed), `gate-skipped` (a Gate that did not run as root, with its reason, drawn
slate and never counted as ran, D177), `not-run` (with its reason) and `stopped`. A
Move Step can also end `move-failed` or `move-stopped`, each with its stage and
destination (D267). They are drawn as `failed` and `stopped`. An in-use Step is not retried in
place: a retry is a new Plan over that Step's Items (D136).

**Stop** (D131). `stop_run` sets the Run's stop flag and returns at once. The Run's
own poll loop sends SIGTERM to the running Step's process group, as the argv
`/usr/bin/kill -s TERM -- -<pgid>`, so a `cargo` and the `rustc` it started both
get it. A group still running 5 s later gets `/usr/bin/kill -s KILL` and the
program `Child::kill`. Signals go to the group only while the `Child` is unreaped,
so its pid, the group's id, cannot have been reused. A program still running 1 s
after SIGKILL, stuck in the kernel, is left unreaped, never waited on. The running
Step is `stopped` however it exits, and every Step after it is `not-run`
(`stopped`). That includes a Step that exits 0 just after SIGTERM, even one that had
finished its work: it is reported `stopped` with 0 deleted bytes, so for it the
Reconciliation must rely on the Volume's available bytes before and after the Run,
not on the deleted bytes.

A Stop during a Move Step ends it `move-stopped`. If a command is running, it is
stopped as any Step's argv is, and the stage is that command's. If the Stop lands
between two commands, the stage is the one that would have started next, and it does
not start. Every Step after it is `not-run` (`stopped`). Each of a Move's four
commands is spawned in its own process group, so a Stop signals the group of the
stage that is running. A Stop during the `rm` may land after the source was already
removed. Leteo then `lstat`s the source: if nothing is there, the copy was already
checked and verified, so the Move is complete and the Step ends `done`, counting its
expected bytes as deleted and moved. If the source is still there, or the `lstat`
fails any other way, the Step is `move-stopped` at `remove` with 0 deleted and 0 moved
bytes, and the Run says the source may already be removed rather than that it is
kept (D269).

A Stop during a Gate (D174) depends on whether it was launched. While the Run waits
on the user, a Stop ends the Gate `not-run` (`stopped`), launches nothing, and every
Step after it is `not-run` (`stopped`); an answer that comes after the Stop is
refused by `answer_gate` (D181), and one accepted just before it, in the same poll,
still gives `stopped`, since the Stop is checked first. Once Authenticate has
launched `pkexec`, a Stop never signals it: after `pkexec` switches to root a signal
from the user's side fails, and the Run would report "stopped" for a helper still
running. The Run waits for the launch to exit, records its real outcome by
`gate_outcome`, and marks every later Step `not-run` (`stopped`). Until it is reaped
the Run keeps its busy slots, so no Scan or other Run starts. `answer_gate` never
stops a Run.

**One Run, and no Scan beside it.** `RunSession`, managed by the Tauri `Builder`,
holds one busy slot with a fresh stop handle per Run; a second Run is refused with
`a Run is already running`. A Run also holds `ScanSession`'s busy slot for its whole
length, so a Scan or rescan cannot start while it runs, and a Run cannot start while
a Scan runs. It never reads that slot's cancel flag: `cancel_scan` cannot stop a Run
and `stop_run` cannot cancel a Scan. `start_run` takes both slots before it moves
the Run to `spawn_blocking`, and both are freed when the Run returns, by error or
panic too.

**The report.** `RunReport` holds one `StepResult` per Step, in Plan order: its
outcome and its deleted bytes. A Step's deleted bytes are its `expected_bytes`, the
scanned size of its Items, when it ends `done`, and `0` otherwise, `stopped`
included (D135). It also holds the Run's Reconciliation (D20, D146, D147). Before
the first Step and again after the last, Stop included, the Run reads the available
and used bytes with `df -B1 --output=avail,used` (`src-tauri/src/adapters/df.rs`) on each mount
point of the scanned Volume that the Plan's Steps touch, Gates included, since a
`done` Gate frees space too (D172): the deepest mount owning each of their Items and
removed operands, compared component by component. When they touch none, the
Volume's first mount is read instead (D138). A Volume is one filesystem, so every mount point reports the
same space: the readings are never summed, and the Reconciliation reports the first
before reading and the first after reading that exist, whatever their mount point
(D138). A Move Step's targets are its source only. Its destination is never read,
so the Reconciliation measures only the source Volume, which a `done` Move frees
like any removal (D267). It carries `deletedBytes`, the sum of the Steps' deleted
bytes, a `done` Move's included; `movedBytes`, the expected bytes of the Move Steps
that ended `done` (`moved_bytes`), already counted in `deletedBytes` and outside the
arithmetic, and `0` in records written before Moves; `gainedBytes`, used before
minus used after of those two readings, negative when something else wrote more
than the Run freed (used, unlike avail, is never clamped by ext4's reserved blocks);
`notYetReturnedBytes`, deleted minus gained, clamped between 0 and deleted;
`otherWritesBytes`, minus gained when gained is negative, else 0; the two readings'
avail and used; and `measuredAt`, in Unix seconds, read once just after the last
reading. A reading that fails is `null` and never fails the Run, and so is one
whose mount point's `st_dev` is no longer one the Scan recorded for an Item, so an
unmounted mount point never measures the filesystem beneath it (D138). Gained and
not-yet-returned are `null` only when one side has no reading at all. A refused Run
takes no reading.
The space actually freed can be smaller than the space deleted, because btrfs
snapshots can pin deleted data and btrfs frees space after a commit. So a Run on
btrfs that deleted something, with both a before and an after reading, waits for the
space to settle before it publishes (D275). The shell's settle loop, in
`adapters/run/`, re-reads `df` on the same mount points every 5 s on a monotonic
clock and sends a `settling` event with the interim figures at the start and after
each re-read that does not end the wait. Core's pure `settled` ends the wait when two
readings, both taken at least one commit interval in, agree exactly, or at the
deadline: the largest `commit=` across the read mount points (30 s when absent) plus
10 s, where one reading is always taken. A failed re-read never replaces the last
good one. A Stop ends the wait within about a second with the last good reading,
and only then, or when a Stop was requested before the wait, is the Run flagged
`mayStillBeSettling`. The Run holds its busy slots throughout, and the history
records only the final figures. Deleted
is the Scan's `st_blocks` size, which btrfs reports uncompressed, so a Run on btrfs
whose read mount points carry `compress` or `compress-force` is also flagged
`mayBeCompressed`: the gap may be compression rather than space still to come
(D219). Neither flag changes the arithmetic. The
arithmetic is pure, in `leteo-core`'s `domain/reconciliation.rs`; the shell runs
`df` and the clock and passes their results in.
When the final figures leave space not yet returned, the shell reads `/proc` once,
after settling (`adapters/run/open_files.rs`): each `fd` link ending ` (deleted)`,
stat'ed through the link, as the user, within 2 s. A process whose `fd` cannot be
read is counted, never guessed at; a kernel thread is not counted. Core's
`held_open` keeps the files the Run's done Steps deleted, each file once by device
and inode, and `attribute_gap` (`domain/gap.rs`) fills `gapCauses`: settling,
held-open files (the only cause with a measured size), snapshots on a btrfs Volume
with snapper configured, compression, other writers, and the unexplained rest.
Interim `settling` events carry none.

**The history** (D148–D153). Every finished Run, a stopped one included, appends
exactly one JSON line to `<app_data_dir>/history/runs.jsonl`
(`$XDG_DATA_HOME/com.stvcloud.leteo/history/runs.jsonl`). A refused Run, one that
returned an error before any Step, writes nothing and still reads no clock. The
line is the pure `leteo_core::domain::RunRecord`, built by `RunRecord::new`: schema
version 1, an id `{startedAt}-{pid}-{n}`, `startedAt` (the clock read just after
the whole-Run check, before the first `df` reading), `endedAt` (the
Reconciliation's `measuredAt`), the Volume as it was (UUID, filesystem type, first
mount target and every mount with its btrfs subvolume, `mounts`), the reviewed
Plan's fingerprint, every Plan Step in Plan order with its title, exact `display`,
expected bytes, whether it is a Gate, for a Move Step its `destination` (`null` for
any other Step; older records lack the key and read as `null`) and its
`deletedPaths` (its Item paths when it ended `done`, else empty), the report's Step
results and Reconciliation unchanged, and `snapperConfigured` from the Scan the Run
was planned from. `mounts`, `deletedPaths` and `snapperConfigured` are what
History's pin check needs; records written before them lack the keys, read as
`null` under the same schema version, and offer no check. It is camelCase JSON, the same
shape the IPC sends. A non-UTF-8 path in a Step result is written with U+FFFD in
place of each invalid sequence (D155); it is for display only and never read back
as a path.

- **Written.** `start_reading` builds the record after the last reading and hands
  it to `run_history::append` while the Run still holds its busy slots, so no
  other Run's line comes between it and its report. `append` creates `history/`
  with mode 0700 and refuses it if it is not a directory, refuses a history path
  that is anything but a regular file, a symlink included, and writes nothing
  then. It opens the file with `O_APPEND`, creating it with mode 0600, and writes
  the line with one `write_all`, then `sync_all`. When the file's last byte is not
  `\n`, a torn line from an earlier crash, the record is written after a `\n` of
  its own. A failed write or sync cuts the file back to its old length, best
  effort. The file is never replaced: `atomic_file::replace` would rewrite every
  line to add one.
- **Never in the Run's way.** `start_run` resolves `app_data_dir()` before the
  Run. If it cannot, it logs one line and the Run goes on unrecorded, never
  refused. An append that fails is logged as one line,
  `[leteo] run history not written: <error>`, and the Run still returns its
  report.
- **Read.** `list_runs` resolves `app_data_dir()` and calls `run_history::list` on
  a blocking thread. A missing file is an empty list, and nothing is created. The
  file is read line by line. A blank line is passed over. A line that is not
  UTF-8 or JSON, is torn, lacks a field or has a `schemaVersion` other than 1 is
  skipped, never an error. Any skipped line is counted and logged once as
  `[leteo] run history <path>: <n> unreadable line(s) skipped`. No log line holds a
  line's content: paths, commands and stderr stay in the file. The records come
  back newest appended first, then stable-sorted by `startedAt`, newest first. An
  unresolved data dir or a file that cannot be opened or read is the command's
  error.
- **Display only.** A `RunRecord`, or any type read back from the file, is never
  fed into a Plan, a preflight or a Run. History's pin check reads a record only
  to judge which freshly listed snapshots may pin its space; what it prunes is
  those listed snapshots, through `build_plan`.

**The audit log, read back** (D207–D210). History also lists the helper's
privileged actions. `list_privileged_actions` takes **no arguments**: it passes
`leteo-core`'s fixed `AUDIT_LOG` and `AUDIT_LOG_ROTATED` to `audit_log::list` on a
blocking thread, so the webview can never name a file to read. The files are
root-owned and mode 0644 (see [The root helper](#the-root-helper)), so this needs
no privilege and no capability.

- **Read.** `.1` first, then the current file, line by line. A missing file is
  empty and nothing is created. A blank line is passed over; a line that is not
  JSON, is torn, lacks one of the ten keys, has a wrong type or an unknown
  `result` is skipped, counted and logged once as
  `[leteo] audit log <path>: <n> unreadable line(s) skipped`, never with its
  content. Unknown extra keys are ignored. `args` becomes compact JSON text, or
  the helper's truncated string verbatim. The entries come back newest first by
  `timestamp`, the later-read line first on a tie. A rotation between the two
  reads can drop lines from one view but never repeats one (D209). A file that
  exists but cannot be opened or read is the command's error.
- **Linked in the webview.** `runOf` in `src/lib/audit.ts` links an entry to the
  Run whose `startedAt`–`endedAt` window holds its `timestamp`, the shortest
  window first (D207). Nothing is written back, and an `AuditEntry` is never fed
  into a Plan, a preflight or a Run.

**What the tests cannot show.** `src-tauri/src/adapters/run/tests.rs` runs real
programs (`/usr/bin/sleep`, `/usr/bin/false`, `/usr/bin/rm`, `/usr/bin/pwd`,
`/usr/bin/find`) on fixtures under the temp directory, with a test home and mount
list. A Step's working directory, `PATH` and removed variables are asserted on the
`Command` it is built as (`step_command`), never by changing the test process's
environment. A stop is shown to kill a child the Step's program waits on, found by a
unique argument in `/proc/<pid>/cmdline`. SIGKILL after the 5 s grace is tested
with a shortened grace. A Run on a real Volume, the in-use check against
processes in other mount namespaces (flatpak, containers), and a `cargo` or `uv`
config file that moves the removed tree (OPEN_QUESTIONS §7) are checked by hand, not
by `npm run checks`.

A Move Step's tests run the real `cp`, `sync`, `cmp` and `rm` on a temp-dir fixture.
The fixture's source and target folder are on one device, so `same_device` and
`target_avail` are replaced with seams. The btrfs subvolume rule is tested by
calling the production `same_device` with another filesystem's `lstat` for the
folder and an injected mount table. A failed verify is shown by swapping the
`sync` argv for a `truncate` of the copy. The `open-by` check is shown with the test
process holding the source open, its own PID allowed in, and with a fake `/proc`.
These are checked by hand, not by `npm run checks`: a move to a real second Volume,
`--preserve=timestamps` on an exFAT or vfat target, `cp --no-clobber` on CI's older
coreutils, and a running VM holding its image (OPEN_QUESTIONS §18).

A Gate's tests never run `pkexec` or the helper. `launch` is a seam: they run a fake
launcher, the test binary itself, which records the stdin it read to EOF, its
process group, working directory and `PATH`, prints lines and ends with the exit
code or signal it is told to, so the op on stdin, the 0, 1, 126, 127, signal and
cannot-start mappings, the Skip, Authenticate and Stop paths and `answer_gate`'s
refusals are shown without root. The `helper_installed` probe is tested on scratch
files and symlinks. These are checked by hand on an installed package, not by
`npm run checks`:

- a real polkit dialog appears when the user presses Authenticate;
- `pkexec` exits 126 when the dialog is dismissed and 127 when polkit denies the
  request or no authentication agent is running, including when Leteo was
  started from a terminal, where `--disable-internal-agent` keeps `pkexec` from
  asking on that terminal or stopping as a background job (D184);
- after authentication `pkexec` runs as root, so the user's side cannot signal it,
  which is why a Stop waits for it (D174);
- the environment the launch keeps reaches the session's polkit agent;
- the deb and rpm install the helper at `/usr/lib/leteo/leteo-helper`, its polkit
  `.policy` file and the tmpfiles entry root-owned, from the `bundle.linux.deb` and
  `bundle.linux.rpm` `files` maps in `tauri.conf.json`. build.yml's "Check deb and rpm
  contents" step runs `scripts/check-bundle.sh` on the built packages; `npm run checks`
  only probes that script with stub tools, so the real packages are checked in
  build.yml, and the install itself by hand (D223). The AppImage carries no working
  helper, so a Gate there ends `gate-skipped` (`helper-missing`).

The history is tested through `start_reading` with a recorder that appends to a
scratch data dir, and `run_history`'s own tests write scratch files: torn tails,
corrupt lines, a symlink at the history path, the 0700 and 0600 modes. That
`sync_all` reaches the disk, and the modes on the real data dir, are not shown by
them.

### Listing snapshots: the query Gate

The Snapshots screen lists snapshots through the helper's read-only query ops
(D240), as root, only once the user answers its **List snapshots** Gate (D242).
The card is the Run's Gate card. Its launch line and op lines come from
`snapshot_listing_gate()`, which returns `adapters/snapshots.rs::listing_gate`:
`gate_command()`'s program and args, then one op line per launch, in the order
`list_snapshots` launches them (`{"op":"snapshot-list"}`, then
`{"op":"qgroup-show"}`). Until that description arrives, Authenticate is not
offered. If it fails, the screen shows an alert and still offers no
Authenticate. **Skip** lists nothing. **Authenticate** invokes
`list_snapshots(volumeId)`: the ops are fixed in Rust and the webview chooses none
of them, only the Volume the snapshots are placed on, the one it shows. There is no `GateWaiting` and no `answer_gate`
round trip. The command runs `adapters/snapshots.rs::list_snapshots` on a blocking
thread.

The Run screen sends `list_snapshots` too, from its post-Run check for snapshots
that may pin freed space (D277). That check is a row the webview appends after
the Run has ended, not a Plan Step, so `run::start` never calls it and no Plan
holds its ops. Its card is the same Gate card, from `snapshot_listing_gate()`;
it is answered in the webview, through the same `authenticateListing()` in
`src/state/snapshots.ts`, and never sent automatically: only the row's
**Authenticate** sends it. Which listed snapshots may pin, and pruning them as a
new Plan, are decided in the webview (`src/state/pinned.ts`). History sends it
too, from **Check pinned snapshots** on a recorded Run, with the same card and
panel, judged by the record's `deletedPaths`, `mounts` and `startedAt`; it is
offered only while the Run's Volume is the one shown, so the listing never
replaces the shown Volume's Scan. Prune, from either, opens the review sheet in
place through the review host. This changes two bullets of D277: the check is no
longer "Not in History", and a decision in `src/state/pinCheck.ts` is keyed by the
finished Run's `startedAt` or by the History record's `id`, never by `startedAt`
alone.

- **Busy slots.** `RunSession::begin_listing` holds the Run's and the Scan's busy
  slots for the whole listing, so a Run, a Scan and a listing never overlap. While
  it holds them, `stop_run` and `cancel_scan` return `false` and no Gate answer is
  accepted. A Scan, rescan or Run refused meanwhile reads "Snapshots are being
  listed; answer or dismiss the polkit dialog first." (`ScanError::Listing`,
  `RunError::Listing`), and the listing panel says no Scan or Run can start until
  the dialog is answered or dismissed.
- **The Volume shown, read fresh when needed.** `list_snapshots_for` takes the
  Volume the webview shows. When the stored Scan is of it, the listing goes into
  that Scan. Otherwise, such as right after launch with a cached report on screen,
  the Volume is read fresh through `volumes::detect` (findmnt, as `list_volumes`
  reads it), never from the cached report, after the busy slots are taken and
  before anything launches; a Volume no longer mounted refuses the listing. Only
  a snapper listing then stores anything: `LastScan::for_listing`, a stand-in
  whose report holds the listed Snapshots Category alone, no walked root and
  `walked: false`, replacing the stored Scan. Its snapshots are freshly listed
  (never cached, D246), so they may enter a Plan; no cached Item can, since Rust
  never holds one (D128). `run_rescan` refuses a stand-in as `NoPreviousScan`. A
  listing that is skipped, fails or is btrfs leaves the stored Scan as it was. The
  webview merges the Category only into a held report of the listed Volume.
- **The helper first.** `helper_installed()` is read first, as for a gated Step.
  Without the helper nothing launches, and the outcome is `skipped`
  (`helper-missing`) (D187).
- **Capture mode** (D244). `capture_gate(op, gate_command())` in `run/gate.rs`
  launches the same argv `run_gate` does, set up the same way: no shell, its own
  process group, `/`, `PATH=/usr/bin`, the op as JSON on stdin, then stdin closed.
  Its stdout is not split into 4096-byte `line`s, because the helper writes its
  document as one line. It is kept whole, up to `QUERY_STDOUT_CAP`, 4 MiB. Past
  the cap the launch is an error, the rest is read and thrown away, and nothing is
  parsed. The exit goes through `gate_outcome`:
  - 0 gives the document;
  - 126 and 127 are `skipped` (`polkit-dismissed`, `polkit-denied`);
  - any other code, a signal, a stdout that is not UTF-8, a stdout a left-behind
    process still holds open a second after the exit, a launch that cannot start
    or a status that cannot be read is an error carrying the stderr tail.

  Its stderr is drained into that tail as it is read, so no more than its last 20
  lines are held while the query runs. The launch is never signalled.
- **Two launches, no retry** (D243). `snapshot-list` runs first. If it is skipped,
  the listing is `skipped` with its reason. An error, or a document that does not
  parse, fails the listing. A snapper listing then runs `qgroup-show` once. When
  that one is skipped, fails or does not parse, the listing still succeeds, and
  its quotas read `unread`.
- **Into the last Scan** (D246). The pure
  `snapshots_view(listing, qgroups, placements)` builds the view. For snapper it is the Snapshots `CategoryResult`, id `snapper`, with one
  amber, never pre-selected `ScanItem` per snapshot. Its path is
  `snapper:<config>/<number>` (D247), its exclusive size is set only when quotas
  are on and the qgroup join is unambiguous, and its `snapshot` field holds the
  row. Snapshot 0, the running snapshot and the default are unavailable. Every row
  is unavailable when the helper could not tell which are running or default
  (D245). The view also carries the configs that failed to list, the quota
  state, and every config of the listing with its `SUBVOLUME`, or `null` when it
  is not known (`configs`, D277). `ScanSession::upsert_category` replaces that Category in `LastScan`, or
  appends it; a `snapper:` path has no device. The webview merges the same result
  into its Scan store, so `build_plan`, `preflight` and `start_run` reach snapshot
  Items as they reach any Item. Snapshot Items are **never cached**: the Scan cache
  is written only when `start_scan` completes, and a new Scan or a cached load
  replaces the report and drops them.
- **Only on the scanned Volume** (D251). Before the view is built, the pure
  `config_placements` places each snapper config against the stored Scan's
  Volume: its `SUBVOLUME` belongs to the deepest mount point in
  `/proc/self/mountinfo`, read through the Run's `read_mountinfo`, that holds
  it. The config is on the Volume only when that mount is one of the Volume's
  mounts and the Volume is btrfs. Every snapshot of any other config is
  unavailable, with a reason that says it is on another Volume, that the
  Volume is not btrfs, or that its Volume is not known (no `SUBVOLUME`, or a
  mount table that cannot be read or parsed). So a deletable snapshot is always
  on the scanned Volume, and the Reconciliation's fallback to the Volume's
  first mount measures the right filesystem.
- **btrfs without snapper** (D249). A `btrfs` listing gives each filesystem's
  snapshot subvolumes, ID and path, or its failed listing. Nothing goes into the
  Scan, so no Plan can name one; raw `btrfs subvolume delete` stays off the
  allowlist (D12).

The result is a `SnapshotsOutcome`: `{"state":"listed","view":…}` or
`{"state":"skipped","reason":…}`. A refusal or failure is the command's error
string. `src-tauri/src/adapters/run/tests.rs` drives `list_snapshots_with` with
fake launches, and `capture_gate` with the stand-in launcher above. A real
`snapper` CSV, `get-default` output and whether `auth_admin_keep` spares the second
prompt are not checked by `npm run checks` (OPEN_QUESTIONS.md §17).

## Settings

The user's settings are one `leteo_core::domain::Settings`, kept in
`<app_config_dir>/settings.json` (`$XDG_CONFIG_HOME/com.stvcloud.leteo/settings.json`)
by the I/O adapter `src-tauri/src/adapters/settings_store.rs`. Every field is
editable from the Settings screen. In JSON order:

| Field (JSON) | Default | Holds |
|---|---|---|
| `staleAfterDays` | 14 | Pre-selection staleness, 1 to 3650 days (D16, D201) |
| `agentCheckoutRoots` | `["~/Projects/Agentic/projects/*/repos/*"]` | Agent checkout globs (D22, D202) |
| `scanStaleAfterHours` | 24 | When a cached Scan reads as stale, 1 to 8760 hours (D201) |
| `protectedPaths` | `[]` | Paths never deleted (below) |
| `excludedPaths` | `[]` | Paths no Scan measures (D196) |
| `ignoredVolumes` | `[]` | Volume UUIDs not listed and not scanned (D198) |
| `disabledDetectors` | `[]` | Detector ids that are off (D197) |

There is no scheduled-scan or notification setting; that is post-1.0
(OPEN_QUESTIONS §5).

**`Settings::protected_paths`** lists the paths that are never deleted, whatever a
detector finds inside. Matching is by path component, never by string prefix: the
pure `protecting_entry(path, list)` returns the entry `path` equals, lies under or
holds, since removing a parent removes the protected child (D137), and
`is_protected(path, list)` is exactly `protecting_entry(path, list).is_some()`
(D142). `/home/u/workbench` is not
under `/home/u/work`. The struct carries `#[serde(default)]`, so a file without
`protectedPaths`, or without any field, loads with the defaults.

**Validation** (D140). `Settings::add_protected_path(raw)` trims `raw`, rebuilds it
from its components (dropping a trailing `/`, repeated `/` and `.`) and refuses it,
in this order, as empty, relative (`~/…` included), holding `..`, or already listed;
it returns the entry as stored. `remove_protected_path` normalises the same way and
refuses an entry not listed. Both are lexical, so `leteo-core` stays pure. The
adapter then refuses an entry nothing is at (`symlink_metadata`, so a dangling
symlink exists) with `<path> does not exist`. `validateProtectedPath` in
`src/lib/settings.ts` mirrors the lexical checks for feedback as the user types; the
backend re-validates every add.

The other setters are pure `Settings` methods too, each refusing with a lower-case
`Display` the webview sentence-cases, and each mirrored by a `validate*()` in
`src/lib/settings.ts` with the same copy:

- `add_excluded_path` / `remove_excluded_path` (`ExcludedPathError`): normalised as
  above, refused when empty, relative, holding `..`, `/` itself or already listed.
  A stored `/` fails the load as `Invalid`, like the other stored entries (D204).
  The path need not exist; there is no adapter check. Matching is
  `is_excluded(path, list)`, equal or under only, never the "holds" arm (D196).
- `add_agent_checkout_root` / `remove_agent_checkout_root` (`AgentRootError`): must
  start with `/` or `~/`, name a folder below `/` or `~` rather than either itself,
  no `..`, `*` only as a whole component, no duplicate. The default can be removed
  and the list can be empty (D202). A stored `/` or `~` root loads but is skipped by
  `is_agent_checkout` (D204).
- `set_volume_ignored(uuid, ignored)` (`VolumeIdError`): any non-empty UUID,
  mounted or not, idempotent.
- `set_detector_enabled(id, enabled, known)` (`DetectorIdError`): `known` is
  `detectors::detector_ids()`, the `REGISTRY` ids then `cache-remainder`, `vm-image`
  and `large-file` (D254); idempotent.
  `detector_enabled(id)` reads it back.
- `set_stale_after_days` / `set_scan_stale_after_hours` (`ThresholdError`).

**The store.**

- `load(dir)`: a missing file is `Settings::default()`. A file that is there but
  cannot be read or parsed is a `SettingsStoreError` naming the file, never the
  defaults, and the load leaves its bytes as they were. Every command that needs
  settings returns that error, so a corrupt file fails closed (D139). A parsed
  file then goes through the pure `Settings::checked_protected_paths`, which
  normalises each entry by its components, collapses the duplicates that makes,
  and refuses an empty or relative entry, or one holding `..`, as
  `SettingsStoreError::Invalid` naming the file and the entry (D144). Then
  `Settings::checked_excluded_paths` does the same for `excludedPaths`. No other
  field is checked on load: an out-of-range threshold, a stored root that would be
  refused today or an unknown detector id keeps loading.
- `store(dir, settings)`: creates `dir` with mode 0700 when it is missing, then
  replaces the file through `atomic_file::replace`: a temp file
  `.settings.<pid>.<n>.json.tmp` in the same directory, created exclusively with
  mode 0600 (a symlink already at that name is never followed), synced, then
  renamed over `settings.json`. A failed write removes the temp file and keeps the
  old file. The Scan cache writes through the same function.
- A rewrite serialises only the fields `Settings` knows, so an unknown field in the
  file is dropped (D141).

**The commands** (`src-tauri/src/commands/settings.rs`), each on a blocking thread
and each returning the whole `Settings`:

- `get_settings()` returns the loaded settings.
- `add_protected_path(path)` and `remove_protected_path(path)`.
- `add_excluded_path(path)` and `remove_excluded_path(path)`.
- `add_agent_checkout_root(root)` and `remove_agent_checkout_root(root)`.
- `set_volume_ignored(uuid, ignored)`.
- `set_detector_enabled(id, enabled)`.
- `set_stale_after_days(days)` and `set_scan_stale_after_hours(hours)`.

`list_detectors()` returns `DetectorInfo[]` (`{id, label, category, safety}`) from
`detectors::detector_infos()`: the `REGISTRY` detectors in order, then
`cache-remainder`, `vm-image` and `large-file` (D254). It reads no file.

There is no command that takes a whole `Settings`, so the webview can never write
`protectedPaths` except through its own add and remove. Every setter holds the
`SettingsLock`, a mutex the `Builder` manages, across load → change → store (the
`*_in` helpers, such as `add_protected_path_in`), so two changes in one process
never overwrite each other. A lock poisoned by a panicking
holder is taken anyway, since it guards no data and every write is atomic (D144).
Each refusal leaves the file as it was. The
Scan and Run commands only load, so they take no lock: a write is one rename, and a
load sees the old file or the new one.

**In the webview.** `src/state/settings.ts` holds one Settings and `DetectorInfo[]`
store, loaded by `refreshSettings()` and replaced by `replaceSettings()` with what each
setter returns. The App filters ignored Volumes out of the Volume picker from it,
BuildArtifacts reads `staleAfterDays` from it, and the Settings screen edits it. A
threshold write also calls `applyStaleAfterDays` or `applyStaleAfterSecs` in
`src/state/scan.ts`, which re-apply it to the held Scan without invoking anything
(D199, D200). Every other setting takes effect from the next Scan.

**Where it is enforced.** A Scan marks `ScanItem.protected` and never pre-selects a
protected Item (see [Detectors](#detectors)); the webview's selection store refuses
to select one, and the Overview card shows a slate lock and "N protected". That is
display only. The guard is the Run's preflight, which reads the list fresh and
refuses with `Protected::User`, for a Gate's paths too (D180; see [Runs](#runs)).
This feature only refuses: it adds no delete path and nothing that runs as root.

## Remembered choices

The selection store (`src/state/selection.ts`) remembers each explicit tick or untick of
an emerald Item by its qualified key (D287). Rust keeps those choices in
`<app_data_dir>/remembered-choices.json`, so they outlast a restart: a versioned
`RememberedChoices` envelope of `{ key, chosen, seenAt }`, written through
`atomic_file::replace` (0700 directory, 0600 file). A missing, unreadable, corrupt or
other-version file is no choices, logged as one line and never an error; the next write
replaces it.

**Bounded.** `leteo_core::domain::prune_choices` runs on every load and store: it drops a
key that is not `path\0detector\0label`, a choice whose Item was last chosen or seen in a
seeded Scan more than 90 days ago (`REMEMBERED_CHOICE_MAX_AGE_SECS`), and all but the
5000 most recently seen (`MAX_REMEMBERED_CHOICES`). A `seenAt` in the future counts as now.

**Webview.** `rememberedChoicesReady()` loads the file once; `beginScan` and `loadCached`
(`src/state/scan.ts`) wait for it before they seed, so the first seed after a restart
already has the choices. Every change is written after one second of quiet, one write at
a time, and never before the load landed, so a write cannot drop what the file held; a
failed load turns writing off for the session. The file holds no Safety: a seed applies
a choice only to an Item that is emerald in that Scan, and drops the choice of an Item
that is not (AGENTS.md §2). Settings → Remembered choices shows the count and
**Forget remembered choices**, which writes an empty list (no file is deleted) and
leaves the selection on screen as it is.

## The IPC rule

Components never call `invoke()`. Each area of the backend gets one typed wrapper
module in `src/lib/` (today `src/lib/appInfo.ts`, exporting `getAppInfo()`,
`src/lib/volumes.ts`, exporting `listVolumes()` and `moveTargets()`, `src/lib/scan.ts`, exporting
`startScan()`, `cancelScan()`, `rescanCategory()` and `loadCachedScan()`, and
`src/lib/run.ts`, exporting `buildPlan()`, `preflight()`, `startRun()` and
`stopRun()`, `src/lib/snapshots.ts`, exporting `listSnapshots()`, `src/lib/settings.ts`, exporting `getSettings()`, `listDetectors()`
and one wrapper per settings setter, such as `addProtectedPath()`, `src/lib/history.ts`,
exporting `listRuns()`, `src/lib/audit.ts`, exporting `listPrivilegedActions()`, and
`src/lib/steam.ts`, exporting `openSteamStorage()`, `uninstallInSteam()` and
`isSteamInstalled()`, and `src/lib/remembered.ts`, exporting `loadRememberedChoices()`,
`saveRememberedChoices()` and `forgetRememberedChoices()`), and the UI imports that. A command that streams, as the Scan's progress
and a Run's events do, takes a `Channel` that the wrapper creates and whose `onmessage`
it points at the caller's callback; the UI never sees the `Channel`.

Moves travel as a `moves` argument beside the selection. `build_plan(selection,
moves)`, `preflight(selection, moves, reviewedFingerprint)` and `start_run(selection,
moves, reviewedFingerprint, approveGates, onEvent)` each take a list of `{ path, targetDir }`.
In Rust that is `leteo_core::domain::MovePath`, which rejects unknown fields; it is
defined in core because `src-tauri` has no `serde` dependency. The wrappers
`buildPlan()`, `preflight()` and `startRun()` take a `MoveRequest[]`. The webview
holds queued moves in `src/state/moves.ts` and sends `getMoves()`, limited to the
reviewed report's paths, beside the selection. The Run starts with the moves the
Review sheet was opened with, so the fingerprint matches. `move_targets(path)` takes
an Item's path, never a Volume or a folder. It returns `MoveTarget[]`
(`{ uuid, mountPoint, fsType, availBytes, fit }`), and its wrapper checks each
element with `isMoveTarget`. Its errors are "no Scan has run yet" and the selection
error for a path that matches no Item or more than one. A Plan and its `StepKind::Move`
are still never sent back: the Run rebuilds the Move Step from the stored Scan, the
path and `targetDir`.

The existing Scan IPC result has four additive fields. `ScanItem.command` is
`CleanMethod::display()` built in `leteo-core`, so the frontend displays that
shell-quoted line verbatim rather than quoting it again. `ScanReport.snapperConfigured`
is a machine-wide boolean filled by `src-tauri/src/adapters/snapper.rs` after a
completed Scan; core leaves it false. The Overview uses it with the Scan
Volume's btrfs type to decide whether to show the snapshot note.
`ScanReport.scannedAt` is when the Scan started, in Unix seconds, set by core
from the `now` it is given before the walk. The Overview shows the report's age from it and
decides whether it is stale (D127). `ScanItem.protected` is whether the Item is,
is under, or holds a user-protected path at Scan time (D137).

This is a gate, not a habit. `biome.jsonc` applies `noRestrictedImports` to all of
`src/**` except `src/lib/**`, so a new folder or a file at the `src/` root, such as
`src/main.tsx` or `src/nav.ts`, is covered without touching the config. It bans the
`@tauri-apps/api` package root as well as `@tauri-apps/api/core`, because the root
re-exports `core` and `import { core } from '@tauri-apps/api'` reaches `invoke()`
just the same. Other subpaths, such as `@tauri-apps/api/event`, are banned too: they
get wrappers in `src/lib/` when a feature needs them. A Tauri plugin's JS package is
transport too: `@tauri-apps/plugin-opener` and its subpaths are banned outside
`src/lib` the same way, so the UI opens a `steam://` URL only through
`src/lib/steam.ts`, never `openUrl()` directly. `npm run lint` fails on any of
these. Tests are exempt (`src/test/**`, `*.test.ts`, `*.test.tsx`). `src/test/setup.ts`
mocks `@tauri-apps/api/core`, both `invoke` and a minimal `Channel`, and an
unmocked command throws. It also mocks `@tauri-apps/plugin-opener`'s `openUrl`, so
no test opens a URL.
`scripts/check-ipc-rule.test.mjs` plants each of these imports in a scratch copy of
the project and checks that Biome rejects it, and that `src/lib/` and tests pass.

To add a command:

1. Add the domain type or rule in `leteo-core`.
2. Add the command in `src-tauri/src/commands/` and register it in
   `src-tauri/src/lib.rs`.
3. Add or extend the wrapper in `src/lib/`, and its case in `src/test/setup.ts`.

## Capabilities and security

- `src-tauri/capabilities/default.json`, on window `main`, grants **`core:default`**
  plus **`opener:allow-open-url` scoped to `steam://*`**. That one URL scope lets
  `src/lib/steam.ts` hand a game to Steam (`steam://uninstall/<appid>`,
  `steam://open/storage`), and nothing else (D276).
- Not granted: any other URL scheme (`http`, `https`, `mailto`, `tel` and the
  rest), file paths, the opener's `open-path` and `reveal-item-in-dir` commands, and
  `openWith`, opening a URL in a named app. The scope entry names no `app`, so a
  call that passes one is refused.
- `tauri-plugin-opener` is the only registered plugin: no filesystem, shell, dialog
  or notification access. Its scope matching was checked in the
  `tauri-plugin-opener` 2.7.3 source: `steam://*` matches any path after the scheme,
  such as `steam://uninstall/570`. A version bump needs that check again.
- **Channels need no capability.** The Scan streams its progress, and a Run its
  events, over a `tauri::ipc::Channel`, not an event, and that adds no grant.
  `build.rs` calls plain `tauri_build::build()` with no app manifest, so the app's
  own commands (`start_scan`, `start_run` and the rest) skip the ACL check, and the
  channel's `plugin:__TAURI_CHANNEL__|fetch` command is exempt by name. Both were checked in
  the Tauri 2.12.1 source. Plugin commands are not exempt: `plugin:opener|open_url`
  goes through the ACL, which is why it needs the scoped grant above, while the
  app's own commands, `steam_installed` included, still skip it. An app manifest
  added to `build.rs` later would put the app's own commands under the ACL, and
  needs that check again.
- `tauri.conf.json` sets a strict CSP (`default-src 'self'`). Fonts are bundled
  locally, so nothing loads from a CDN.
- The production `csp` has `style-src 'self'` and no `'unsafe-inline'`: Vite emits
  the stylesheet as a file and no component uses a `style=` prop. `devCsp`, which
  Tauri applies only under `npm run tauri dev`, is the same policy plus
  `'unsafe-inline'` in `style-src`, because Vite's dev server injects `<style>` tags
  for HMR. `src/styles/styles.test.ts` keeps the two in step.
- Capacity segment widths come from CSS `width: calc(var(--share, 0) * 100%)`.
  Overview sets `--share` on each segment with CSSOM's `style.setProperty()` in
  `useLayoutEffect`; it uses no JSX `style=` prop or injected stylesheet and
  works with the production `style-src 'self'` policy.

Changing `src-tauri/capabilities/` is a **gated action**. It needs explicit approval
before it is made, like adding a dependency.

### The root helper

Privileged work never runs in the app. It goes to `leteo-helper`, which runs as root
and is reached only through polkit, as
`pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper` (D184): polkit
decides whether it runs. The helper adds no Tauri capability or plugin: the app's
grants stay `core:default` and the `steam://` opener scope. Its full contract is in the `//!` docs of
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
- **A closed allowlist.** The action ops are `paccache-trim`, `journal-vacuum`,
  `remove-orphans`, `flatpak-uninstall-unused`, `coredump-clean`, `snapper-delete`
  and `docker-prune`. `snapshot-list` and `qgroup-show` are **read-only queries**:
  they take no field, so no path, config or mount, and `PrivilegedOp::is_query()`
  is true for them alone. Only `list_snapshots` sends them, through the query
  Gate, `snapshot-list` then `qgroup-show`, from the Snapshots screen or the Run
  screen's post-Run check (D277); a Plan never holds one (D18, D243; see
  [Listing snapshots](#listing-snapshots-the-query-gate)).
- **Queries discover as root.** A query op runs in `query.rs`, never through the
  Runner, and `commands()` gives it no argv. The helper finds what to read itself,
  through the `System` port. `snapshot-list` lists the valid snapper configs when
  `/usr/bin/snapper` is installed, and captures `snapper --csvout --config <c> list`
  for each, in sorted order. For each it also reads the config's file in
  `/etc/snapper/configs`, never through a symlink and at most 64 KiB, and sends
  its `SUBVOLUME` as `subvolume`, `null` when the file cannot be read or the line
  is missing or malformed (D251); that read runs no command. With no snapper, or no valid config, it falls back to
  `btrfs subvolume list -s` for each mounted btrfs filesystem. `qgroup-show`
  captures `btrfs qgroup show --raw -e` for each one, plus `btrfs subvolume list -s`
  where quotas are on. The filesystems come from root's own `findmnt -t btrfs`
  capture, one mount per UUID: the mount whose fsroot is `/`, else the shortest
  target. Every argv comes from `leteo-core`'s `domain/snapshot_query.rs` and is
  captured with a 30 s deadline. Leteo never enables quotas: a filesystem with
  quotas off is `off` in the document, a result rather than a failure, and no op
  enables quotas, rescans qgroups or syncs. A listing that exits non-zero is
  `failed` in the document and the run is still `Ok`. A findmnt that exits 1 and
  prints nothing has found no btrfs mount, and the document lists no filesystem.
  A discovery that cannot be read, a findmnt that exits non-zero otherwise or
  prints output that does not parse ends `ProbeFailed`, a tool that cannot start
  `ToolMissing`, and a capture that times out or prints non-UTF-8 `OpFailed`.
- **stdout.** An action op's stdout is its children's, relayed live; the helper
  writes nothing of its own there. A query op that ends `Ok` writes exactly one
  compact JSON document and a `\n`, in one write, after every capture and after
  its audit line: a `SnapshotListing` (`"source":"snapper"` with `configs`, or
  `"source":"btrfs"` with `filesystems`) or a `QgroupReading` (`filesystems`, each
  with `mount`, `uuid` and `quotas`; a `failed` quotas entry names its
  `capture`, `qgroups` or `subvolumes`). The tools' output goes in unparsed, for the
  pure parsers in `adapters/snapper.rs` and `adapters/snapshots.rs`. A query op
  that ends any other way writes nothing to stdout. Its audit line's `argv` holds
  the argvs it captured or tried, in order.
- **Commands from core only.** For an action op, the helper runs each argv of
  `leteo-core`'s `PrivilegedOp::commands()`, never the one-line `command()`, and
  stops at the first that fails. Every child runs by an absolute `/usr/bin/…`
  path with no shell, a cleared environment holding only `PATH=/usr/bin:/usr/sbin`
  and `LC_ALL=C` (plus `HOME=/root` for an op), a null stdin and `/` as its
  working directory. Probes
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

The Run engine is the only thing in the app that launches the helper: once the user
authenticates a Gate, it spawns
`pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper` and writes the
Step's op to its stdin (see [Runs](#runs), D172). The deb and rpm install the helper
at that path, root-owned with mode 0755, with its polkit `.policy` file from
`packaging/polkit/` and the `/var/log/leteo` tmpfiles entry from `packaging/tmpfiles/`
(D223). The AUR's `leteo-bin` carries the helper too: it installs the release deb's
files, and its `package()` fails if any of those three is missing (D229). The AppImage carries no working helper: the probe refuses under `APPIMAGE`,
so a Gate there ends `gate-skipped` (`helper-missing`) without waiting, as it does
wherever the helper is missing (D175, D183, D187).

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
