#!/usr/bin/env bash
set -euo pipefail
#
# The gate, runnable in one command. This is the SINGLE SOURCE OF TRUTH for
# "did my change pass CI's checks": pr-checks.yml runs this exact script, the
# pre-push hook runs it, and so should you (and any agent) before pushing.
# Adapted from Demeteo's scripts/checks.sh.
#
# Usage:
#   scripts/checks.sh                    # every gate, including commitlint
#   scripts/checks.sh --skip-commitlint  # every gate except commitlint
#   scripts/checks.sh frontend           # tsc, biome, vitest, versions — no Rust
#   scripts/checks.sh rust               # fmt, clippy, tests, doc, core purity, versions
#   npm run checks                       # = no argument
#   npm run checks:code                  # = --skip-commitlint
#   CHECKS_BASE=origin/main ...          # commit range base for commitlint
#
# ## Absent is not green
#
# A gate that cannot run must fail, not pass. npm's package runner resolves a
# name it cannot find locally by fetching it from the registry, so on a
# checkout with no node_modules it would run an unpinned tool nobody chose.
# Hence: no package runner, node_modules/.bin invoked by path, and a preflight
# that runs before any gate so an incomplete toolchain is named, not skipped.
# The commitlint range base is resolved there too: a shallow clone or a remote
# not called `origin` fails the run rather than quietly linting nothing. Skip
# commitlint on purpose with `--skip-commitlint`, and the closing line says so.
#
# `checks:code` exists for branches mid-run inside Demeteo: there every commit
# in `origin/main..HEAD` is orchestrator plumbing that the finalize step squashes
# away, so linting that range judges messages nobody can fix. The pre-push hook
# and CI keep the full gate.
#
# `frontend` and `rust` are the two toolchains, one per CI job, so a type error
# and a clippy lint report separately. Neither runs commitlint — that lives in
# lint-commits.yml on CI, and in the no-argument form here. The version check
# runs in both, because either job alone must catch a drifted version. They are
# alternatives, so passing both is an error rather than a run of neither.
#
# scripts/checks.test.mjs probes this script's own control flow (arguments, the
# missing base, the closing line) against stub tools, in the frontend half.
#
# Fails fast on the first failing gate with a nonzero exit.

# Always operate from the repo root regardless of where we're invoked.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

step() { printf '\n\033[1;34m==>\033[0m %s\n' "$1"; }

SKIP_COMMITLINT=0
RUN_FRONTEND=1
RUN_RUST=1
PARTS=0
for arg in "$@"; do
  case "$arg" in
    --skip-commitlint) SKIP_COMMITLINT=1 ;;
    frontend) RUN_RUST=0; SKIP_COMMITLINT=1; PARTS=$((PARTS + 1)) ;;
    rust) RUN_FRONTEND=0; SKIP_COMMITLINT=1; PARTS=$((PARTS + 1)) ;;
    *) printf 'unknown argument: %s\n' "$arg" >&2; exit 2 ;;
  esac
done
if [ "$PARTS" -gt 1 ]; then
  printf "pass only one of 'frontend' or 'rust'; no argument runs both\n" >&2
  exit 2
fi

BIN="$ROOT/node_modules/.bin"
MISSING=""

# `-e` rather than `-x`: on Windows npm writes the extensionless sh shim that
# bash runs here alongside the .cmd, and Git Bash does not report it executable.
need_node_bin() { [ -e "$BIN/$1" ] || MISSING="${MISSING}  - node_modules/.bin/$1 — run 'npm ci'"$'\n'; }
need_host_bin() { command -v "$1" >/dev/null 2>&1 || MISSING="${MISSING}  - $1 — not on PATH ($2)"$'\n'; }
need_cargo_component() {
  cargo "$1" --version >/dev/null 2>&1 || MISSING="${MISSING}  - cargo $1 — run 'rustup component add $2'"$'\n'
}

step "Toolchain preflight"
# The version check is a Node script, so both parts need node.
need_host_bin node "install Node.js"
if [ "$RUN_FRONTEND" = "1" ]; then
  need_node_bin tsc
  need_node_bin biome
  need_node_bin vitest
fi
if [ "$RUN_RUST" = "1" ]; then
  need_host_bin cargo "install Rust via rustup"
  if command -v cargo >/dev/null 2>&1; then
    need_cargo_component fmt rustfmt
    need_cargo_component clippy clippy
  fi
fi
if [ "$SKIP_COMMITLINT" != "1" ]; then
  need_host_bin git "install Git"
  need_node_bin commitlint
  BASE="${CHECKS_BASE:-origin/main}"
  if command -v git >/dev/null 2>&1 && ! git rev-parse --verify --quiet "$BASE^{commit}" >/dev/null; then
    MISSING="${MISSING}  - commitlint base $BASE — not found; run 'git fetch origin main',"
    MISSING="${MISSING} set CHECKS_BASE to a ref that exists, or run 'npm run checks:code'"
    MISSING="${MISSING} to skip commitlint deliberately"$'\n'
  fi
fi

if [ -n "$MISSING" ]; then
  printf '\n\033[1;31m✖ preflight failed — no gate ran, so nothing was checked\033[0m\n' >&2
  printf '%s' "$MISSING" >&2
  exit 1
fi

if [ "$RUN_FRONTEND" = "1" ]; then

step "TypeScript type-check (tsc --noEmit)"
"$BIN/tsc" --noEmit

step "Frontend lint (biome check)"
# The IPC rule's probes first: they plant raw Tauri imports in a scratch copy of
# the project, so an override whose globs stopped reaching src/ fails here.
node --test scripts/check-ipc-rule.test.mjs
"$BIN/biome" check .

step "Frontend tests (vitest run)"
"$BIN/vitest" run

step "Gate self-test (scripts/checks.test.mjs)"
node --test scripts/checks.test.mjs

# check-bundle.sh itself only runs in build.yml, on packages the bundler really
# built, which no PR does. Its probe runs it against stub dpkg-deb and rpm here,
# so a bundle check that has stopped failing closed fails the gate instead.
step "Bundle check self-test (scripts/check-bundle.test.mjs)"
node --test scripts/check-bundle.test.mjs

# makepkg is not on CI, so the leteo-bin PKGBUILD is never built here. Its probe
# sources it in bash and runs package() against a fake deb payload instead, so a
# recipe whose fields or install list drifted fails the gate.
step "Packaging self-test (scripts/aur-bump.test.mjs)"
node --test scripts/aur-bump.test.mjs

fi

if [ "$RUN_RUST" = "1" ]; then

step "Rust format check (cargo fmt --all -- --check)"
cargo fmt --all -- --check

step "Rust clippy (--workspace --all-targets -D warnings)"
cargo clippy --workspace --all-targets -- -D warnings

step "Rust tests (cargo test --workspace)"
cargo test --workspace

# Clippy does not evaluate rustdoc lints, so the root Cargo.toml's denied
# broken_intra_doc_links only fires here. --no-deps: only our crates' docs.
step "Rust docs (cargo doc --no-deps --workspace, -D warnings)"
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --workspace

# leteo-core is the pure domain: no I/O, no async runtime. Adapters that touch
# the outside world live in src-tauri (or a future crate) behind core's ports.
# Nothing in the compiler stops an import or a dependency, so the script checks
# the crate's source (comments and strings blanked) and its Cargo.toml against
# a dependency allowlist. Its own tests run first: they plant each spelling it
# must catch in a scratch copy, so a gate that has gone blind fails here too.
step "Core purity (scripts/check-core-purity.mjs)"
node --test scripts/check-core-purity.test.mjs
node scripts/check-core-purity.mjs crates/leteo-core

fi

step "Version agreement (scripts/check-versions.mjs)"
node scripts/check-versions.mjs

if [ "$SKIP_COMMITLINT" = "1" ]; then
  step "Commitlint — skipped (requested)"
else
  # $BASE was resolved in the preflight.
  step "Commitlint ($BASE..HEAD)"
  "$BIN/commitlint" --from "$BASE" --to HEAD --config .commitlintrc.json
fi

# Green only for what ran: a partial run names what it left out.
NOT_RUN=""
[ "$RUN_FRONTEND" = "1" ] || NOT_RUN="frontend half and "
[ "$RUN_RUST" = "1" ] || NOT_RUN="rust half and "
[ "$SKIP_COMMITLINT" = "1" ] && NOT_RUN="${NOT_RUN}commitlint"
if [ -n "$NOT_RUN" ]; then
  printf '\n\033[1;32m✔ all checks passed\033[0m (%s not run)\n' "$NOT_RUN"
else
  printf '\n\033[1;32m✔ all checks passed\033[0m\n'
fi
