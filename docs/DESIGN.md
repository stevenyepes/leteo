# Design

Leteo uses the Demeteo design system: dark only, glass panels on a near-black
background, colour by meaning, and a mono face for anything a machine produced.
This document is the reference for how that system is applied here.

## Source of truth

The design canvas is the source of truth:
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>

The canvas needs a browser. Its three artboards (Overview, Build artifacts, Run &
results) are copied verbatim into [docs/design/](design/README.md), which also
explains how to read them. Use those copies when the canvas can't be opened. Every
measurement below was read off those copies. The screens and states the canvas does
not draw are drawn in-repo in the same folder, marked as such, until the canvas draws
them.

**If this doc and the canvas disagree, the canvas wins.** Fix this doc (and
`src/styles/tokens.css`) to match, and record the change under
[Departures from the canvas](#departures-from-the-canvas) if the code still
differs.

## Rules

- `src/styles/tokens.css` is the only file under `src/` that holds a hex colour.
  Everything else reads tokens through `var(--…)`.
- Components colour by meaning: use a `--tone-*` token, not an `--accent-*` one,
  whenever the colour says something. `app.css` never reads `--accent-*` or
  `--slate-*` directly.
- Radii come from `--radius-*`, never from a `--space-*` step.
- No `style=` props for colour, font or spacing. Icons are inline SVG in
  `src/components/icons.tsx` and draw with `currentColor`.
- Cards and panels use the `.glass-panel` surface: `--bg-panel`, a hairline
  `--border-glass`, `--radius-panel` and a 12px backdrop blur.

## Tokens

Every custom property defined in `src/styles/tokens.css`, in file order.
"Copied" means copied from Demeteo `src/App.css` (`:root` and `@theme`); "added"
means Leteo defines it and Demeteo does not; "measured" means the value is a
literal on the canvas, named by artboard (`docs/design/<artboard>.dc.html`) and
element.

| Token | Value | Source |
|---|---|---|
| `--bg-app` | `#08090c` | copied from Demeteo `src/App.css` |
| `--bg-sidebar` | `#0d0f14` | copied from Demeteo `src/App.css` |
| `--bg-well` | `#050608` | copied from Demeteo `src/App.css` |
| `--bg-panel` | `rgba(18, 22, 30, 0.92)` | copied from Demeteo `src/App.css`; also the Volume picker fill on `overview` |
| `--bg-panel-hover` | `rgba(28, 34, 46, 0.85)` | copied from Demeteo `src/App.css` |
| `--bg-input` | `rgba(10, 12, 16, 0.6)` | copied from Demeteo `src/App.css` |
| `--border-glass` | `rgba(255, 255, 255, 0.05)` | copied from Demeteo `src/App.css` |
| `--border-glass-focus` | `rgba(139, 92, 246, 0.4)` | copied from Demeteo `src/App.css` |
| `--border-hairline` | `rgba(255, 255, 255, 0.06)` | measured: `overview`, Volume picker `border` |
| `--border-control` | `rgba(255, 255, 255, 0.1)` | measured: `overview`, Rescan button `border` |
| `--radius-item` | `8px` | measured: `overview`, rail entry `border-radius` |
| `--radius-control` | `9px` | measured: `overview`, header buttons `border-radius` |
| `--radius-field` | `10px` | measured: `overview`, Volume picker `border-radius` |
| `--radius-panel` | `12px` | copied from Demeteo `src/App.css`; matches the `overview` panels |
| `--accent-violet` | `#8b5cf6` | copied from Demeteo `src/App.css` (Demeteo's `--accent-purple`) |
| `--accent-violet-glow` | `rgba(139, 92, 246, 0.25)` | copied from Demeteo `src/App.css` (Demeteo's `--accent-purple-glow`) |
| `--accent-cyan` | `#06b6d4` | copied from Demeteo `src/App.css` |
| `--accent-cyan-glow` | `rgba(6, 182, 212, 0.25)` | copied from Demeteo `src/App.css` |
| `--accent-emerald` | `#10b981` | copied from Demeteo `src/App.css` |
| `--accent-emerald-glow` | `rgba(16, 185, 129, 0.2)` | copied from Demeteo `src/App.css` |
| `--accent-emerald-halo` | `rgba(16, 185, 129, 0.6)` | measured: `overview`, Volume dot `box-shadow: 0 0 8px` |
| `--accent-ruby` | `#ef4444` | copied from Demeteo `src/App.css` |
| `--accent-ruby-glow` | `rgba(239, 68, 68, 0.2)` | copied from Demeteo `src/App.css` |
| `--accent-violet-200` | `#ddd6fe` | measured: `overview`, selected rail entry text |
| `--accent-violet-300` | `#c4b5fd` | measured: `overview`, brand mark stroke and link colour |
| `--accent-violet-600` | `#7c3aed` | measured: `overview`, Review plan fill |
| `--accent-violet-tint` | `rgba(139, 92, 246, 0.1)` | measured: `overview`, selected rail entry background |
| `--accent-violet-wash` | `rgba(139, 92, 246, 0.15)` | measured: `overview`, brand tile background |
| `--accent-violet-halo` | `rgba(139, 92, 246, 0.35)` | measured: `overview`, Review plan `box-shadow` |
| `--accent-violet-ring` | `rgba(139, 92, 246, 0.7)` | measured: `overview`, `:focus-visible` outline in the artboard's `<style>` |
| `--accent-amber` | `#f59e0b` | added (Tailwind amber-500); matches the Snapshots dot on `overview` |
| `--accent-amber-400` | `#fbbf24` | measured: `overview`, amber text ("Needs your call" figure) |
| `--accent-amber-glow` | `rgba(245, 158, 11, 0.1)` | measured: `run-results`, amber badge fill |
| `--slate-300` | `#cbd5e1` | added (Tailwind slate-300); matches the `sudo` badge text on `overview` |
| `--slate-400` | `#94a3b8` | added (Tailwind slate-400); matches the section labels on `overview` |
| `--tone-safe` | `var(--accent-emerald)` | added |
| `--tone-safe-halo` | `var(--accent-emerald-halo)` | added |
| `--tone-decision` | `var(--accent-amber)` | added |
| `--tone-primary` | `var(--accent-violet)` | added |
| `--tone-primary-glow` | `var(--accent-violet-glow)` | added |
| `--tone-hint` | `var(--accent-cyan)` | added |
| `--tone-error` | `var(--accent-ruby)` | added |
| `--tone-inert` | `var(--text-muted)` | added; `run-results` draws "queued" in `#6b7280` |
| `--tone-label` | `var(--slate-400)` | added |
| `--tone-selected` | `var(--accent-violet-tint)` | added |
| `--tone-selected-text` | `var(--accent-violet-200)` | added |
| `--tone-primary-fill` | `var(--accent-violet-600)` | added |
| `--tone-primary-halo` | `var(--accent-violet-halo)` | added |
| `--tone-focus` | `var(--accent-violet-ring)` | added |
| `--tone-decision-text` | `var(--accent-amber-400)` | added |
| `--tone-brand` | `var(--accent-violet-300)` | added |
| `--tone-brand-fill` | `var(--accent-violet-wash)` | added |
| `--tone-brand-edge` | `var(--border-glass-focus)` | added; matches the brand tile `border` on `overview` (`rgba(139,92,246,0.4)`) |
| `--text-primary` | `#f3f4f6` | copied from Demeteo `src/App.css` |
| `--text-secondary` | `#9ca3af` | copied from Demeteo `src/App.css` |
| `--text-muted` | `#6b7280` | copied from Demeteo `src/App.css` |
| `--text-dark` | `#1f2937` | copied from Demeteo `src/App.css` |
| `--text-control` | `#d1d5db` | measured: `overview`, Rescan button text |
| `--text-on-primary` | `#ffffff` | measured: `overview`, Review plan text |
| `--font-heading` | `"Outfit", sans-serif` | copied from Demeteo `src/App.css` |
| `--font-sans` | `"Inter", -apple-system, sans-serif` | copied from Demeteo `src/App.css` (`@theme`; Demeteo's `:root` calls it `--font-ui`) |
| `--font-mono` | `"Fira Code", "JetBrains Mono", monospace` | copied from Demeteo `src/App.css` |
| `--transition-fast` | `0.15s ease` | copied from Demeteo `src/App.css` |
| `--transition-normal` | `0.25s cubic-bezier(0.4, 0, 0.2, 1)` | copied from Demeteo `src/App.css` |
| `--transition-spring` | `0.35s cubic-bezier(0.34, 1.56, 0.64, 1)` | copied from Demeteo `src/App.css` |
| `--transition-smooth` | `0.4s cubic-bezier(0.16, 1, 0.3, 1)` | copied from Demeteo `src/App.css` |
| `--rail-width` | `232px` | measured: `overview`, `<nav>` `width` |
| `--brand-tile-size` | `30px` | measured: `overview`, brand tile `width` and `height` |
| `--header-height` | `102px` | derived, not drawn: `overview` `<header>` padding 22px + heading column (36px title + 4px gap + 18px meta line, at line-height 1.5) + 22px = 102px; the heading column, not the 40px controls, is the tallest child; used as `min-height` |
| `--control-height` | `40px` | measured: `overview`, header buttons `height` |
| `--rail-item-pad-y` | `9px` | measured: `overview`, rail entry `padding: 9px 10px` |
| `--space-1` | `4px` | measured: `overview`, rail entry `gap` |
| `--space-1-5` | `6px` | measured: `overview`, Capacity figure `gap` |
| `--space-2` | `8px` | measured: `overview`, Volume label `padding-bottom` |
| `--space-2-5` | `10px` | measured: `overview`, rail entry padding-x and icon gap, Volume picker `padding` |
| `--space-3` | `12px` | measured: `overview`, category heading `gap` |
| `--space-3-5` | `14px` | measured: `overview`, rail `padding: 20px 14px`, Rescan `padding: 0 14px` |
| `--space-4` | `16px` | measured: `overview`, header `gap`, Review plan `padding: 0 16px` |
| `--space-5` | `20px` | measured: `overview`, rail padding-top, body `gap` |
| `--space-5-5` | `22px` | measured: `overview`, header padding-y, brand block padding-bottom |
| `--space-6` | `24px` | measured: `overview`, body padding-y, Capacity grid `gap` |
| `--space-8` | `32px` | measured: `overview`, header and body padding-x |
| `--text-2xs` | `10px` | measured: `overview`, section labels and the "Volume" label |
| `--text-xs` | `11px` | measured: `overview`, Volume picker second line |
| `--text-sm` | `12px` | measured: `overview`, header meta line, Volume picker first line |
| `--text-md` | `13px` | measured: `overview`, "Inspect snapshots" link |
| `--text-base` | `14px` | measured: `overview`, rail entries and buttons (body size) |
| `--text-lg` | `16px` | measured: `overview`, "What can go" heading |
| `--text-xl` | `18px` | measured: `overview`, wordmark |
| `--text-2xl` | `24px` | measured: `overview`, page title `<h1>` |
| `--text-3xl` | `32px` | measured: `overview`, Capacity figures |
| `--tracking-label` | `0.14em` | measured: `overview`, section labels and the "Volume" label |
| `--tracking-wordmark` | `0.01em` | measured: `overview`, wordmark `letter-spacing` |

Amber and slate-300/400 are added because Demeteo takes them from Tailwind's
default palette, not from a token; they are pinned to the Tailwind values the
canvas draws. Tailwind slate-500 is not defined: the canvas never draws it.

## Semantic colours

Six colours, each with one meaning. Leteo's meanings differ from Demeteo's (where
cyan marks selection and emerald marks running agents); here selection is violet.

| Colour | Meaning | Token |
|---|---|---|
| Emerald | Safe: regenerates on its own | `--tone-safe` |
| Amber | The user's decision, or a gated step | `--tone-decision` (text: `--tone-decision-text`) |
| Violet | Primary action and selection | `--tone-primary` (fill: `--tone-primary-fill`, selection: `--tone-selected`) |
| Cyan | Hints and live output | `--tone-hint` |
| Ruby | Errors and stop | `--tone-error` |
| Slate | Queued or inert | `--tone-inert` |

Ruby is the only red. Never use a raw red. Keyboard focus is a 2px
`--tone-focus` outline, offset 2px, on every focusable control.

## Type

Fonts are named by role, not by face.

| Role | Token | Face | Used for |
|---|---|---|---|
| Headings | `--font-heading` | Outfit | Screen titles, panel headings, empty-state titles, the wordmark |
| UI | `--font-sans` | Inter | Body text, buttons, rail entries, hints |
| Machine values | `--font-mono` | Fira Code | Paths, sizes, commands and statuses, the app version, Volume names, and small section labels |

Small section labels (`.label`) are uppercase mono at `--text-2xs` (10px), weight
400, tracked at `--tracking-label` (0.14em), in `--tone-label`. Anything a machine
produced uses `.mono`.

## Screens

### Rail

The rail (`src/nav.ts`, `src/components/Rail.tsx`) sits on `--bg-sidebar` at
`--rail-width`. At the top sits the brand: a 16px brand mark (`--tone-brand`) centred
in a `--brand-tile-size` tile with a `--tone-brand-fill` background, a 1px
`--tone-brand-edge` border and `--radius-control` corners, then the wordmark. Under
it the rail lists eight entries, in this order, each with an inline SVG icon:

1. Overview
2. Build artifacts
3. Package caches
4. Containers
5. Snapshots
6. Large files & games
7. System & apps
8. History

The artboards drawn in-repo show the 8-entry design rail with System & apps after
Containers (D14); the built rail places it before History.

Entries are Inter at `--text-base`, weight 400, in `--text-secondary`. The selected
entry has a violet tint background (`--tone-selected`), `--tone-selected-text`
(violet-200) text, weight 500, a leading violet bar, and `aria-current="page"`.

The list is one tab stop (roving tabindex): only the selected entry, or the last
focused one, has `tabIndex` 0. ArrowDown and ArrowUp move focus to the next or
previous entry, wrapping at both ends; Home and End jump to the first and last.
Arrows only move focus; Enter or Space selects the focused entry. Focus shows the
`--tone-focus` ring.

At the bottom of the rail sits the **Volume** section: a "Volume" label and the
Volume picker (`src/components/VolumePicker.tsx`). The picker shows the selected
Volume's name in mono, an optional second line, an emerald dot with an 8px
`--tone-safe-halo` glow and up/down
chevrons. Volume detection does not exist yet, so the app passes an empty list and
the picker shows its empty state: a disabled button, named "Volume", reading
"No Volume detected", with no dot and no second line. It also stays disabled while
it has no menu to open.

### Overview

The landing screen and the only one built so far. The page header shows the title
"Overview" in Outfit at `--text-2xl`, and under it a mono meta line with the app
version, read from the backend through `getAppInfo()`; if there is no backend the
version is left blank rather than guessed. On the right the header holds the two
scan actions, both disabled with the reason in a tooltip and in their accessible
description:

- **Rescan** (secondary, outlined): "No Volume detected yet, so there is nothing to
  scan."
- **Review plan** (primary, violet fill with a halo): "Nothing is selected yet. Scan
  a Volume and choose Items to build a Plan."

Below the header a two-column grid of glass panels holds a wide "Volumes" panel
and a narrower "Summary" panel. Nothing has been scanned yet, so both show their
empty state: "No scan yet", a hint, and in Volumes a disabled violet "Scan" button.
There is no sample data: no sizes, paths or counts.

### Other rail entries

Build artifacts, Package caches, Containers, Snapshots, Large files & games,
System & apps and History are not built yet. Selecting one shows its title in the
header (with no actions) and one inert panel reading "Coming soon" with a cyan
hint. Build artifacts is meant to list build output that regenerates on its own
(emerald) apart from anything that needs the user's judgement (amber), which is
never pre-selected.

Every drawn screen shares the Build artifacts table: a toggle, the Item's path or
name, its exact command, an owner or kind badge, a share-of-total bar and a size,
beside a "Selected" panel, a "Will run" preview and "Update plan". An amber row has
an amber edge and an amber-bordered box, and never starts ticked. An emerald row
starts ticked only if it is orphaned or stale (D16). Select all ticks emerald rows
only. A gated row carries an amber lock on its badge, and a slate dashed lock in
place of the box marks a protected Item. One row on each artboard is drawn with its
keyboard focus ring, and a key legend sits under each table.

**Package caches.** Drawn in `docs/design/package-caches.dc.html`, not built. It
lists user-global tool caches (cargo registry and git, npm, pnpm, yarn, bun, uv,
pip, Go, Gradle, Maven and NuGet), each with its own command, such as
`npm cache clean --force` or `go clean -modcache` (emerald). The pacman cache is a
gated row through `paccache-trim`, shown as `paccache -rk1 && paccache -ruk0`, and
the AUR caches are paths (`~/.cache/paru/clone`, `~/.cache/yay`). Toolchains that no
project pins are flagged "no project pins this" (D15), and like the Maven repository,
which can hold artifacts no remote has, they stay amber. A Go build cache marked
"built 2 days ago" shows an emerald row left unticked because it is not stale.

**Containers.** Drawn in `docs/design/containers.dc.html`, not built. Docker and
Podman are separate kinds, and each row has its own prune: images and build cache
(emerald), stopped containers and volumes (amber, because they hold data). A system
Docker daemon whose socket is root-only shows one gated row, `docker system prune
-a -f` through `docker-prune` (D12). libvirt VM images are amber; a root-owned one in
`/var/lib/libvirt/images` shows as permission denied, with the `sudo virsh` command
for the user to run. Loose VM images that libvirt does not manage belong to Large
files & games.

**System & apps.** Drawn in `docs/design/system-apps.dc.html`, not built; it is the
rail entry D14 added, drawn with a monitor icon. A "Needs admin rights" section
holds the journal (`journalctl --vacuum-size=500M`), coredumps, orphan packages (the
`pacman -Qdtq` list as a `pacman -Rns` command) and unused Flatpak runtimes, each a
gated Step through its helper op (amber). A "Your account" section holds
thumbnails, `~/.cache` entries, JetBrains, VS Code and browser caches (emerald),
plus Trash and caches of IDE versions no longer installed (amber). A root-owned
Item under `$HOME` shows as permission denied, with the command and a Copy button
(cyan).

**Snapshots.** Drawn in `docs/design/snapshots.dc.html` (btrfs quotas on) and
`docs/design/snapshots-no-quotas.dc.html` (quotas off), not built. A snapper config
switcher sits above a table of number, type, date, cleanup algorithm, description
and path. With quotas already on, the size column shows each snapshot's exclusive
size; with quotas off it shows "—", candidates are marked "may pin this", and the
panel shows the not-yet-returned total (D18). Leteo never offers to enable quotas.
Every snapshot is amber and picked one by one, so Select all is disabled.
Snapshot 0, the running snapshot and the default are protected. Pruning is a gated
Step, `snapper -c root delete 412-418` through `snapper-delete`.

**Large files & games.** Drawn in `docs/design/large-files-games.dc.html`, not
built. Steam games show library, size and last played, with no checkbox: "Move in
Steam" opens `steam://nav/games/details/<appid>` and "Uninstall in Steam" opens
`steam://uninstall/<appid>`, and Leteo never edits Steam's files (D17). Steam has
no documented move URL, so the Move target is the game's Library page, with a cyan
hint to use Properties → Installed Files; it has not been checked against a Steam
client. Below sit Proton prefixes (amber), shader caches (emerald), VM images, AI
models from Hugging Face, Ollama and LM Studio, and the largest unclaimed files, all
amber. VM images and unclaimed files offer "Move…", which opens a target-Volume
picker with a free-space check (emerald when it fits, ruby when it doesn't); the
copy-verify-remove Step is a Gate.

### Run

The Run screen is not in the rail. It will be reached from **Review plan**; on the
canvas's Run artboard the highlighted rail entry is History. It is meant to show the
exact command or path of each Step before it runs, stream live output (cyan), flag
polkit-gated Steps (amber) and errors (ruby), mark queued Steps inert, and report
what was deleted separately from the space actually freed.

### States

Drawn in `docs/design/states.dc.html`, not built, on the Package caches screen;
every screen uses them. First run shows "No Scan yet", a Volume
picker and a violet "Scan" button. Scanning shows files, bytes and the current path
as live output (cyan), with a Cancel button (ruby). Empty says nothing is
reclaimable, and error shows the failing command and its output (ruby). Stale data
shows the Scan's age in a hint (cyan) and dims the rows until a Rescan. The row
states are permission denied (the Item, the command for the user to run and Copy
only), protected (a slate lock, not selectable, with the reason) and "built N days
ago" on an emerald row left unticked because it is not stale (D16).

## Departures from the canvas

Where the app knowingly differs from the canvas:

1. **An eighth rail entry, System & apps** (journal, coredumps, thumbnails, Trash,
   `~/.cache`, editor and browser caches), placed before History. Its icon is
   original, not taken from the canvas.
2. **No "Run & results" rail entry.** The Run screen will be reached from Review
   plan; on the Run artboard History is the highlighted entry.
3. **The Volume picker shows an empty, disabled state** ("No Volume detected") until
   volume detection lands: no status dot, no detail line.
4. **Rail entries carry no size or status trailer.** The canvas draws sizes and an
   amber dot on Snapshots; that is scan output, which does not exist yet.
5. **Header actions are disabled, and Review plan has no size badge.** The Overview
   header shows the app version in its meta line instead of the canvas's
   `last scan …` line (the canvas draws no version).
6. **The selected rail entry has a leading violet bar.** The canvas draws only the
   tint, the text colour and the weight.
7. **The Overview body** is still the scaffold's empty Volumes and Summary panels,
   not the canvas's Capacity panel, snapshot notice and category grid.
8. **Plain CSS instead of Tailwind.** The canvas, like Demeteo, is styled with
   Tailwind; Leteo uses plain CSS on custom properties (`tokens.css`, `fonts.css`,
   `app.css`) because Tailwind is not in the approved dependency set (D2).
9. **Fonts bundled as files** (D3). The canvas loads Google Fonts in its
   `<helmet>`; Leteo never loads fonts from a CDN.
10. **`--header-height` is derived** (102px, used as `min-height`), not a canvas
    literal. It comes from the heading stack at the app's line-height 1.5:
    22 + 36 (24px title) + 4 (gap) + 18 (12px meta line) + 22. The canvas, at
    `line-height: normal`, comes to about 92px. The meta line is always reserved
    (a hidden non-breaking space until the version loads), so the header does not
    shift on first load. The 10px difference comes from the line-height (12).
11. **"Slate" (inert) is drawn in gray-500 `#6b7280`** (`--text-muted`), as the
    canvas draws "queued", not in Tailwind slate-500. The role keeps its "Slate"
    name.
12. **The body line-height is 1.5**, where the canvas uses `normal` (about 1.2 for
    Inter). Every line of text is taller than drawn: a rail entry is about 39px
    (21px line + 18px padding) against the canvas's 35px, and the header is 102px
    against about 92px (see 10).
13. **Orphan packages are removed with `pacman -Rn`**, not the canvas's `-Rns`, so
    only the listed packages go (D32).

## Fonts

The `.woff2` files in `src/assets/fonts/` were copied from Demeteo
`ds-bundle/fonts/`, which took them from Fontsource. They are latin subsets:

- Outfit 400, 500, 600, 700
- Inter 400, 500, 600, 700
- Fira Code 400, 500

`src/styles/fonts.css` declares them with hand-written `@font-face` rules. Nothing is
loaded from a CDN; the CSP allows only `font-src 'self'`.

All three families are licensed under the SIL Open Font License 1.1. The licence
text and copyright notices are in `src/assets/fonts/OFL.txt`.

## App icon

The app icon (`src-tauri/icons/icon.svg`, and the PNGs generated from it) is a
**placeholder**: three violet waves for the river Lethe on the app background.
Replace it with a designed mark before a public release.
