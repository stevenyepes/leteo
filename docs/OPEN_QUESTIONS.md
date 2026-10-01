# Open questions

Questions that have to be answered before the feature that depends on them is
built. When one is settled, record the answer in [DECISIONS.md](DECISIONS.md) and
remove the section here.

## 1. Scanner implementation

**Question.** How does Leteo walk the disk and size what it finds?

**Options.**

- An in-process walker in Rust (a `walkdir`-style traversal). Leteo controls
  every step: it can stream progress, cancel, and type its errors.
- Shelling out to `du` or `ncdu` and parsing the output. These tools are fast and
  proven, but they become an external dependency, and the output has to be parsed.

Either way the scanner must stay on one filesystem (the `-xdev` behaviour) and
must never follow symlinks.

**What would decide it.** A benchmark on a large real home directory and on a
btrfs root, comparing time and memory. Also: whether streaming progress and
cancelling work cleanly with a subprocess, and whether `-xdev` and no-follow can
be guaranteed and tested in each option.

## 2. Snapshot discovery: snapper vs. raw btrfs

**Question.** How does Leteo find the btrfs snapshots that can pin deleted data?

**Options.**

- Ask snapper (`snapper list`, or its D-Bus API). This gives snapshot numbers,
  descriptions and cleanup policy, but only on systems that use snapper.
- Read raw `btrfs subvolume list`. This works on any btrfs filesystem, but the
  output is lower level, gives no snapper metadata, and needs root.
- Use snapper when it is present and fall back to raw btrfs otherwise.

**What would decide it.** How common snapper is on the target distros (Arch,
CachyOS, openSUSE, Fedora), whether listing subvolumes can be done without a
privileged step, and whether the "space freed" figure needs snapper's metadata to
explain to the user why data is still pinned.

## 3. Privileged helper packaging

**Question.** How does the polkit-gated helper ship and get installed?

**Options.**

- A small separate helper binary run through `pkexec`, with a polkit action file
  (`/usr/share/polkit-1/actions/…policy`) installed by the deb, rpm and AUR
  packages.
- The main binary re-executed under `pkexec` with a restricted subcommand.
- A D-Bus system service activated on demand and authorised through polkit.

The AppImage cannot install a polkit action file, so it needs its own answer.

**What would decide it.** How small the root-side attack surface can be made,
what each bundle format can install (Tauri's deb and rpm can carry extra files,
the AppImage cannot), and whether privileged steps degrade cleanly when the
action file is missing. No sudo password is ever asked for, stored or piped in
any option.

## 4. AUR package

**Question.** Should Leteo ship an AUR package, and of what kind?

**Options.**

- A `leteo-bin` package that repackages the release AppImage, as Demeteo's
  PKGBUILD does. It is simple and fast to install, but it depends on published
  release assets.
- A source package that builds with cargo and npm. This is the AUR norm, but it
  is slow to build and needs the full toolchain on the user's machine.
- No AUR package for now.

**What would decide it.** Whether tagged builds publish downloadable release
assets (today they upload workflow artifacts only, see D7), whether the polkit
action file from question 3 needs a system install that only a native package can
do, and whether anyone will maintain the package.
