# Leteo

Leteo is the Spanish form of Lethe, the river of forgetting in Greek myth. The dead drank
from it to forget, and Leteo helps a system forget the files it no longer needs.

Leteo is a disk-space cleaner for Arch Linux. It shows exactly what it will delete before
it deletes anything, and nothing that needs judgement is pre-selected. When it is done,
it reports two numbers: what it deleted and what space was actually freed. The two can
differ, for example when btrfs snapshots still hold the data.

**Status: scaffold.** This repo holds the app shell, the design system and the build and
release tooling. It does not scan or delete anything yet.

Source: <https://github.com/stevenyepes/leteo>

## Prerequisites

- **Rust**, installed with [rustup](https://rustup.rs). `rust-toolchain.toml` pins the
  version, and rustup installs it on first use.
- **Node 24** or newer, with npm.
- **`webkit2gtk-4.1`** and the other Tauri Linux dependencies. On Arch:

  ```sh
  sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl \
    appmenu-gtk-module libappindicator-gtk3 librsvg
  ```

  For other distributions, see the
  [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

## Commands

```sh
npm install         # install dependencies and point git at .githooks/
npm run tauri dev   # run the app with hot reload
npm run checks      # type-check, lint, tests, fmt, clippy, versions, commit messages
```

`npm run checks` is the same gate CI and the pre-push hook run. Run it before you push.

## Further reading

- [`AGENTS.md`](AGENTS.md): rules for coding agents working in this repo.
- [`CONTRIBUTING.md`](CONTRIBUTING.md): the PR flow and the commit message spec.
- [`docs/`](docs/): the [architecture](docs/ARCHITECTURE.md), the
  [design reference](docs/DESIGN.md), the [decisions log](docs/DECISIONS.md) and the
  [open questions](docs/OPEN_QUESTIONS.md).

## Licence

Leteo is released under the [MIT licence](LICENSE).

The bundled fonts (Inter, Outfit and Fira Code) are licensed under the SIL Open Font
License 1.1. The licence text ships with them in
[`src/assets/fonts/OFL.txt`](src/assets/fonts/OFL.txt).

Smoke-tested by a Hub-started Demeteo runner run.
