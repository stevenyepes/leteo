# Leteo — Agent Constitution

> Disk-space cleaner for Arch Linux: Tauri v2 (Rust) + React (TypeScript).
> This file carries only what is **not** discoverable by reading the code —
> invariants, Gate policy, the commit contract, the verification gate. Anything
> structural lives in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md); §8 maps the rest.

Scripts are in `package.json`; run `npm run` to list them.

---

## 1. Project Identity

**Leteo** (Spanish for Lethe, the river of forgetting) finds what is taking space on a
Linux machine, shows the user exactly what would be removed, and frees it only after the
user agrees — reporting what was really reclaimed, not what was merely deleted.
**Current phase: early releases (`0.x`)** — scanning, planning, Runs through the polkit
helper, Reconciliation, snapshots and History work, and ship as GitHub Releases; the AUR
package is not yet published.

Use these exact names in code, comments and UI copy:

- **Volume** — one mounted filesystem; the unit a Scan is bounded by.
- **Scan** — a read-only walk of one Volume that measures what is on it.
- **Category** — a kind of reclaimable space (package cache, build output, logs, …).
- **Item** — one concrete path or object inside a Category, with its size.
- **Plan** — the set of Items the user chose to remove, turned into ordered Steps.
- **Step** — one action in a Plan, shown with its exact command or path.
- **Run** — one execution of a Plan, Step by Step, with its live output and result.
- **Gate** — a Step that needs the user's explicit approval or privilege before it runs.
- **Reconciliation** — after a Run, comparing space deleted with space actually freed.

---

## 2. Architectural Invariants

**No workaround allowed: if a task seems to require breaking one, stop and say so** —
don't ask to proceed, and don't find a clever way around it. That is what separates these
from the Gate items in §6, which are allowed once the user approves.

- Never delete anything that was not first shown to the user with the exact command or path.
- Anything that needs the user's judgement (games, VM images, models, user files) is
  **never pre-selected**. The user opts in, Item by Item.
- Privileged operations go only through polkit (`pkexec`). Never ask for, store or pipe a
  sudo password.
- Scans never cross filesystems (`-xdev`) and never follow symlinks.
- Every Run reports space deleted **and** space actually freed. They differ: btrfs
  snapshots can pin deleted data, and the Reconciliation must say so.
- `leteo-core` has no `async fn` and no I/O. `scripts/check-core-purity.mjs` (run by
  `scripts/checks.sh`) rejects `std` I/O and async paths, including grouped imports,
  plus `async`/`await`, `Future`, printing macros, `extern`, `#[path]` and
  `include!` in its source (comments and strings ignored). It also rejects any
  non-dev dependency other than `serde`. Coverage is listed in docs/ARCHITECTURE.md.

---

## 3. Code Conventions

Match the surrounding code for anything not listed here — naming, file layout, export
style and formatting are evident from neighbouring files. These are only what a reader of
one file would *not* infer:

- Don't break the hexagon — no business logic in `src-tauri/src/commands/`; a command
  parses input, calls `leteo-core`, and maps the result.
- `invoke()` only through the typed wrappers in `src/lib/`. Biome's `noRestrictedImports`
  rejects `@tauri-apps/api`, its `core` subpath and every other subpath anywhere under
  `src/` except `src/lib/`, `src/test/` and `*.test.ts(x)`.
- `#[tauri::command]` returns `Result<T, String>` — map with `.map_err(|e| e.to_string())`.
- Never `.unwrap()` / `.expect()` in production Rust — use `?` or match. Tests may.
- No `any` in TypeScript — use `unknown` plus a type guard when the shape is uncertain.
- Design tokens only via `var(--…)`. Hex values live only in `src/styles/tokens.css`;
  no `style=` props for colour, font or spacing.
- Icons are inline SVG components in `src/components/icons.tsx` — no icon packs.
- `leteo-core/src/adapters/` holds **pure** adapters only (parsers, formatters). Adapters
  that touch the disk, processes or the network live in `src-tauri` (D5).
- Don't add domain types for the §1 vocabulary until a feature needs them.

---

## 4. Visual Design

The design canvas is the source of truth:
**https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f**. It is private to the maintainer;
open it before writing UI if you can. Without access or a browser, read the copies in
[docs/design/](docs/design/README.md), which are the public record of the design.

Dark only — there is no light theme. Colour carries meaning, never decoration:

| Colour | Means |
|---|---|
| Emerald | Safe — the space regenerates on its own |
| Amber | The user's decision, or a gated Step |
| Violet | Primary action and selection |
| Cyan | Hints and live output |
| Ruby | Errors and stop |
| Slate | Queued or inert |

Fonts are named by role: `--font-heading` (Outfit) for titles and headings,
`--font-sans` (Inter) for body text and controls, `--font-mono` (Fira Code) for machine
values — paths, sizes, commands, statuses, the version. Fonts are bundled locally; never
load fonts or styles from a CDN.

Tokens, screens and departures from the canvas → [docs/DESIGN.md](docs/DESIGN.md).

---

## 5. Commit Convention

Conventional Commits, enforced by commitlint with `.commitlintrc.json` — locally by the
`commit-msg` hook, in CI on every commit in a PR and on the PR title.

```
<type>(<optional scope>): <subject>
```

- Types: `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`,
  `chore`, `revert`. `feat` bumps minor; `fix`/`perf`/`revert` bump patch; `!` or
  `BREAKING CHANGE:` footer bumps major (minor below 1.0.0).
- Subject at most **72** characters; whole header at most **100**.
- **The subject-case trap:** a subject that starts with a capital letter or a proper noun
  fails `subject-case`. `feat: Tauri shell` fails; `feat: add tauri shell` passes. Start
  with a lower-case verb and rephrase around names.

Full spec, scopes and how to lint a message locally → [CONTRIBUTING.md](CONTRIBUTING.md).

---

## 6. Gate Policy (Human Approval)

These are permitted, but not yours to decide alone. **Ask before:**

- Adding an npm or cargo dependency (including dev-dependencies).
- Changing anything in `src-tauri/capabilities/` — capabilities are the app's security
  boundary, and today it grants `core:default` plus the opener plugin's `open-url`
  scoped to `steam://` URLs.
- Writing any code path that deletes files or runs as root.
- Running the **Promote Release** workflow — it bumps versions, tags and pushes `main`.

Pushing, tagging, renaming branches and anything else outward-facing also needs the
user's say-so.

---

## 7. Verification

**`npm run checks` must pass before any commit.** It runs `scripts/checks.sh`: tsc,
Biome, Vitest, `cargo fmt`, clippy with `-D warnings`, cargo tests, `cargo doc` with
`-D warnings`, the core-purity gate, the version-agreement check and commitlint. CI's PR
checks run the same script.

Inside an orchestrated worktree, run `npm run checks:code` instead — it skips commitlint,
whose range there holds only orchestrator commits that get squashed away.

A gate that cannot run fails; it never counts as green. If `node_modules` or the Rust
toolchain is missing, fix that rather than skipping the step. The same holds for
commitlint's base: if `origin/main` (or `$CHECKS_BASE`) does not resolve, the run fails
before any gate — fetch it, or skip commitlint deliberately with `checks:code`. A run that
skipped a part on request says so in its closing line.

---

## 8. Documentation Index

Read the relevant doc before modifying that area.

| Area | Document |
|---|---|
| Hexagon, directory layout, crate ownership, IPC rule, capabilities | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| Tokens, semantic colours, type, screens, fonts | [docs/DESIGN.md](docs/DESIGN.md) |
| The mockups, readable without a browser | [docs/design/](docs/design/README.md) |
| Why things are the way they are (append-only) | [docs/DECISIONS.md](docs/DECISIONS.md) |
| Unresolved questions: scanner, scheduled scan | [docs/OPEN_QUESTIONS.md](docs/OPEN_QUESTIONS.md) |
| PR flow, commit spec, releases | [CONTRIBUTING.md](CONTRIBUTING.md) |
| Release history | [CHANGELOG.md](CHANGELOG.md) |
| The single checks gate | [scripts/checks.sh](scripts/checks.sh) |
