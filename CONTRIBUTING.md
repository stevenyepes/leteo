# Contributing to Leteo

This document covers the practical steps for getting a change into Leteo: setting up the
repo, the pull request flow, the commit message spec, and how releases are cut.

## Before you start

Read [`AGENTS.md`](AGENTS.md) and [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) before
writing any code. UI work also needs [`docs/DESIGN.md`](docs/DESIGN.md). If a change adds
an npm or cargo dependency, say so up front: new dependencies need approval first.

## Setup

```sh
git clone https://github.com/stevenyepes/leteo
cd leteo
npm install
```

The [README](README.md#prerequisites) lists the prerequisites (rustup, Node 24, and
`webkit2gtk-4.1` with the other Tauri Linux dependencies).

`npm install` runs the `prepare` script, which sets `core.hooksPath` to `.githooks`. That
wires up two git hooks:

- **`commit-msg`** runs commitlint on the message you just wrote, so a non-conventional
  commit is rejected locally instead of in CI. If `node_modules` is not installed yet it
  warns and lets the commit through.
- **`pre-push`** runs the full gate, `scripts/checks.sh`, before anything leaves your
  machine. It is the same script CI runs.

For a deliberate work-in-progress push, skip the pre-push hook with
`git push --no-verify`. CI still runs the gate on the PR.

## Pull requests

### Branching

Branch from `main`:

```sh
git checkout main
git pull
git checkout -b your-name/short-description
```

### Run the gate

Before opening a PR, run:

```sh
npm run checks
```

This is the single gate. It runs `scripts/checks.sh`, the same script that the
[`PR Checks`](.github/workflows/pr-checks.yml) workflow and the pre-push hook run, so a
green run locally means a green run on the PR. It covers:

- `tsc --noEmit`, `biome check .` and `vitest run`;
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
  `cargo test --workspace` and `cargo doc --no-deps --workspace` with
  `RUSTDOCFLAGS='-D warnings'` (the only step that evaluates the rustdoc lints);
- the core purity check (no I/O or async in `crates/leteo-core`'s source and no
  dependency but `serde`);
- the version check (`package.json`, `tauri.conf.json`, `Cargo.toml` and the
  first-party `Cargo.lock` entries agree);
- the packaging self-test (`scripts/aur-bump.test.mjs`: the `leteo-bin` PKGBUILD and
  `.SRCINFO` agree, and `scripts/aur-bump.mjs` bumps them from a fixture `SHA256SUMS`);
- commitlint over `origin/main..HEAD`.

Running a subset (`cargo test` alone, say) will not tell you whether CI is green. A gate
whose tool is missing fails rather than being skipped: run `npm ci` if the preflight
names a missing binary. A missing commitlint base fails the same way — in a shallow
clone, or with a remote not called `origin`, run `git fetch origin main` or set
`CHECKS_BASE` to a ref that exists.

Variants, useful while iterating:

- `npm run checks:code` runs every gate except commitlint.
- `scripts/checks.sh frontend` and `scripts/checks.sh rust` are the two halves that CI
  runs as separate jobs. Neither runs commitlint, and they cannot be combined — pass no
  argument to run both.

A partial run ends `✔ all checks passed (… not run)`, naming what it left out; only the
full gate ends with the bare line.

### Opening the PR

- **Write the PR title as a conventional commit subject.** A squash merge uses the title
  as the commit subject on `main`, and Promote Release infers the version bump from it.
  The [`Lint Commits`](.github/workflows/lint-commits.yml) workflow lints the title on
  every PR as `<title> (#N)`, the exact subject the squash merge will write. The
  ` (#N)` suffix counts toward the 72-character subject limit, so keep the title under
  about 64 characters and put the context in the description.
- The same workflow lints every commit in the PR.
- Reference any related issue with `Closes #N`.
- Say so explicitly in the description if your change touches `src-tauri/capabilities/`,
  adds a dependency, or adds any delete or root code path.

### Repository rules

`main` is protected by the rulesets in [`.github/rulesets/`](.github/rulesets/): no
force-push or deletion, linear history, changes only through a pull request with its
review threads resolved, squash merge only, and the `frontend`, `rust`, `commits` and
`title` checks green. Repository admins can bypass them, which Promote Release needs to
push the version bump. `v*` tags can be created, moved or deleted only by admins. The
files are the record; to change a rule, edit the file in a PR and apply it with
`gh api -X PUT repos/stevenyepes/leteo/rulesets/<id> --input <file>`.

Security problems go through private vulnerability reporting, never a public issue: see
[`SECURITY.md`](SECURITY.md).

## Commit messages

Every commit follows [Conventional Commits 1.0.0](https://www.conventionalcommits.org/).
The rules live in [`.commitlintrc.json`](.commitlintrc.json), which extends
`@commitlint/config-conventional`. They are enforced by the `commit-msg` hook, by
`npm run checks`, and by the `Lint Commits` workflow.

```
<type>(<optional-scope>)<optional !>: <subject>

<body>

<footer>
```

### Types

Exactly these 11 types are allowed (`type-enum`), and the type must be lower-case
(`type-case`):

| Type | Use it for | Bump |
|------|------------|------|
| `feat` | A new user-facing feature | minor |
| `fix` | A bug fix | patch |
| `docs` | Documentation only | patch |
| `style` | Formatting or whitespace, no code change | patch |
| `refactor` | An internal change with no behaviour change | patch |
| `perf` | A performance improvement | patch |
| `test` | Adding or fixing tests | patch |
| `build` | The build system, dependencies or external tooling | patch |
| `ci` | GitHub Actions configuration | patch |
| `chore` | Maintenance and release bumps | patch |
| `revert` | Reverting a previous commit | patch |

The **scope** is optional and goes in parentheses: `feat(ui): ...`, `ci(promote): ...`.

### Subject

- **`subject-case`:** the subject must not be sentence-case, start-case, pascal-case or
  upper-case. In practice: **start it with a lower-case word.**
- **`subject-max-length` 72:** the subject is at most 72 characters.
- **`header-max-length` 100:** the whole first line, with type and scope, is at most 100
  characters.
- Use the imperative mood ("add", not "added"), with no trailing period.

**The subject-case trap.** A subject whose first word starts with a capital letter fails
`subject-case`, and that includes proper nouns, acronyms and type names. `Tauri`,
`Leteo`, `React`, `P0` or `AppInfo` as the first word all fail. Rephrase so that the
subject starts with a lower-case word. The proper noun can stay later in the sentence:

```
✅ feat: add tauri shell with get_app_info command
✅ feat: add Tauri shell with get_app_info command    — proper noun is not first
✅ docs: describe the Leteo release flow
❌ feat: Tauri shell with get_app_info command        — starts with a proper noun
❌ docs: Leteo release flow                           — starts with a proper noun
❌ feat(ui): P0 navigation rail                       — starts with an acronym
❌ Feat: add overview                                 — type is not lower-case
❌ update stuff                                       — no type
```

### Body and footer

The body explains *why*. Separate it from the subject with a blank line.

### Breaking changes

Mark a breaking change in either of two ways:

- a `!` after the type or scope: `feat(ipc)!: rename get_app_info to app_info`;
- a `BREAKING CHANGE: <what breaks and how to migrate>` footer. It must be a footer line
  of its own, starting with `BREAKING CHANGE: ` (or `BREAKING-CHANGE: `). The phrase
  anywhere else in a body is prose and does not count.

### Lint a message locally

```sh
echo "feat: add x" | node_modules/.bin/commitlint
```

commitlint picks up `.commitlintrc.json` from the repo root. Call it by path, not through
`npx`: on a checkout without `node_modules`, `npx` would fetch an unpinned copy from the
registry.

## Releases

### Version bumps

[Promote Release](.github/workflows/promote.yml) reads the commits since the last
`vX.Y.Z` tag and picks the bump. The highest one wins. Below 1.0.0, a breaking change
bumps minor, as semver allows for `0.x`, so the project leaves `0.x` only when someone
chooses to:

| Commits since the last tag include | From 1.0.0 | Below 1.0.0 |
|------------------------------------|------------|-------------|
| any breaking change (`!` or a `BREAKING CHANGE:` footer) | major | minor |
| otherwise, any `feat` | minor | minor |
| otherwise | patch | patch |

Unlike some release tools, every type bumps at least the patch version. A run can also
override the inferred bump with an explicit `patch`, `minor` or `major`, which applies
as given. `major` on `0.x` is how the project reaches 1.0.0.

**The first release** is the run with no `vX.Y.Z` tag yet. It ships the version already in
the manifests, unchanged: `v0.1.0` is the first tag, and its CHANGELOG section lists all
of the history. An explicit override still applies on top of the manifest version.

The policy is code in [`scripts/release-version.mjs`](scripts/release-version.mjs),
pinned by its Vitest test. Record the reason for any change to it in
[`docs/DECISIONS.md`](docs/DECISIONS.md) (D9).

### The CHANGELOG

[`CHANGELOG.md`](CHANGELOG.md) is rolled by Promote Release. You do not need to edit it in
a PR, but you can write notes by hand under `## Unreleased`. On release, the workflow:

1. leaves a fresh, empty `## Unreleased` at the top;
2. adds a `## [X.Y.Z] - <date>` section below it, holding:
   - the hand-written notes that were under `## Unreleased`;
   - the commit subjects, grouped into **Features** (`feat`), **Fixes** (`fix`, `perf`,
     `revert`) and **Other** (everything else). Empty groups are left out.

### Cutting a release

Promote Release is a manual (`workflow_dispatch`) workflow on `main`. It is a **gated
action**: ask the maintainer before running it. A run:

1. infers the bump as above;
2. writes the new version into `package.json`, `package-lock.json`,
   `src-tauri/tauri.conf.json`, `Cargo.toml` and `Cargo.lock`;
3. rolls `CHANGELOG.md` and checks that the versions agree;
4. commits `chore(release): bump to vX.Y.Z (<bump>)`, or `chore(release): vX.Y.Z (initial)`
   on the first release, tags `vX.Y.Z`, and pushes `main` and then the tag.

The tag push triggers [`build.yml`](.github/workflows/build.yml), which builds the Linux
bundles and publishes a GitHub Release for the tag with the `.deb`, `.rpm`, `.AppImage`
and a `SHA256SUMS` file. The AUR package `leteo-bin` repackages that `.deb` (D19).

### Updating `leteo-bin` on the AUR

The recipe lives in [`packaging/aur/leteo-bin/`](packaging/aur/leteo-bin/): a `PKGBUILD`
and its `.SRCINFO`. The AUR itself is a separate git repository,
`ssh://aur@aur.archlinux.org/leteo-bin.git`, cloned outside this one.

**Pushing to the AUR is the maintainer's action. Agents and CI never push to the AUR.**
No workflow or script here runs `git` or `ssh` against it; `scripts/aur-bump.mjs` only
rewrites the two files in this repo.

After each release:

1. Wait for the GitHub Release `vX.Y.Z` to be published, with its `SHA256SUMS`.
2. On an Arch host (the script needs `makepkg`), run:

   ```sh
   node scripts/aur-bump.mjs X.Y.Z
   ```

   It downloads the release's `SHA256SUMS`, rewrites `pkgver`, `pkgrel` and
   `sha256sums` in the `PKGBUILD`, and regenerates `.SRCINFO` with
   `makepkg --printsrcinfo`. On any error it writes nothing.
3. Review the line it prints, `✔ leteo-bin <old>→<new>: <debname> <oldhash>→<newhash>`,
   and the `git diff`. The new hash must be the `.deb`'s line in the release's
   `SHA256SUMS`.
4. Copy `PKGBUILD` into a scratch directory outside the repo, or straight into the AUR
   clone, and there run `namcap PKGBUILD`, build with `makepkg`, and run `namcap` on the
   built package (`leteo-bin-X.Y.Z-1-x86_64.pkg.tar.*`). Never build inside the repo.
5. Copy `PKGBUILD` and `.SRCINFO` into the AUR clone.
6. Commit there, with the version in the message, and push.

Commit the bumped `PKGBUILD` and `.SRCINFO` to this repo too, in a PR like any other
change.

The `PKGBUILD`'s `pkgver` intentionally trails the manifests: it moves only when this
flow runs, after the release is built. It is not part of the version check
([`scripts/check-versions.mjs`](scripts/check-versions.mjs)), and Promote Release does
not touch it.

**The first release.** Until `v0.1.0` exists there is no `.deb` to hash, so the
committed `PKGBUILD` carries a placeholder: the `.deb`'s `sha256sums` entry is 64 zeros.
makepkg's integrity check fails on it until `node scripts/aur-bump.mjs 0.1.0` runs after
`v0.1.0` is published. The committed `.SRCINFO` was written by hand in makepkg's layout,
not generated, so before the first push regenerate it on Arch from the unbumped recipe
and check that nothing changed:

```sh
cd packaging/aur/leteo-bin
makepkg --printsrcinfo > .SRCINFO
git diff --exit-code .SRCINFO
```

A non-empty diff means the hand-written layout is wrong: keep makepkg's output and fix
the packaging self-test to match it before bumping.

### The `RELEASE_PAT` secret

Promote Release pushes with a repository secret named **`RELEASE_PAT`**: a fine-grained
personal access token scoped to this repository, with the **`contents: write`**
permission. A push made with the workflow's built-in `GITHUB_TOKEN` does not trigger
other workflows, so the tag would never reach `build.yml` and would have no build behind
it.

There is deliberately no fallback to `GITHUB_TOKEN`. If `RELEASE_PAT` is not set, Promote
Release fails at its first step, before it bumps or commits anything. To set it up:

1. Create a fine-grained PAT under GitHub → Settings → Developer settings → Personal
   access tokens, limited to this repository, with *Contents: Read and write*.
2. Add it as a repository secret named `RELEASE_PAT` (repo → Settings → Secrets and
   variables → Actions).
3. Rotate it before it expires. An expired token makes the push step fail.

## License

By contributing, you agree that your changes are licensed under the
[MIT License](LICENSE).
