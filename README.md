# Leteo

Leteo is the Spanish form of Lethe, the river of forgetting in Greek myth. The dead drank
from it to forget, and Leteo helps a system forget the files it no longer needs.

Leteo is a disk-space cleaner for Arch Linux. It shows exactly what it will delete before
it deletes anything, and nothing that needs judgement is pre-selected. When it is done,
it reports two numbers: what it deleted and what space was actually freed. The two can
differ, for example when btrfs snapshots still hold the data.

**Status: early releases (`0.x`), published on
[GitHub](https://github.com/stevenyepes/leteo/releases).** Leteo scans one
Volume at a time and sorts what it finds into Build artifacts, Package caches,
Containers, System & apps, and Large files & games. You pick Items, review the Plan with
every command or path it will run, and start a Run. Steps that need root go through the polkit
`leteo-helper`, which runs only a closed list of operations. Each Run ends with a
Reconciliation and can check for snapper snapshots that still hold the freed space.
Leteo can also list and prune snapper snapshots, move a VM image or a large file to
another disk, and show past Runs and the helper's audit log in History. It does not yet
have a command-line interface, scheduled scans or undo; a Run's deletions are final
(a Move deletes its source only after the copy is verified).
It is built for Arch Linux only. ZFS datasets and multi-device bcachefs have no UUID,
so Leteo does not list them as Volumes yet.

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

## Installation

`leteo-bin` is not on the AUR yet. Its recipe is in
[`packaging/aur/leteo-bin/`](packaging/aur/leteo-bin/) and repackages the `.deb` attached
to a [GitHub Release](https://github.com/stevenyepes/leteo/releases). To build and install
it, with `base-devel` installed, run this from a clone of this repository. It builds in a
temporary directory:

```sh
dir=$(mktemp -d) && cp packaging/aur/leteo-bin/PKGBUILD "$dir" && (cd "$dir" && makepkg -si)
```

The release's AppImage also runs, but its Steps that need root don't: they need the
installed package's helper.

To run Leteo from source instead, use the commands below.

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
