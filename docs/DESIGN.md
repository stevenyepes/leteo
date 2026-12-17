# Design

Leteo uses the Demeteo design system: dark only, glass panels on a near-black
background, colour by meaning, and a mono face for anything a machine produced.
This document is the reference for how that system is applied here.

## Source of truth

The design canvas is the source of truth:
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>. It is private to the maintainer;
contributors read its copies in [design/](design/README.md).

The canvas needs a browser. Its three artboards (Overview, Build artifacts, Run &
results) are copied verbatim into [docs/design/](design/README.md), which also
explains how to read them. Use those copies when the canvas can't be opened. Every
measurement below was read off those copies. The screens and states the canvas does
not draw are drawn in-repo in the same folder, marked as such, until the canvas draws
them: the review sheet, the dry run, the Run states, the Run's Reconciliation,
History, Settings, the category screens and the shared states (see
[Screens](#screens)). They are design only: nothing in the token table is measured
from them.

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
| `--accent-emerald-400` | `#34d399` | measured: `overview`, free Capacity figure |
| `--accent-emerald-tint` | `rgba(16, 185, 129, 0.1)` | measured: `overview`, safe badge fill |
| `--accent-emerald-wash` | `rgba(16, 185, 129, 0.18)` | measured: `overview`, free Capacity segment |
| `--accent-emerald-legend` | `rgba(16, 185, 129, 0.45)` | measured: `overview`, free legend marker |
| `--accent-ruby` | `#ef4444` | copied from Demeteo `src/App.css` |
| `--accent-ruby-glow` | `rgba(239, 68, 68, 0.2)` | copied from Demeteo `src/App.css` |
| `--accent-violet-200` | `#ddd6fe` | measured: `overview`, selected rail entry text |
| `--accent-violet-300` | `#c4b5fd` | measured: `overview`, brand mark stroke and link colour |
| `--accent-violet-600` | `#7c3aed` | measured: `overview`, Review plan fill |
| `--accent-violet-tint` | `rgba(139, 92, 246, 0.1)` | measured: `overview`, selected rail entry background |
| `--accent-violet-wash` | `rgba(139, 92, 246, 0.15)` | measured: `overview`, brand tile background |
| `--accent-violet-halo` | `rgba(139, 92, 246, 0.35)` | measured: `overview`, Review plan `box-shadow` |
| `--accent-violet-ring` | `rgba(139, 92, 246, 0.7)` | measured: `overview`, `:focus-visible` outline in the artboard's `<style>` |
| `--accent-violet-faint` | `rgba(139, 92, 246, 0.06)` | measured: `overview`, selected card fill |
| `--accent-amber` | `#f59e0b` | added (Tailwind amber-500); matches the Snapshots dot on `overview` |
| `--accent-amber-400` | `#fbbf24` | measured: `overview`, amber text ("Needs your call" figure) |
| `--accent-amber-200` | `#fde68a` | measured: `overview`, snapshot note title |
| `--accent-amber-glow` | `rgba(245, 158, 11, 0.1)` | measured: `run-results`, amber badge fill |
| `--accent-amber-wash` | `rgba(245, 158, 11, 0.08)` | measured: `overview`, snapshot note fill |
| `--accent-amber-edge` | `rgba(245, 158, 11, 0.25)` | measured: `overview`, snapshot note border |
| `--accent-amber-600` | `#d97706` | measured: `run-states`, Authenticate fill |
| `--accent-amber-ink` | `#1c1206` | measured: `run-states`, Authenticate text |
| `--accent-amber-line` | `rgba(245, 158, 11, 0.3)` | measured: `run-states`, Gate card border |
| `--accent-amber-faint` | `rgba(245, 158, 11, 0.06)` | measured: `run-states`, Gate card fill |
| `--accent-gray-700` | `#374151` | measured: `overview`, kept Capacity segment |
| `--accent-gray-600` | `#4b5563` | measured: `overview`, unselected toggle edge |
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
| `--tone-kept` | `var(--accent-gray-700)` | added; kept Capacity segment |
| `--tone-safe-bright` | `var(--accent-emerald-400)` | added; free Capacity figure |
| `--tone-safe-fill` | `var(--accent-emerald-tint)` | added; safe badge fill |
| `--tone-free-fill` | `var(--accent-emerald-wash)` | added; free Capacity segment |
| `--tone-free-legend` | `var(--accent-emerald-legend)` | added; free legend marker |
| `--tone-decision-fill` | `var(--accent-amber-glow)` | added; amber badge fill |
| `--tone-note-fill` | `var(--accent-amber-wash)` | added; snapshot note fill |
| `--tone-note-edge` | `var(--accent-amber-edge)` | added; snapshot note border |
| `--tone-note-title` | `var(--accent-amber-200)` | added; snapshot note title |
| `--tone-decision-strong` | `var(--accent-amber-600)` | added; Authenticate fill (D179) |
| `--tone-on-decision` | `var(--accent-amber-ink)` | added; Authenticate text (D179) |
| `--tone-decision-edge` | `var(--accent-amber-line)` | added; Gate card and Waiting on you pill border |
| `--tone-decision-card` | `var(--accent-amber-faint)` | added; Gate card fill |
| `--tone-card-selected` | `var(--accent-violet-faint)` | added; selected card fill |
| `--tone-toggle-edge` | `var(--accent-gray-600)` | added; unselected toggle edge |
| `--tone-tag-fill` | `var(--border-glass)` | added; the canvas's `sudo` tag fill, now slate tags |
| `--tone-tag-text` | `var(--slate-300)` | added; the canvas's `sudo` tag text, now slate tags |
| `--tone-surface` | `var(--bg-panel)` | added; panel fill |
| `--tone-surface-edge` | `var(--border-glass)` | added; panel border |
| `--tone-surface-hover` | `var(--bg-panel-hover)` | added; panel hover fill |
| `--tone-text` | `var(--text-primary)` | added; primary text |
| `--tone-subtle` | `var(--text-secondary)` | added; secondary text |
| `--tone-muted` | `var(--text-muted)` | added; muted text |
| `--tone-control` | `var(--text-control)` | added; outlined control text |
| `--tone-on-primary` | `var(--text-on-primary)` | added; primary button text |
| `--text-primary` | `#f3f4f6` | copied from Demeteo `src/App.css` |
| `--text-secondary` | `#9ca3af` | copied from Demeteo `src/App.css` |
| `--text-muted` | `#8b93a1` | added: Demeteo's `#6b7280` is 4.12:1 on `--bg-app`, under WCAG AA; this is 6.43:1, and 5.91:1 on `--bg-panel` (checked in `styles.test.ts`) |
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
| `--text-2xs` | `11px` | added: the canvas draws 10px. Uppercase mono labels and badges only, whose capitals stand taller than a 12px Inter x-height (checked in `styles.test.ts`) |
| `--text-xs` | `12px` | added: the canvas draws 11px; content text is never under 12px |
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

**Safety and privilege are two marks, never one colour.** A Category or Item keeps
its safety colour (emerald when it regenerates, amber when it is the user's call),
and a privileged clean adds an amber lock beside it: so the pacman cache is an
emerald "Safe · regenerates" badge with an amber lock, on its Overview card (the
**gated · admin** tag) and its Category row (the lock on the badge). Once it is a
Step, safety is settled and only privilege is left, so the review sheet and the
Run draw the gated Step amber (`gated · admin`, the Gate card). Privilege is named
one way everywhere: "gated" for the Step, "admin rights" and "polkit" for what it
asks; never "sudo", since Leteo never runs sudo.

## Type

Fonts are named by role, not by face.

| Role | Token | Face | Used for |
|---|---|---|---|
| Headings | `--font-heading` | Outfit | Screen titles, panel headings, empty-state titles, the wordmark |
| UI | `--font-sans` | Inter | Body text, buttons, rail entries, hints |
| Machine values | `--font-mono` | Fira Code | Paths, sizes, commands and statuses, the app version, Volume names, and small section labels |

Small section labels (`.label`) are uppercase mono at `--text-2xs` (11px), weight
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
Volume picker (`src/components/VolumePicker.tsx`). On start the app detects the
machine's Volumes through `listVolumes()` and selects the one holding `$HOME`, or
the first if none does (D40).

The picker is a button showing the selected Volume: an emerald dot with an 8px
`--tone-safe-halo` glow, two lines, and up/down chevrons. The first line is the
Volume's first mount point and its fs type in mono at `--text-sm`, such as
`/ · btrfs`. The second, at `--text-xs` in `--text-secondary`, is a small lock
when the Volume is LUKS-encrypted, then its used and free space in mono, such as
`1.2 TB used · 659 GB free`. Sizes are SI (base 1000) through `formatBytes()` in
`src/lib/format.ts`. The lock is drawn `aria-hidden` with a visually hidden
"LUKS", so assistive tech still hears it. The button's accessible name is the
"Volume" label followed by the shown text.

Enter, Space, ArrowDown or a click opens a listbox above the button, on
`--bg-sidebar` with a `--border-control` hairline, with one option per Volume drawn
like the button's two lines. Focus moves to the listbox with the shown Volume
active. ArrowDown and ArrowUp move the active option, wrapping at both ends; Home
and End jump to the first and last; Enter or Space selects it and closes the
listbox; Escape, or focus leaving it, closes it without changing the selection.
The active option takes the `--bg-panel-hover` fill and, with keyboard focus, the
`--tone-focus` ring. The selected option is violet like the selected rail entry:
`--tone-selected`, `--tone-selected-text` and a leading violet bar. The picker is
one tab stop, and the keys it handles never reach the rail's roving tabindex.

Without a Volume to show, the button is disabled, with no dot, no second line and
no listbox, and reads one of:

- "Detecting Volumes…" (`--tone-inert`) while detection runs;
- "Volume detection failed" (`--tone-error`, ruby) when it fails. The rest of the
  app carries on;
- "No Volume detected" (`--tone-inert`) when it finds none.

When detection fails, two things sit under the button. The first is the reason, as
the backend reported it (say `lsblk exited with status 1: …`), in `--font-mono` at
`--text-xs` and `--text-muted`. It is clamped to three lines, with the full text in
its `title`, and it is the button's accessible description. It sits outside the
button because WebKitGTK shows no tooltip on a disabled button. The second is an
outlined secondary **Retry**, drawn like the canvas's Retry in the states artboard
(transparent, `--border-control`, `--text-control`). Retry runs detection again and
returns the picker to "Detecting Volumes…". The button's name stays "Volume
detection failed" either way.

### Overview

The landing screen shows the selected Volume's latest completed Scan. The header
shows "Overview" in Outfit at `--text-2xl`, with the backend app version beneath
it in mono; if there is no backend the version stays blank. **Rescan** starts a
Scan of the selected Volume and is disabled, with an accessible reason, while a
Scan is running or no Volume is selected. **Review plan** is the Plan tray's, the
same on every screen (see [Plan tray](#plan-tray)).
A disabled header action is `aria-disabled`, not `disabled`, so it keeps its tab
stop: its reason is a rendered element, its `aria-describedby` target, shown under
the button on hover and on keyboard focus rather than only as a `title` tooltip.

A completed Scan shows a **Capacity** glass panel. Its four stats are **Free
now**, **Selected to reclaim**, **Free after plan** and **Needs your call**. Their
values use `--font-mono`; hints show the percentage, category count or amber
Item count. The bar has kept, selected-to-reclaim and free segments, with a
matching legend. It uses the Scan Volume's used and available bytes; selected
reclaim is capped at used bytes for the bar and the free-after-plan figure.
Toggling a Category updates the figures and bar immediately.

Selected to reclaim counts the selected Items and every queued Move whose
folder is on another Volume, so it matches the Plan tray; its hint adds the
Move count. A Move whose folder is on the scanned Volume frees nothing there
and is not counted; a cyan line under the bar names it and says the Plan tray
still counts it. Which Volume a folder is on goes by the deepest mount target
of any detected Volume that holds it, so another subvolume of the scanned
btrfs filesystem is the same Volume. A selected size that is a lower bound
marks both plan figures with `≥`.

On btrfs the figures say how far they can be trusted, and never guess a
number. With snapper configured, or a mount that compresses (the
Reconciliation's `compress`/`compress-force` rule), Free after plan reads
**up to** X: the qualifier sits before the value in amber, the reclaim segment
gets an amber inset edge, the legend's Selected to reclaim adds an amber
`up to`, and the bar's name and the segment's title carry the reason. Under
the bar, an amber line says snapshots may hold some of it until they are
deleted, and a cyan line says freed space may be smaller than the sizes shown
because the Volume compresses. A selected snapshot with no known size counts
as 0 B, makes the figures a least, and gets its own amber line. When a figure
is both a most and a least it carries neither sign, and the lines say why.
Nothing is said while nothing is selected.

On a btrfs Volume, when snapper is configured on the machine, an amber note
explains that snapshots can keep deleted data on disk until they are pruned, so
less space may be freed than deleted. **Inspect snapshots** opens the Snapshots
rail entry. The note makes no promise to add a snapshot Step.

**What can go** is a grid of cards for Categories with Items. Each card shows
its label, Item count, total size in mono, safety badge, an amber **gated · admin**
tag with a lock when any Item's clean is a privileged op (read out as needing admin
rights through polkit), and the largest Item's exact command in mono. When there
are other distinct commands, it adds `and N more`. An incomplete Item size
marks the card size with `≥`. A card with any regenerating Item is emerald and
has an `aria-pressed` toggle for those Items; amber Items in that card remain
the user's decision and its detail says how many need a call. An all-amber card
has no toggle and offers **Choose items**, opening that Category. Amber Items
never start selected.

The screen also handles these states:

- **First run:** "No Scan yet" with a **Scan <mount point>** action, or a
  disabled action when no Volume is available. No sample sizes or paths appear.
- **Scanning:** a thin cyan bar of the bytes walked as *about* a share of the
  Volume's used space ("about 42% of used space"), held at 99% until the walk
  ends, since counted bytes can differ from used; then elapsed time, files, bytes
  and current path in mono, plus **Cancel**. There is no time estimate. "Found so
  far" lists the early Category totals measured at known locations while the walk
  goes on, largest first, a lower bound marked `≥`; they have no toggle and no
  link, since a Plan is built only from a finished Scan.
- **Cancelled:** "Incomplete — Scan cancelled" keeps the figures the Scan had
  reached and what it had found, as lower bounds, with "Finish a Scan to plan."
  and a **Scan <mount point>** action. Review plan is disabled with that reason
  unless a completed report of the Volume is held; that report stays below,
  unchanged, and remains plannable.
- **Error:** the Scan error appears in an alert with **Try again**.
- **Empty result:** the Capacity panel remains, followed by "Nothing to reclaim
  here" when no Category contains Items. Category errors with no Items appear
  separately below the cards or empty state.
- **Permission denied:** unreadable paths and their reasons are listed below
  the result; their sizes are not counted.
- **Cached and stale:** at startup and on a Volume switch the Overview opens on
  that Volume's cached last Scan, if there is one (D127). Above the Capacity
  panel, a line in mono gives its age: "Scanned just now", "Scanned 3 hours ago",
  "Scanned 1 day ago". Once the age passes the stale threshold (default 24 h), a
  cyan banner (`role="status"`) says this is the last Scan of the Volume, so
  sizes may be out of date. It has a **Rescan**, disabled with the same reason as
  the header's. The report stays rendered and selectable beneath it.
  A cached load replaces the selection with that report's pre-selected emerald
  Items, so switching Volumes and back loses manual opt-ins (D127, D128).

### Other rail entries

Build artifacts, Package caches, Containers, System & apps, Snapshots and Large
files & games are built, each an instance of the Category table below inside the
shared Category screen shell (`CategoryScreen`, see [States](#states)). History is
built (see [History](#history)). Every rail entry opens its own screen. Every
Category screen lists what regenerates on its own (emerald) apart from anything
that needs the user's judgement (amber), which is never pre-selected. Each shows
only the Items the Scan found for its Category (Departure 40).

**The Category table** (`CategoryTable`) is the template every Category screen
is an instance of. The instance supplies the badge, an optional flag, the age
verb, the grouping and its labels, and an optional reason an Item cannot be
selected; the template names no Category. A toolbar sorts
by Size (largest first), Path or Age (oldest first, unknown last), groups by
None, the instance's grouping or Age, and searches paths, names and commands. On Build artifacts the
grouping is Project: it groups by the owner's group,
then the repo root, then "No project", last; the other instances name the option
and its fallback group themselves (Departure 44). Age groups are Under a week,
1–4 weeks, 1–3 months, Over 3 months and Unknown age (D169). Each row has a
toggle, the path in mono with its exact command in mono under it, the Item's note
when it has one, and "built N days ago", then the badge, a
share-of-total bar and the size. A size the Scan could only bound from below reads
"≥ …". An amber row has an amber edge, and a gated row (a privileged clean) carries an
amber lock on its badge. A row that cannot be selected, because it is protected,
because another Item of the Scan has the same path, detector and label (Departure 41), because the
Scan marks it unavailable (`item.unavailable`, taken before the instance's reason) or
because the instance gives a reason (Departure 42), has a disabled toggle, and its reason is shown under the row in slate and read
out; the arrow keys skip it. **Select all**
ticks the listed, selectable emerald Items only, and an amber note says how many amber
Items it left out, to tick one by one (D168). Beside the table, the Selected
panel gives this screen's selected size and count, the whole Plan's total beside it
("Plan total", every Category and queued move included), and a **Review plan** that
opens the review sheet in place, over this screen. Below it, **Will run**
lists each selected Item's command verbatim, or "Nothing selected". A gated Item's
line has an amber lock in place of the `$`, and a notice says gated Steps are not
available yet (D134). Arrow
keys, Home and End move between rows; Enter and Space toggle one.

The Build artifacts instance shows one badge per row, under the heading
"Owner": **Orphan** (emerald) when the Item is orphaned, which wins over its
owner kind, else **Repo** (slate), **Agent checkout** (cyan), **Worktree**
(cyan) or **Build leftover** (emerald); an Item without an owner shows its
kind in slate (D167). A worktree that is stale by D87's rule carries an amber
**Stale worktree** flag beside its age (D166). The flag only labels; which
rows start ticked is the Scan's alone (Departure 33). The header has no
actions.

Each Build artifacts Item carries an owner, shown as its badge, and Items are
grouped by it (D86). The owner kinds are **Repo**, **Worktree**, **Agent
checkout** and **Build leftover** (output under a PKGBUILD's `src/`, which
makepkg left behind). A repo's worktrees and agent checkouts group under the
repo; a Build leftover groups under its PKGBUILD directory. An orphaned `target/`
is not an owner kind: it keeps the Orphan flag. A Rust `target/` row may carry
the recurrence tip (cyan), a snippet to copy,
`export CARGO_TARGET_DIR="$HOME/.cache/cargo-target"`, which works in bash, zsh
and fish; nothing writes shell config (D21, D95). The
tip shows only in a group with at least two `target/` Items, one of them in a
Worktree or an Agent checkout, so a lone repo never sees it (D90). On screen it
sits between Selected and Will run, under "Stop this from coming back", once per
snippet, with a **Copy** button and the snippet as selectable mono text
(Departure 32, D171).

A Python venv (any directory holding a `pyvenv.cfg`) is one row, removed with
`rm -rf --one-file-system -- <path>`. It is emerald when a project manifest
(`pyproject.toml`, `uv.lock`, `poetry.lock` or a `requirements*.txt`) sits beside
it, since that rebuilds it, and amber otherwise, never pre-selected: nothing says
what a venv with no manifest holds (D231). A repository's `__pycache__`
directories are one emerald row at the repository root, not one row each. Its
command is `rm -rf --one-file-system -- <p1> … <pN>`, so the Step lists every
path it removes; a collapsible list of those paths is not built. Its age is
unknown, so it never starts ticked (D233).

Every drawn category screen shares the Build artifacts table: a toggle, the Item's path or
name, its exact command, an owner or kind badge, a share-of-total bar and a size,
beside a "Selected" panel, a "Will run" preview and "Review plan". An amber row has
an amber edge and an amber-bordered box, and never starts ticked. An emerald row
starts ticked only if it is orphaned or stale (D16). Select all ticks emerald rows
only. A gated row carries an amber lock on its badge, and a slate dashed lock in
place of the box marks a protected Item. One row on each artboard is drawn with its
keyboard focus ring, and a key legend sits under each table.

**Package caches.** Built, and drawn in `docs/design/package-caches.dc.html`. It
lists the user-global tool caches the Scan found: npm, pnpm, yarn, bun, uv and pip, the
cargo registry and cargo git, each installed rustup toolchain, the pacman cache and
the paru and yay caches. Each row shows
its own command, such as `npm cache clean --force --cache …`, or
`uv cache clean --cache-dir …` and `pip cache purge --cache-dir …` for the uv and
pip caches, emerald rows that, like npm's, fall back to an `rm` of the path when
the program is not installed (D234). The badge, under the
heading "Tool", is the Item's label, emerald when the cache regenerates and amber
when it is the user's call, and the toolbar groups by Tool (the same label) where
Build artifacts groups by Project (Departure 44). The cargo registry
(`~/.cargo/registry`) and cargo git (`~/.cargo/git`) rows regenerate (emerald), each
one Item whose command is an `rm` of its cache subdirs only, with the note "Close
running cargo builds first." (D85). The emerald caches are never stale, so none
starts ticked; Select all ticks them. Each installed rustup toolchain is its own row,
`rustup toolchain uninstall <name>`, and is the user's call (amber), never
pre-selected: a project that pins it would download it again (D91). A toolchain row
is shown with its command but cannot be selected: its toggle is disabled, and the
reason read out is that Leteo cannot run `rustup toolchain uninstall` yet
(Departure 42). Each version installed by nvm, SDKMAN!, pyenv, asdf or mise is its
own amber row too, never pre-selected (D230). nvm and SDKMAN! rows remove the exact
version directory with `rm`; pyenv, asdf and mise rows show `pyenv uninstall -f
<version>`, `asdf uninstall <plugin> <version>` or `mise uninstall
<tool>@<version>` when the program is installed, and an `rm` of the directory
otherwise. Those three programs are not ones a Plan may run, so a ticked row with
its program's command makes Review plan fail; unlike the rustup rows, their toggles
are not disabled yet.

The pacman cache (`/var/cache/pacman/pkg`) is one emerald gated row through
`paccache-trim`, with the amber lock on its badge (D213). Its command is
`CleanMethod::display()`, both paccache passes joined:
`/usr/bin/paccache -r -k 1 && /usr/bin/paccache -r -u -k 0`, not the canvas's
`paccache -rk1 && paccache -ruk0` (D217). Its size is the cached versions older
than the newest of each package, so it leaves out what the second pass removes; when
the file names could not be read, it is the whole directory, and the row's note says
so. On a host without `paccache` the row is still shown with its size and command,
but it cannot be selected: its toggle is disabled and the reason read out is
"paccache is not installed. Install pacman-contrib to trim the pacman cache."
(D220, Departure 42). The AUR caches are paru's clone cache
(`~/.cache/paru/clone`) and yay's cache (`~/.cache/yay`), emerald rows whose command
is `rm -rf --one-file-system -- <path>`, not `paru -Sc` or `yay -Sc` (D221). Like
the other emerald caches, none starts ticked. Claiming them moves `~/.cache/yay`
from System & apps to this screen, and `~/.cache/paru` leaves the `~/.cache`
remainder, so paru's other subdirectories are no longer listed.

The canvas also draws rows the Scan has no detector for, and the screen draws none
of them (Departure 40): Gradle, Maven and NuGet caches. Go's build and module
caches are emerald rows (D280): `go clean -cache` or `go clean -modcache`, shown
with the cache's path as a trailing `# <path>` comment, once a probe reports
that path; until then `rm -rf` of the build cache and `chmod -R u+w -- <path> &&
rm -rf --one-file-system -- <path>` of the module cache. The screen flags
toolchains that no project pins "no project pins this" (D15); like the Maven repository, which can hold artifacts no remote has, they stay
amber. The flag is computed in core, on each version's `toolchain.unpinned`, but
not yet shown (Departure 43). When it is, its tooltip, `UNPINNED_TOOLTIP`, says
what the pin index does not cover: other Volumes (D121), directories the Scan could not list
(D124), and third-party trees such as `node_modules` and toolchain install trees
(D123); and a tool with an unknown pin, one the Scan could not read or could not
resolve, shows no flag on any of its versions (D118, D122).

**Containers.** Built, and drawn in `docs/design/containers.dc.html`. It shows
Docker as the Scan measured it, in one of three shapes. When the daemon answers,
each row is its own prune: build cache and dangling images (emerald), unused images,
stopped containers and volumes (amber: unused images are pulled again when next
needed, so they are gone offline, and the other two hold data). The canvas draws
all images emerald; the detector makes unused images amber, a departure (D103). The
canvas also writes each prune bare, such as `docker volume prune -f`; Leteo renders
it as `/usr/bin/docker --host unix:///var/run/docker.sock volume prune -f`, so the
shown command names the daemon it prunes (D107). The badge, under the heading
"Kind", is the Item's label, and the toolbar groups by Kind (Departure 44). Every
one of these rows has the path `/var/lib/docker`, so each is selected by its own
qualified key (D284): every row can be ticked alone, its toggle named "Include
<Kind> at <path>", and Select all ticks the emerald prunes only (Departure 41).

A system Docker daemon whose socket is root-only shows one gated row through
`docker-prune` (D12), with an amber lock on its badge. The canvas writes it
`docker system prune -a -f`; Leteo renders it as
`/usr/bin/docker system prune --force --all`, which is what `PrivilegedOp::commands`
emits (D103). It is the only Item at its path, so the user can opt in to it; its
Will run line then shows the lock and the notice that gated Steps are not available
yet (D134). Its "Not measured" line says the socket is root-only, so only the gated
prune is offered, not that the size is not counted, since the row shows one. When
the daemon fails, a ruby alert headed "Couldn't measure Docker" shows its error
verbatim.

A **Readings** panel lists each of the Category's `readings`, its label and size in
mono with no toggle, and says Leteo offers no way to remove them; without it, D104's
leftover data root, which has no owner or mode, would be invisible. Readings with no
Items show the panel and no table; an error with neither shows only its alert.
With no Items, readings or error, the empty state reads "No Docker data measured
on this Volume" and says Docker may not be installed or its data may live on
another Volume. It never says "nothing to free": a Category
D105 kept from probing looks the same, and the Scan gives no signal to tell them
apart (OPEN_QUESTIONS §8). The screen never sums Containers `totalBytes` with
`unclaimedBytes`: the walked data root is counted in both (D103, D104).

The canvas also draws Podman as a kind of its own, and libvirt VM images (amber; a
root-owned one in `/var/lib/libvirt/images` as permission denied, with the
`sudo virsh` command for the user to run). The Scan has a detector for neither, so
the screen draws neither (Departure 40). Loose VM images that libvirt does not
manage belong to Large files & games.

**System & apps.** Built, and drawn in `docs/design/system-apps.dc.html`; it is the
rail entry D14 added, drawn with a monitor icon, and its title is "System & apps",
as on the rail (Departure 45). It lists what the Scan found in the user's account:
thumbnails, JetBrains, VS Code, Firefox, Zen and Chromium caches, directories holding a
`CACHEDIR.TAG`, and "Other cache entries", the small rest of `~/.cache` (emerald),
plus Trash and each large `~/.cache` entry no detector claimed (amber). The badge,
under the heading "Kind", is the Item's label. The toolbar groups by Section
(Departure 44): "Needs admin rights" holds the Items whose clean is a privileged op,
and "Your account" holds the rest; a Section with no Items has no heading. A row's
note shows under its command, such as "Close Firefox first." on the Firefox row.

The canvas's "Needs admin rights" section holds the journal
(`journalctl --vacuum-size=500M`), coredumps, orphan packages (the `pacman -Qdtq`
list as a `pacman -Rns` command) and unused Flatpak runtimes, each a gated Step
through its helper op (amber). The Scan has detectors for all four (D239). The
journal is one amber row, never pre-selected, sized as the space over its 500 MiB
target, and its command is `/usr/bin/journalctl --vacuum-size=524288000`, in bytes,
not `500M` (Departure 40). Coredumps are one emerald row at
`/var/lib/systemd/coredump`, sized by the walk.
Orphan packages are one amber row per package, never pre-selected, each its own
gated `pacman -Rn` (Departure 15), listed at the package's entry under
`/var/lib/pacman/local` (D220). Unused Flatpak runtimes are one emerald row per
installation: the system one gated, under "Needs admin rights", the user's
`flatpak uninstall --user --unused -y` under "Your account". Flatpak has no dry
run, so both show an unknown size (D221). The canvas also draws a root-owned Item
under `$HOME` as permission denied, with the command and a Copy button (cyan); that
row is not built, and a denied detector is listed as not measured instead (see
[States](#states)).

**Snapshots.** Built, and drawn in `docs/design/snapshots.dc.html` (btrfs quotas
on) and `docs/design/snapshots-no-quotas.dc.html` (quotas off). On the artboards a
snapper config switcher sits above a table of number, type, date, cleanup
algorithm, description and path. With quotas already on, the size column shows each
snapshot's exclusive size; with quotas off it shows "—", candidates are marked "may
pin this", and the panel shows the not-yet-returned total (D18). Leteo never offers
to enable quotas. Every snapshot is amber and picked one by one, so Select all is
disabled. Snapshot 0, the running snapshot and the default are protected. Pruning
is a gated Step, `snapper -c root delete 412-418` through `snapper-delete`.

Nothing is listed until the user answers the **List snapshots** Gate, drawn as the
Run's amber "Needs admin rights" card. It shows the launch line and one op line
for each launch one Authenticate runs, `{"op":"snapshot-list"}` and
`{"op":"qgroup-show"}`, as Rust describes them (D242, D243). Its hint says
dismissing the dialog "skips this listing", not "this Step". Skip shows "Skipped" with its reason and a **List
snapshots** button that brings the card back; Authenticate shows "Listing
snapshots" while polkit asks, and a failed listing is a ruby alert with **Try
again**. Without a Scan of the Volume, the screen shows the no-Scan state and no
Gate. A cached Scan is enough: the Gate is offered on it, and the listing is placed
on the Volume shown, read fresh, never on the cached report (D128). Below the rows a
cyan line then reads "The rest of this Volume is from its last Scan, so a Plan here
holds only the snapshots just listed. Scan to plan the rest.", beside a **Scan**
button and **Review N snapshots**, which reviews the selected snapshots alone. A
listing placed on another Volume brings the Gate back. When a Run on this Volume,
the last one or one in History, has space not yet returned and its record holds
what the check needs, the snapshots that may pin it gain a "Pins" column with the
amber "may pin this" badge, and a cyan note names that Run's date and the Not yet
returned total it had when it ended, in the past tense, since space may have come
back since. Sizes still show only with quotas on (D18). Once listed, each snapshot is an amber row under the badge heading "Kind",
grouped by Config, with mono Config, Number, Type, Date and Cleanup columns and a
Description column (Departures 57, 58). The size column, headed "Exclusive", shows
only when quotas are on; a cyan note says when quotas are off, could not be read,
or are marked inconsistent. A config snapper could not list is a ruby alert with
its stderr above the table, never hidden. Protected rows have a disabled toggle and
read out their reason, and every row is protected when the helper could not tell
which snapshot is running or default (D245). A snapshot whose config is not on
the scanned Volume, or whose Volume Leteo cannot tell, is protected the same way
and says why (D251). Two snapshots of one config review as
one Step, `/usr/bin/snapper --config root delete 412 413` (D248). Without snapper,
each btrfs filesystem's snapshot subvolumes are a read-only panel of mono ID and
path, with no toggle and no Will run, under a hint that Leteo cannot delete them
(D249).

**Large files & games.** Drawn in `docs/design/large-files-games.dc.html`. The
artboard draws Steam games with library, size and last played, with no checkbox: "Move in
Steam" opens `steam://nav/games/details/<appid>` and "Uninstall in Steam" opens
`steam://uninstall/<appid>`, and Leteo never edits Steam's files (D17). Steam has
no documented move URL, so the artboard's Move target is the game's Library page,
with a cyan hint to use Properties → Installed Files. The app opens Steam's
storage manager instead (Departure 61). Below sit Proton prefixes (amber), shader caches (emerald), VM images, AI
models from Hugging Face, Ollama and LM Studio, and the largest unclaimed files, all
amber. VM images and unclaimed files offer "Move…", which opens a target-Volume
picker with a free-space check (emerald when it fits, ruby when it doesn't); the
artboard badges the copy-verify-remove Step as a Gate.

The screen is built as an instance of the Category table (`LargeFiles`), grouped by
**Section**: VM images, AI models (Hugging Face, Ollama and LM Studio) and Largest
unclaimed files, with anything else under Other. The largest unclaimed files are the
50 largest files over 512 MiB on disk that no other Item holds, single-link only
(D253); the walk feeds them and the VM images (D254). Every row is amber and **never
pre-selected**: the user opts in, Item by Item, and Select all leaves them out. Each
file's age is its mtime ("modified"). A file's command is
`rm -rf --one-file-system -- <path>` (Departure 63).

A `steam-game` Item sits under **Steam games**, with no toggle: it is unavailable,
and only Steam removes it (D272). Its row ends with **Uninstall in Steam** and
**Move in Steam**, in core's order; their accessible names carry the game's name
("Uninstall Dota 2 in Steam"). Uninstall opens `steam://uninstall/<appid>`; Move opens
`steam://open/storage`, core's `STEAM_MOVE_URL`. Both URLs are built in
`src/lib/steam.ts` from the game's validated app id; the URLs listed in the
Item's `clean.actions` are never opened (D276). Whether Steam is installed is
asked once when the screen mounts. When it isn't, both buttons are disabled, with
the cyan hint "Steam isn't installed. Install it to uninstall or move this game."
A URL that fails to open shows a ruby "Couldn't open Steam." on that row. No
engine feeds `steam-game` Items yet, so the running app shows no game rows
(Departure 61).

VM image and unclaimed-file rows end with a **Move…** button; AI models never get
one. It is disabled when the Item is unavailable or protected, since a move ends by
removing the file. It opens the **Move panel** beside the table, headed "Move to
another Volume", with an amber **Move** badge, the file's path and size. The
**Target Volume** radiogroup lists every other Volume that is mounted writable
somewhere and is not a pseudo-filesystem. Each row reads `<mount> · <type> · <free>`
in mono over its fit line: emerald "Fits · N left after", or ruby "Doesn't fit · N
short" or "Doesn't fit · vfat holds no file over 4 GiB" (D266). A Volume the file
doesn't fit on is `aria-disabled` and can't be checked. No target starts checked.
Checking one fills the **Folder** field with its first mount target, and the hint
says the folder must already exist (Departure 65). Below it are the four exact
command lines (Departure 64). **Add move to plan** queues the move and closes the
panel. The row then reads "Queued to `<folder>`" in amber, with a **Cancel**
button, and the Will run panel shows the four lines with no gated mark. Queuing a
move unticks that Item's removal, and ticking the Item cancels its move. The Review
sheet shows the move as one Step with the **Move** badge and its four lines, and
never counts it as gated (Departure 62, D262).

### Plan tray

Every screen's header ends with the Plan tray: a small uppercase "Plan" label over
"N Items · size" in mono and violet, then **Review plan**. It counts every selected
Item of the shown Volume's Scan and every queued move, each at its scanned size. Review
plan opens the review sheet over whichever screen is shown, a Category screen, Large
files or Snapshots included; it is disabled with an accessible reason while nothing is
selected or queued, a Scan is running or a Run is running. When the sheet closes, focus
returns to the control that opened it, or to the tray when that control is gone. The
button itself has no size badge; the size sits beside it.

### Review sheet

Drawn in [review-plan.dc.html](design/review-plan.dc.html). **Review plan**, in the
Plan tray or a Category screen's Selected panel, opens the final review sheet: a modal
dialog (`role="dialog"`, `aria-modal`) that slides in from the right over the dimmed
screen. It lists every
Step in Run order, numbered, with its exact command or path in mono and its
expected size. Gated Steps sit on the amber Gate fill and show the backend's
`display` verbatim; the typed helper op is behind a closed **Details** disclosure under
it. The sheet does not construct a
`pkexec` line or commands from the op (D10, D12; Departure 22). Above the list,
an amber pill counts the gated Steps beside a slate count of the Steps that run
as the user. The heading shows the Plan's total expected size.

When the Plan has a gated Step and the dry run has not found the helper missing,
an amber checkbox above the hint reads "Run the N gated Steps without asking
again". It is never ticked for the user. Ticked, the hint says gated Steps run as
soon as the Run reaches them, that polkit asks once and remembers it for a few
minutes, and that dismissing its dialog brings the Authenticate card back for the
rest; Start run then sends the approval with the Plan (D285; Departure 69).

The footer holds **Cancel**, **Dry run** and **Start run** (violet), in that order.

- **Start run is never the default-focused control.** Opening the sheet focuses
  Cancel, so Enter alone cannot start a Run; Start run needs a deliberate press.
- **Escape closes the sheet**, the same as Cancel or the close button, and focus
  returns to Review plan. Clicking the backdrop does nothing.
- Nothing runs before Start run; the sheet says so in a cyan hint.
- The selected Item paths are copied when the sheet opens. Plan building, dry
  run and Start run use those same paths; the latter two also use the displayed
  Plan's fingerprint. Start run hands the Run to the store, which keeps events,
  the report and errors after navigation (D157, D158).
- **A Step can be left out in place.** Each row has a quiet **Leave out** button. It
  unticks the Step's Items (or cancels its move) in the shared selection, rebuilds the
  Plan the normal way, with a new fingerprint, and says in cyan what was left out. A
  ticked approval of gated Steps is cleared, and the note says so. Leaving out is
  disabled while the Plan builds or a dry run is in flight.
- **A preflight error has a way back:** **Back to review** returns to the Plan, where
  Dry run can be tried again.

### Dry run

Drawn in [dry-run.dc.html](design/dry-run.dc.html). **Dry run** turns the sheet into
its dry-run result: the same Steps, each with a preflight result, and a cyan banner
saying nothing was run or deleted and polkit was not asked. A row of counts
summarises the results. When any Gate's result is `gate-needs-package`, the
sheet's hint says this copy has no installed helper, so gated Steps will be
skipped, names leteo-bin from the AUR and the .deb and .rpm, and says Steps
that run as you still run; otherwise it keeps the polkit sentence.

| Backend result | Label | Tone and glyph | Detail |
|---|---|---|---|
| `ok` | ok | Emerald, check | None |
| `missing` | missing | Slate, dash | Path |
| `in-use` | in use | Amber, pause | PID and `comm` |
| `protected` | protected | Slate, shield | Path, plus resolved path when different |
| `unreadable` | unreadable | Ruby, lock | Backend error verbatim |
| `symlink`, `device-changed`, `device-unknown` | changed since the Scan | Ruby, changed | Path |
| `resolves-elsewhere` | changed since the Scan | Ruby, changed | Path and resolved path |
| `gate-asks-polkit` | asks for your password through polkit | Amber, lock | None |
| `gate-needs-package` | needs the installed package: leteo-bin from the AUR, or the .deb or .rpm | Slate, lock | None |
| `gate-not-available-yet` | not available yet | Slate, lock | None; no longer produced (D172), still labelled |

Focus moves to **Back to review**; Start run is still not default-focused, and
Escape still closes the sheet. When any Step's result is not `ok`, or
`gate-asks-polkit` for a Gate, an amber row says how many Steps will not run and offers
**Leave out N Steps that won't run**, which leaves them out as above and returns to
review. The artboard depicts protected and permission-denied Steps being left out. The current backend refuses the whole
Run when a protected Step is found (D132; Departure 23). The sheet warns of
that refusal but leaves Start run enabled. An `unreadable` result does not
produce a run-it-yourself command or Copy control (Departure 21).

### Run

The Run screen is not in the rail. It is reached from the review sheet's
**Start run**; on the canvas's Run artboard the highlighted rail entry is History.
The drawn Run screen shows the exact command or path of each Step before it runs,
streams live output (cyan), flags polkit-gated Steps (amber) and errors (ruby), marks queued
Steps inert, and reports what was deleted separately from the space actually freed.

**Built: the Run screen** (`src/components/RunView.tsx`), shown after Start run.
While it is shown, the rail marks History as the current entry; any rail entry
leaves it. The Run store keeps the Run across navigation, and a View Run control
reopens it from other screens (D158). The screen shows the Plan the user reviewed,
never a rebuilt one (D161):

- **Header.** The title "Cleaning run" and a mono status pill: Running or
  Settling (cyan), Waiting on you (amber), Stopped (ruby outline), Failed (ruby
  fill), Incomplete (amber) or Finished (emerald). Waiting on you replaces Running
  while a Gate waits for the user's answer. A Step outcome always wins: Failed, then Stopped, then
  Incomplete. Settling is shown only while the Run waits for btrfs to settle
  after its last Step (D275), as `Settling · N s`: N is the whole seconds left
  until the final `df` reading, re-read every second, rounded up and never below
  0. The seconds are hidden from assistive technology, so the status region
  announces Settling once, not every tick. Waiting on you still wins over it. A
  Run that has ended never reads Settling: once every Step ended Done it reads
  Finished, whatever `mayStillBeSettling` says (D165, D275). The pill takes focus when the
  screen opens and does not pulse. While the Run is running, a ruby **Stop run**
  (`button--danger`) sits beside it, disabled while the stop request is pending.
  A stop request's message (accepted, refused or failed) is shown under the Steps
  only while the Run is running, the failure as a `role="alert"`; once the Run
  ends, the pill and the Step rows carry the outcome. An accepted stop reads "Stop
  requested. Waiting for the current Step to finish." While a Gate is the running
  Step it reads instead "Stop requested. The running Step is a Gate: dismiss the
  polkit dialog to cancel it. If you authenticate, it still runs as root, and the
  Run stops after it.", because a Stop never signals a launched Gate (D174).
- **Steps.** Every Plan Step, in Plan order, with its glyph in a 24px disc, its
  title, its `display` verbatim in mono, a mono state badge, a detail line and a
  size: the expected size until it finishes, then the deleted size. The list is
  one tab stop: the arrow keys, Home and End move between its rows, wrapping, and
  the stop rests on the row last focused, else the Step waiting on you, else the
  running one, else the first. Each row is named "Step N: title, state". The badge reads one of ten labels,
  so no state relies on colour:

  | Label | Tone and glyph | Detail |
  |---|---|---|
  | Queued | Slate, dashed ring; a gated Step has a lock | None; a gated Step reads "needs admin rights" |
  | Waiting on you | Amber, lock | None; the Gate card opens under the title |
  | Running | Cyan, spinning ring | None; a running Gate carries the cyan polkit note (see Gate) |
  | Done | Emerald, check | None |
  | Failed | Ruby fill, ✕ | `exit <n>`, `signal <n>` or "could not start", then the stderr tail in mono |
  | Skipped | Slate, skip; never ruby | The preflight result, as the dry run labels it. A skipped Gate reads "by you", "you dismissed the polkit dialog", "polkit denied or could not ask" or "needs the installed package: leteo-bin from the AUR, or the .deb or .rpm" (D177, D182); the badge already says Skipped, so no detail repeats it |
  | In use | Amber, pause | `<comm> (PID <pid>) in <cwd>`, and **Retry** |
  | Not run | Slate, dash | "depends on Step N", "Run stopped" or "Run ended before this Step" |
  | Stopped | Ruby outline, square | "Stopped by you"; no size |
  | Not available yet | Slate, lock | "Needs administrator rights; arrives in a later release." Never drawn for a new Run; kept for a `not-run` outcome recorded before Gates could run (D172) |

  After a Run that failed to start, unfinished Steps read Not run, with no size.

  **Retry** is enabled once the Run has ended, and says why while it runs. It
  returns to the Overview and opens the review sheet for that Step's Items; the
  user still presses Start run (D164). When it cannot, because those paths are no
  longer in the Scan or review is not available right now, the Overview says why in
  a status panel instead of opening the sheet.
- **Gate.** When the Run reaches a gated Step it stops and waits for the user
  (D172, D176). The Step's row reads Waiting on you and opens the Gate card under
  its title: an amber-edged card headed "Needs admin rights" (Departure 35), then
  "Root will run" over a dark mono well holding the `pkexec` line from the event's
  `launch`. The helper op and each command the helper builds sit under a closed
  **Details** disclosure that counts them (`Details · 1 op · 2 commands`); the
  Step's row above still shows its `display` verbatim. A cyan hint says
  "The system will ask for your password; Leteo never sees it" (Departure 38),
  names `com.stvcloud.leteo.helper` and says a dismissed or denied dialog skips the
  Step, which is not a failure. The hint ends with how long the Gate waits, from the
  event's `timeoutSecs`: "Left unanswered for 10 minutes, this Step is skipped and
  nothing runs." A Gate that times out ends Skipped, slate with the skip glyph, its
  detail "timed out waiting for your answer; nothing ran"; Stop run while it waits
  ends it the same way with "Run stopped while waiting for your answer; nothing
  ran". Neither is drawn ruby (D286). The Snapshots listing Gate passes no timeout
  and shows no such sentence. **Skip** (secondary) and **Authenticate** (amber
  `--tone-decision-strong`, D179) sit at the bottom right. The card does not move
  focus, and both buttons are disabled once an answer is sent. A refused or
  failed answer shows as a ruby `role="alert"` line above them. When the helper
  is missing, no card opens: the Gate never waits and its row goes straight to
  Skipped with "needs the installed package: leteo-bin from the AUR, or the .deb or .rpm" (D187, Departure 39). Once Authenticate launches the Gate, the card
  closes and the Running row carries a cyan note (`.run-step__note`,
  `--tone-hint`), part of the row's description: "Complete or dismiss the polkit
  dialog if it is open. A Stop does not cancel this Step." Stop run during a Gate
  is described in D174; the stop request's message says the same once Stop is
  pressed. No copy says Leteo asks for or handles the password.
- **Reconciliation.** While the Steps run, a line says the figures arrive
  when the Run ends. While btrfs settles after the last Step (D275), the panel
  shows the interim figures: Deleted, final; Free space gained as a cyan `…`
  with the sub-line `interim reading +X`; Not yet returned as `—` with "after
  the final reading". Under them, a cyan `role="progressbar"` named "Waiting for
  btrfs to commit", from 0 to the deadline (the commit interval plus 10 s), its
  fill width set through `--progress`, never `style=`, and its growth off under
  reduced motion. Then "btrfs returns freed space at its next commit, every `C s` on
  this Volume. Final `df` reading in `N s`.", which reads "Taking the final
  `df` reading…" once N is 0 (Departure 66). When the Run ends, the final
  figures replace all of it: Deleted, Free space gained (emerald, signed,
  never clamped) and Not yet returned (amber). A reading that was not taken reads
  "not measured", without the tone, never `0`. Under them, the split bar: an emerald gained
  segment and an amber hatched pending one, as a `role="img"` whose label gives
  all three figures. A Run flagged `mayStillBeSettling`, one stopped before
  btrfs settled, adds the line "The Run was stopped before btrfs settled; free
  space may still change."
  A Run on a btrfs Volume mounted with `compress` or `compress-force`
  (`mayBeCompressed`, D219) adds a cyan line (`.run-reconciliation__note--hint`):
  "This btrfs Volume compresses what it writes. Deleted is the uncompressed size
  and Free space gained is what the disk got back, so part of Not yet returned may
  be compression, not space still to come." The bar's label gains "Deleted is the
  uncompressed size, so part of not yet returned may be compression". The three
  figures keep their labels, numbers and colours.
  When Not yet returned is above 0, a folded panel, "Why hasn't all of it come
  back?", names each cause the Run found (btrfs still settling, files still open in
  a running program, snapshots that may pin it, compression, other writers on this
  Volume during the Run, and what nothing accounts for), each with its size or
  "unknown"; only causes that come back on their own are amber (Departure 77).
- **Output.** A cyan mono well beside the Steps holds the Run's latest 200 output
  events (D162). Each Step opens with `$ <display>`, stderr lines are marked for
  screen readers, and omitted lines leave a note with their count. The well
  follows new lines until the user scrolls up, and follows again once they
  scroll back to the bottom. While they are scrolled up, the line they are reading
  stays put as older events leave the window. This is done in code, not with CSS
  `overflow-anchor`, which WebKitGTK does not reliably support. A hint about the
  window appears only after the first event has been evicted. It is a keyboard stop but not a live region; a
  hidden polite announcer reads the latest line at most every 1.5 s (D163).

Motion is limited to the running ring and the bar's segment widths, and both stop
under `prefers-reduced-motion: reduce`; the Waiting on you pill does not pulse
(Departure 34). Departures 25, 27, 29, 31, 34 to 39, 67 and 68 list what the
artboards draw that this screen leaves out or draws differently.

[run-states.dc.html](design/run-states.dc.html) builds on the canvas's
[run-results.dc.html](design/run-results.dc.html) and draws every Step state, one
per row. Each has its own glyph in a 24px disc and a state badge, so no state is
told apart by colour alone.

| State | Drawn as | Caption |
|---|---|---|
| queued | Slate dashed ring | When it will start |
| running | Cyan spinning ring; size so far in cyan | Live output streams to the Output well |
| done | Emerald check; size in emerald | The tool's own summary line |
| failed | Ruby fill, ✕ | Exit code and the error |
| skipped | Slate ring, skip glyph; never ruby | "Skipped by you", "you dismissed the polkit dialog" or "polkit denied the request"; the app reads "by you" for the first, beside the Skipped badge, and "polkit denied or could not ask" for the last (Departure 37) |
| in use | Amber, pause; **Retry** and **Skip** | Held: the process (and PID) with its cwd inside the path |
| not run | Slate ring, dash | "Depends on step N, which failed" |
| stopped | Ruby outline, square | Stopped by the user, with what was removed before the stop |

**Skipped is not failed.** A dismissed or denied polkit dialog means the user chose
not to run the Step (D11), so it is drawn slate like any other skip, never ruby.
Failed is a ruby fill; stopped is a ruby outline.

The board also draws both Gate states, which the Gate card builds (see the Gate
bullet above and Departure 35):

- **Before polkit.** The gated Step shows, in an output well under "Root will run",
  the `pkexec` line, the helper op and each command the helper builds, then a cyan
  hint naming the polkit action `com.stvcloud.leteo.helper` and saying a dismissed
  or denied dialog skips the Step. Actions: **Skip** and **Authenticate**.
- **Needs the installed package.** In the AppImage, or when
  `/usr/lib/leteo/leteo-helper` is missing, the board draws the gated Step's card
  with no Authenticate and only **Skip** (D10). The app opens no card: the Step
  ends Skipped, "needs the installed package: leteo-bin from the AUR, or the
  .deb or .rpm", without waiting, and the Run goes on (D187, Departure 39). User-level Steps still run.

The header pill takes one of five states: Running (cyan), Waiting on you (amber),
Settling (cyan), Stopped (ruby outline) and Finished (emerald).

[run-reconciliation.dc.html](design/run-reconciliation.dc.html) draws the
Reconciliation after a Run:

- **Settling.** btrfs returns freed space at its next commit, every 30 s by
  default, so the Reconciliation waits that out before its final `df` reading.
  Deleted is final; Free space gained shows the first reading and a cyan countdown;
  Not yet returned waits for the final reading. Built (D275), with the copy and
  details Departure 66 lists.
- **Settled.** Deleted, Free space gained (emerald) and Not yet returned (amber),
  with the canvas's split bar.
- **Pinned by snapshots.** Built (D277), as the post-Run check row and the
  panel below (`src/components/PinnedSnapshots.tsx`). When a finished Run on a
  btrfs Volume with snapper configured has space not yet returned, and a done
  Step deleted a path that is not a snapshot, the Steps list ends with one more
  row, "Check snapper snapshots pinning freed space". It is the listing's query
  Gate, not a Plan Step (Departure 68): it reads Waiting on you and opens the Gate
  card with the `snapshot-list {}` and `qgroup-show {}` ops and no command line.
  **Skip** lists nothing and the row reads Skipped "by you", never Failed.
  **Authenticate** lists the snapshots as the Snapshots screen does; the row reads
  Running, then Done, Skipped with the polkit reason, or Failed with the message.
  It is offered even when the Run may still be settling. Once this Run's check is
  authenticated and listed, a panel headed "Pinned by snapshots" follows the
  Reconciliation. It lists the snapper snapshots taken before the Run, by a config
  whose subvolume is the mount a deleted path was on, ordered by config, then
  number. Its intro reads "Snapper snapshots taken before this Run, of the
  subvolumes it deleted from, may pin the space not yet returned. Prune opens a
  new Plan to review." Each row shows the mono `snapper:<config>/<n>` path, the
  description, the date and what it may hold:
  - **Quotas on.** The snapshot's exclusive size, from `qgroup-show {}`, when the
    reading is whole; otherwise the amber "may pin this" badge. An inconsistent
    reading adds the Snapshots screen's note.
  - **Quotas off, unread or failed.** No sizes: every row reads "may pin this",
    and the panel shows the Run's Not yet returned as the total, with an amber
    note. Off reads "btrfs quotas are off, so Leteo can't tell which snapshot
    holds this space. Sizes need btrfs quotas, which Leteo does not enable.";
    unread and failed reuse the Snapshots screen's text. Leteo never turns quotas
    on (D18).

  Each row's toggle is amber and starts unpressed: no snapshot is ever
  pre-selected (Departure 67). Snapshots `snapper-delete` refuses (0, the running
  snapshot and the default) have a disabled toggle with the reason read out.
  **Prune selected** (violet) stays disabled until a row is chosen. It deletes
  nothing: it opens the review sheet in place, over the finished Run, for a new
  Plan holding exactly the chosen snapshots, one gated `snapper-delete` Step per
  config, and the user still presses Start run (D246). While another Volume
  than the Run's is shown, Prune stays disabled under a line asking to choose the
  Run's Volume in the picker, since a review is of the Volume shown. When the listing came
  from btrfs without snapper, the panel says snapper did not list the snapshots
  and offers no Prune; when no snapshot qualifies, it says none was taken before
  this Run.

### History

Drawn in [history.dc.html](design/history.dc.html). Past Runs, newest first, in a
table: date, Volume, Steps planned and ran, deleted, freed (emerald) and not yet
returned (amber). A chevron expands a Run to its Steps, each with its state glyph,
command and result, and a small Reconciliation bar linking to the full
Reconciliation.

Above the table, a trend chart of space freed per Run, drawn as inline SVG with no
chart library: emerald bars for space freed, with the not-yet-returned part stacked
on top in the Reconciliation bar's amber hatch. It has one y-axis in GB, a legend,
a direct label on the latest Run only, and a `<title>` per bar; the table is its
table view.

On the right, **Privileged actions** lists the helper's audit log,
`/var/log/leteo/audit.jsonl`, which History reads without root (D13): time, op with
its arguments, result (ok in emerald, refused in ruby), uid and exit. A dismissed
polkit dialog never starts the helper, so it leaves no entry; the panel says so.

**Built: the Runs table** (`src/components/History.tsx`), reached from the
History rail entry. It reads the recorded Runs with `listRuns()` each time it
opens (D148). The screen shows the shared header ("History") and a glass panel
for the Runs:

- **The table.** Columns `Date`, `Volume`, `Steps planned / ran`, `Deleted`,
  `Freed` and `Not yet returned`, one row per Run, sorted by start time, newest
  first, whatever order they arrive in. The date is the local start time as
  `YYYY-MM-DD HH:MM` in mono. The Volume is `<mount point> · <fs type>`, or the
  UUID's first 8 characters when the Volume had no mount point (D152). Steps is
  planned over ran, where ran counts `done`, `failed` and `stopped` (D151,
  D154). Deleted is the Reconciliation's deleted bytes. Freed is emerald,
  prefixed `+`, or `−` when the Volume lost space during the Run; it is never clamped. Not yet
  returned is amber when above 0.
- **Not measured.** A Freed or Not yet returned reading that is `null` reads
  "not measured" in slate, never `0` or `+0 B`.
- **Expand.** A chevron button on each date, with `aria-expanded`, opens the Run
  to its planned Steps in Plan order, several Runs at once if the user wants.
  Each Step shows its state glyph in a disc (the Run screen's glyphs and tones),
  its title, its exact command in mono on one line, cut with an ellipsis when it
  does not fit, and a result: the deleted size for `done`, `failed · exit <code>`
  or `failed · signal <n>`, `skipped` (or `skipped · gate` for a skipped Gate,
  D177), `in use · <process>`, `not run` (or `not run · gate`, from a Run before
  Gates could run) and `stopped`. A Run flagged `mayStillBeSettling` adds a cyan
  hint under its Steps that the space may still have been settling on btrfs
  when it was measured. Since D275 that flag marks a Run stopped before btrfs
  settled; a Run recorded before D275 carries it for every btrfs Run, as none
  waited then, and the hint is true of both. History stores only the final
  figures, never the interim ones. A Run
  flagged `mayBeCompressed` adds another (D219): "Deleted is the uncompressed size
  on this compressed btrfs Volume, so part of Not yet returned may be compression,
  not space still to come." Its row's figures are unchanged.
- **Check pinned snapshots.** An expanded Run on btrfs with snapper configured,
  space not yet returned and a done Step that deleted a path that is not a
  snapshot offers a secondary **Check pinned snapshots** button. It opens the
  Run screen's check Gate card; Skip lists nothing and reads Skipped with the
  button again; Authenticate lists, and the Run screen's Pinned by snapshots
  panel follows, judged by the Run's recorded deleted paths, mounts and start.
  **Prune selected** opens the review sheet in place, over History. While another
  Volume is shown, the button gives way to a line asking to choose the Run's
  Volume in the picker. A btrfs Run with space not yet returned, recorded before
  History kept what the check needs, says so in a visible line instead.
- **Loading, empty and error.** "Loading Runs…" while the history is read. With
  no Run, the shared empty state: "No Runs yet" and "A Run is recorded here when
  it finishes." When the history cannot be read, a ruby heading, the backend's
  message in mono and a **Retry** that reads it again.

**Built: the trend chart and the header summary** (`src/components/TrendChart.tsx`,
geometry from the pure `src/state/trend.ts`). Once Runs load, a glass panel above
the table holds the "Space freed per Run" label, the Freed and Not yet returned
legend (swatches reuse the Reconciliation bar's fills) and an inline SVG with no
chart library. It draws the newest 12 Runs (D212), oldest left to right: an
emerald freed bar, the not-yet-returned part stacked on it in an amber hatch from
a `<pattern>`, a `<title>` per bar, gridlines with mono tick labels and a direct
label on the newest Run. The SVG is `role="img"`, labelled by its own `<title>`
and a `<desc>` that names each drawn Run's date and freed amount, "not measured"
for a missing reading, and ends with the total. The header's meta line becomes
`N Runs since D Mon YYYY · ±X freed` (D211) while at least one Run is loaded, and
keeps the version otherwise. No motion.

**Built: Privileged actions** (`src/components/PrivilegedActions.tsx`). The main
column (trend and table) sits beside a 380px aside, which drops below it at
1100px or narrower. The aside, labelled by its "Privileged actions" heading,
reads the log with `listPrivilegedActions()` independently of the Runs, with its
own "Reading the audit log…" status, ruby failure with **Retry**, and empty
state ("No privileged actions logged": a dismissed polkit dialog never starts
the helper, and the log does not exist on an AppImage install or before any
gated Step has run). Each entry, newest first, shows its local time and result
badge, the op (or "unparsed input") with its args in mono, each argv as its own
`<code>`, `uid N · exit N` and its statuses (`signal` for one killed by a
signal), the reason when there is one, and either **Show the Run of
<date>**, which opens that Run's row and moves focus to its toggle (D207), or
"No matching Run". All of it is rendered as text.

**Deferred:** the per-Run Reconciliation bar and its link to the full
Reconciliation. A Run started from the review sheet is recorded when it
finishes, so it appears here the next time History opens.

### Settings

Drawn in [settings.dc.html](design/settings.dc.html), and reached from the
**Settings** entry in the rail footer (Departure 13). Two columns of panels:

- **Protected paths**: never deleted, whatever a detector finds inside.
- **Excluded paths**: never scanned.
- **Agent checkout roots**: globs; the default is
  `~/Projects/Agentic/projects/*/repos/*` (D22).
- **Volumes to ignore**: a checkbox per detected Volume.
- **Detectors**: an on/off switch per detector.
- **Scan**: Scan cache age (default 24 h) and the staleness threshold for
  pre-selection (default 14 days, D16, D23), as number fields with their unit and
  default beside them.
- **Remembered choices** (not on the canvas): the count of remembered emerald choices
  and **Forget remembered choices**.

Paths are typed into a text field and validated as the user types: "exists"
(emerald), "not found · kept" (amber, allowed), and ruby errors that disable
**Add**: not absolute (and not starting with `~/`), or already listed. **There is
no folder picker.** A native picker needs `tauri-plugin-dialog`, which is a new
dependency and a change to `src-tauri/capabilities/` (AGENTS.md §6).

**Built: the whole screen** (`src/components/Settings.tsx`): the rail footer entry and
all seven panels. The shared header reads "Settings", and its meta line, in cyan, reads
"Applies from the next Scan" in place of the version (Departure 41). The left column
holds Protected paths, Excluded paths and Agent checkout roots; the right column
Volumes to ignore, Detectors, Scan and Remembered choices. Each setting is saved as it is changed: there is
no Save button, and each write replaces the shared Settings store with the Settings the
backend returns. There is no scheduled-scan or notification setting; that is post-1.0
(OPEN_QUESTIONS §5).

**Built: the Protected paths panel**, first in the left column. The
panel holds its hint, then one row per entry: the path in mono, a slate lock and a
**Remove <path>** button. Under the list sit the "Add a protected path" field and
an outlined **Add**. The field is validated as the user types (`validateProtectedPath`):
empty, not absolute (`~/` included), holding `..`, or already listed. An error
sets `aria-invalid` and disables **Add**. Errors show on one message line under the
field, in ruby: the validator's, the backend's (such as `… does not exist`), or a
failure to load the list or remove an entry. A successful add or remove replaces
the list with the one the backend returns. After a successful remove, a cyan line
under the list reads "Items under a removed path stay locked until the next Scan."
There is no "exists" or "not found · kept" state (Departure 24).

**Built: the Excluded paths panel**, under Protected paths in the left column. It is the
same shared path-list panel, without the lock and the unlock line: its hint, one mono
row per entry with **Remove <path>**, then "Add an excluded path" validated as typed
(`validateExcludedPath`: empty, not absolute, holding `..`, `/` itself, or already
excluded). The path need not exist. The screen loads the shared Settings store
(`src/state/settings.ts`) on mount, and every add or remove replaces it with the
Settings the backend returns. A failure to load the Settings shows on the Protected
paths message line only.

**Built: the Agent checkout roots panel**, under Excluded paths. The same shared panel:
the hint "Globs. Checkouts that match get the Agent checkout badge.", one mono row per
root, and "Add an Agent checkout root" validated as typed (`validateAgentCheckoutRoot`:
empty, not starting with `/` or `~/`, `/` or `~` itself, holding `..`, a `*` that is
not a whole component, or already listed). The default root carries a quiet mono **default** tag
and is removable like any other. The canvas's checkout count and its "exists" mark are
not drawn (Departures 42, 43).

**Built: the Volumes to ignore panel**, first in the right column. It lists every
Volume `listVolumes()` returns, ignored ones included, then any ignored UUID that is
not mounted now ("Not mounted"), so it can still be un-ignored. Each row is a native
`<input type="checkbox">` named **Ignore <mount> · <fs type>**, drawn as the canvas
box (a `--tone-toggle-edge` edge when clear, violet when checked, the 2px focus
ring), then the mount and fs type in mono and the size, with "LUKS" when encrypted.
The canvas draws a `role="checkbox"` button; the native input keeps the same name and
state. Toggling calls `setVolumeIgnored` and shows the Settings it returns; one toggle
is in flight at a time, and the boxes are disabled until the Settings load. "Detecting
Volumes…" shows while detection runs; a detection or write failure shows on a ruby
line under the list. No amber is drawn.

**Built: the Detectors panel**, under Volumes to ignore. One row per detector
`listDetectors()` returns (the Scan's real detectors, then `cache-remainder`), not the
canvas's names, in two columns: a dot in the detector's safety colour (emerald when its
space regenerates, amber when it is the user's call), the label, then a native
`<input type="checkbox" role="switch">` named by the label and drawn as the canvas
switch (a violet track when on, a `--tone-kept` slate track when off, the 2px focus
ring). A switch is on unless its id is in `disabledDetectors`. Toggling calls
`setDetectorEnabled` and shows the Settings it returns; one toggle is in flight at a
time, the switches are disabled until the Settings load, and a write failure shows on a
ruby line under the list. The hint reads "A detector that is off finds nothing from the
next Scan on." (Departure 40.)

**Built: the Scan panel**, last in the right column. Two number fields, each a native
`<input type="number">` labelled through `<label htmlFor>`, with its hint, its unit and
its default in mono beside it: **Scan cache age** ("A cached Scan older than this is
shown as stale.", hours, "default 24 h", 1 to 8760) and **Pre-selection staleness**
("Safe Items start ticked only if orphaned, or stale for longer than this.", days,
"default 14 days", 1 to 3650). A field saves on Enter and on blur. A value out of range
sets `aria-invalid`, shows the validator's copy in ruby and is not sent; a backend
refusal shows on the same line. Both apply to the Scan on screen at once, without
rescanning: a new cache age re-judges whether it reads as stale, and a new staleness
re-computes which Items start ticked, as of the time of that Scan, changing only the
ticks whose pre-selection flipped (D199, D200). Cache age never reuses a Scan in place of
walking (Departure 44).

**Built: the Remembered choices panel**, under Scan in the right column, beyond the
canvas. Its hint: "Safe Items you tick or untick start that way in the next Scan, even
after a restart. A choice goes once its Item has not been seen for 90 days. Your call
Items are never remembered." One row holds the count, its number in mono ("2 choices
remembered"), and a secondary **Forget remembered choices** button, disabled while the
count is 0 or a forget is in flight. A forget clears only the remembered choices (the
selection on screen stays) and shows the cyan line "Forgotten. The next Scan starts
from the pre-selection."; a failure shows on a ruby line instead. No amber is drawn.

### Literals the in-repo artboards add

They reuse the canvas copies' literals, plus tints of colours already in the
token table, drawn the way the canvas draws amber (a 0.1 fill and a 0.3 border):
cyan `rgba(6,182,212,0.1)` and `0.3`, emerald `rgba(16,185,129,0.3)`, ruby
`rgba(239,68,68,0.1)` and `0.12`, ruby `#ef4444` itself (`--accent-ruby`), and the
sheet backdrop `rgba(0,0,0,0.6)`. None is a token yet; add one when code needs it.

### States

The `docs/design/states.dc.html` artboard draws shared states on the Package
caches screen. Overview implements first run, scanning, empty, error and
permission denied as described above. It also implements the artboard's stale
data: the Scan's age, and a cyan hint with a Rescan once it is stale. The rows
are not dimmed (Departure 19).

Every built Category screen implements the same ladder through the shared
`CategoryScreen` shell, which filters the Scan of the selected Volume by rail
Category: scanning with Cancel, an error with Try again, the stale banner with
its own Rescan, a "Not measured" list for a detector denied permission, a
"Detector errors" list, the table, the screen's own empty state when the Scan
found nothing ("No build output found", "No package caches found", "No Docker
data measured on this Volume", "No app caches found") — never under a failed
detector of the Category, whose error then stands alone — and "No Scan yet"
before the first Scan of the Volume. Its rows implement two of the artboard's Category
row states: "built N days ago" on an emerald row left unticked because it is not
stale (D16, Departure 33), and protected, a toggle that is disabled and not
focusable, whose reason is read out, drawn as a slate dashed lock in place of
the box. A row that cannot be selected for another reason (Departures 41, 42) is
disabled the same way, with its own reason; on a protected row, the protected
reason is the one read out. Either kind that is already selected, from the
Overview or an earlier Scan, can still be cleared: its toggle stays enabled and
focusable, shows its tick and reason, and only clears, then disables again.
Clearing with Select all clears such emerald rows too; ticking never adds them.
The Overview card shows a slate lock and "N protected" (Departure 24). The
per-Item permission-denied row, with a command to run and Copy only, is not
built: a denied detector is listed as not measured instead.

Containers fills three of the shell's slots with its own states (see
[Containers](#other-rail-entries)): its "Not measured" line says the socket is
root-only, so only the gated prune is offered; a failed probe shows a ruby
"Couldn't measure Docker" alert with the error, in place of the "Detector
errors" list; and a Readings panel sits above the table, standing in for it
when the Scan has readings and no Items. The neutral empty state never says
"nothing to free".

## Departures from the canvas

Where the app knowingly differs from the canvas:

1. **An eighth rail entry, System & apps** (journal, coredumps, thumbnails, Trash,
   `~/.cache`, editor and browser caches), placed before History. Its icon is
   original, not taken from the canvas.
2. **No "Run & results" rail entry, and a review sheet before every Run.** On the
   canvas, Review plan goes straight to the Run artboard. Here it opens the review
   sheet, and the Run screen is reached from its **Start run**. On the Run
   artboard History is the highlighted entry.
3. **The Volume picker opens a listbox and has loading, error and empty states.**
   The canvas draws only the closed button, holding one Volume. The open listbox,
   its selected and active options, and the disabled "Detecting Volumes…",
   "Volume detection failed" (ruby), "No Volume detected" and "Every Volume is
   ignored" (with the reason "Un-ignore one in Settings to scan it.") states are
   not on the canvas; they follow the rail's selection and focus styles (see
   [Rail](#rail)). Neither is the failed state's reason line or its Retry, which
   borrows the canvas's Retry from the states artboard (see
   [Rail](#rail)).
4. **Rail entries carry no size or status trailer.** The canvas draws sizes and an
   amber dot on Snapshots; the current rail does not surface Scan totals there.
5. **Review plan has no size badge.** It is enabled when this Volume's Scan
   report is shown, at least one Item is selected and no Scan is running;
   otherwise it has an accessible disabled reason. Rescan is active when a
   Volume is selected and no Scan is running. The Overview header shows the app
   version in its meta line instead of the canvas's `last scan …` line (the
   canvas draws no version).
6. **The selected rail entry has a leading violet bar.** The canvas draws only the
   tint, the text colour and the weight.
7. **Amber cards use `Choose items` instead of a toggle.** An all-amber
   Category needs Item-by-Item opt-in; a mixed card's emerald toggle affects
   only its regenerating Items.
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
11. **"Slate" (inert) is drawn in `#8b93a1`** (`--text-muted`), lighter than the
    canvas's gray-500 `#6b7280`, which is under WCAG AA on the dark surfaces
    (4.12:1 on `--bg-app`, D290). The role keeps its "Slate" name.
12. **The body line-height is 1.5**, where the canvas uses `normal` (about 1.2 for
    Inter). Every line of text is taller than drawn: a rail entry is about 39px
    (21px line + 18px padding) against the canvas's 35px, and the header is 102px
    against about 92px (see 10).
13. **Settings is reached from the rail footer.** The canvas has no entry for it.
    A **Settings** entry (sliders icon) sits at the very bottom of the rail, under
    the Volume picker and a hairline, outside the eight-entry list. It is not part
    of the list's roving tabindex, so the section order and its arrow-key
    behaviour do not change, and it stays in reach from every screen. A ninth list
    entry was rejected because Settings is not a kind of space; a header button,
    because the header's actions belong to each screen.
14. **Gated Steps show the helper op, not a shell line.** The canvas's Run artboard
    draws `paccache -rk1 && paccache -ruk0` as what the Gate runs, and `snapper
    list` as a user Step. Root runs only `leteo-helper` with a typed op (D10, D12),
    and snapshots are listed through it (D18), so the in-repo artboards show the
    `pkexec` line, the op and the commands the helper builds, and draw snapshot
    listing as a gated Step.
15. **Orphan packages are removed with `pacman -Rn`**, not the canvas's `-Rns`, so
    only the listed packages go (D34).
16. **The Volume picker's second line is a lock and used/free, not "LUKS · size".**
    The canvas draws `LUKS · 1.9 TB` in Inter: the word "LUKS" and the Volume's
    total size. The app draws a small lock (with a visually hidden "LUKS") and
    `… used · … free` in mono, because sizes are machine values and how full a
    Volume is matters more to a cleaner than its size. The in-repo artboards still
    copy the canvas line.
17. **Capacity stat values use mono.** Sizes and counts are machine values,
    including the four stat figures that the canvas draws in the heading face.
18. **The snapshot note describes possible pinned data.** It does not repeat the
    canvas's promise that Leteo adds a snapshot Step; the current Overview only
    links to Snapshots.
19. **A stale Scan is not dimmed.** The states artboard dims a stale Scan's rows
    until a Rescan. The Overview leaves its data at full strength and selectable,
    and puts the Scan's age above the Capacity panel, with a cyan banner and a
    **Rescan** once it is stale. Dimming would read as disabled, and the sizes
    are still the last ones measured. The age sits in the body, not in the header's
    meta line, which keeps the version (see 5).
20. **Dry-run results follow the backend's result kinds.** `unreadable` is shown
    as "unreadable" in ruby with the backend error verbatim, rather than the
    artboard's generic "permission denied". `symlink`, `resolves-elsewhere`,
    `device-changed` and `device-unknown` are "changed since the Scan" in ruby,
    with the affected path (and resolved path when supplied).
    A gated Step is "asks for your password through polkit" in amber, or "needs
    the installed package" in slate when the helper is missing (D175).
21. **No "run it yourself" command or Copy control appears in the dry run.** The
    artboard draws them for a permission-denied result, but the backend does not
    produce that command. The sheet does not invent one (D156).
22. **Review-sheet gated rows show the backend's `display` and helper op.** They
    carry the amber "gated · admin" badge, but omit the artboard's hard-coded
    `pkexec` line and commands derived from the op. This follows Departure 14:
    root execution is a typed helper op. The Run screen's Gate card shows the
    `pkexec` line and the commands the backend sends when the Step is reached
    (D172).
23. **A protected dry-run result warns of a whole-Run refusal.** The sheet shows
    a ruby note that the backend will refuse the Run, while Start run stays
    enabled. The backend performs the refusal (D132), rather than silently
    leaving out the protected Step as the artboard depicts. The resulting error
    is held by the Run store (D158).
24. **Protected paths are absolute and must exist, and the lock is on the Overview
    card for now.** Settings draws `~/…` entries and an amber "not found · kept"
    state. M2 accepts neither: an entry must be absolute and something must be at
    it when it is added, or **Add** reports the ruby error (D140). There is no
    emerald "exists" hint, since the check runs on **Add**, not as the user
    types. Every built Category screen draws the per-row slate lock (see States);
    Snapshots and Large files & games wait for theirs. An Overview card with protected Items shows a slate lock and "N
    protected" in mono in its footer, after the badges, and its emerald toggle
    leaves those Items out. The artboard has no line for a removed path. A Scan
    marks Items protected when it runs, so removing a path does not unlock them
    until the next Scan (D143). Once a remove succeeds, the panel says so in a cyan
    line under the list. The line has no action; Rescan stays on the Overview.
25. **An in-use Step has Retry but no Skip.** The run-states board draws both. The
    Run does not pause on an in-use Step; it ends it held and goes on (D136), so
    there is nothing to skip. Retry re-opens review rather than retrying in place
    (D164).
26. **Retired.** It recorded that the Run screen had no Authenticate and no "Root
    will run" well. Gated Steps now run through `pkexec` (D172), and the Gate card
    draws both Gate states (see [Run](#run) and Departure 35).
27. **A stopped Step shows no "removed before the stop" figure.** The board's
    caption names what was removed before the stop. The backend counts deleted
    bytes only for a `done` Step, so it reports 0 for a stopped one; the row reads
    "Stopped by you" and leaves the size blank rather than show a false 0. Space
    the Step did free before the stop still shows in Free space gained, which is a
    `df` reading.
28. **Retired.** It recorded that the Run had no "Waiting on you" pill. A Run now
    waits on the user at each Gate, and the pill reads Waiting on you in amber
    while it does (D172); the pill has no pulsing dot (Departure 34). Failed and
    Incomplete are still not on the board: they say that some Step failed, or was
    skipped, held or not run.
29. **Retired.** A Run on btrfs now waits for the Volume to settle, re-reading
    `df` until the final reading, and the Run screen shows the countdown and
    the interim figures while it does (D275, Departure 66). The pill reads
    Settling only during that wait; a Run that has ended reads Finished,
    Failed, Stopped or Incomplete. Its original text, kept for the record:
    **No countdown and no second `df` reading while settling.** The Reconciliation
    is one reading pair taken when the Run ends (D146), so there is no final
    reading to count down to. A Run flagged `mayStillBeSettling` shows its figures
    with a line saying free space may still be settling. The pill reads Settling
    only when every Step ended Done; a Step outcome always wins, so a failed,
    stopped or incomplete Run keeps that pill on btrfs too (D165).
30. **Retired.** The Run screen now has the Pinned by snapshots panel, its
    `snapshot-list` and `qgroup-show` readings and **Prune selected** (D277; see
    [Run](#run) and Departures 67, 68). Its original text, kept for the record:
    **No snapshot-pinning panel.** The Reconciliation board lists snapper snapshots
    that may pin the space not yet returned, with **Prune selected**. Listing and
    deleting snapshots are gated helper ops; Gates now run (D172), but the panel,
    its `snapshot-list` and `qgroup-show` readings and **Prune selected** are not
    built yet.
31. **No header eyebrow.** The canvas's Run header carries a `history / run <date>`
    eyebrow over the title. The shared Header has no eyebrow slot, and the screen
    shows only its title; an optional eyebrow can be added to Header later without
    changing the other screens.
32. **The recurrence tip has no "Add to ~/.zshenv" button.** The Build artifacts
    artboard draws it beside Copy. Leteo never edits shell config (D21), so the
    tip offers **Copy** only. The snippet is always selectable mono text: when
    the clipboard is unavailable, a status line says so and asks the user to
    select it and copy it by hand (D171).
33. **Not every row starts ticked.** The artboard draws all its emerald rows
    ticked. Only an orphaned or stale emerald Item starts ticked, as core's
    `preselected` says (D16); the screen never ticks a row itself. A recent
    build is emerald but unticked, with "built N days ago" under its path. A
    Stale worktree flag does not tick its row either (D87, D166).
34. **Nothing pulses while a Gate waits.** The run-states board draws a pulsing
    amber dot (`pulseglow`) in the Waiting on you pill. The pill is a static amber
    pill with no dot, because the Run screen's motion is limited to the running
    ring, the Reconciliation bar and the settle wait's progress fill (D275), and
    `src/styles/styles.test.ts` holds that allowlist. The waiting Step's badge and lock glyph say that it waits, so
    nothing relies on motion. Authenticate takes the board's own colours as tokens
    (`--tone-decision-strong`, `--tone-on-decision`) rather than reusing
    `--tone-decision*`, and the card's border and fill are
    `--tone-decision-edge` and `--tone-decision-card` (D179).
35. **The Gate card sits in its Step's row and shows what the backend sends.** The
    board draws the Gate cards in a column of their own, with the Step's size in
    the card heading. The app opens the card under the waiting Step's title, and
    the row keeps the size. The well's first line is the event's `launch` verbatim
    (`/usr/bin/pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper`,
    D184), not the board's bare `pkexec`,
    and the op line is the op's JSON as the backend sends it rather than the
    board's `paccache-trim {"keep": 1, …}`. The heading reads "Needs admin
    rights" with no title, where the board writes the Step's title before it and
    agrees the verb with it ("Journal logs need", "Pacman package cache needs").
    Titles come from the backend, so the card cannot inflect them; the title
    already sits in the row above the card and names the card's region
    (`Gate: <title>`). The app draws no helper-missing card (Departure 39).
36. **A running Gate says a Stop does not cancel it.** The run-states board
    draws no running Gate and no stop message. The app adds a cyan note to a
    running Gate's row, and a Gate-specific message once Stop is pressed: a Stop
    never signals a launched Gate (D174), so only the polkit dialog cancels it,
    and without the copy nothing on the screen said so.
37. **A Gate that polkit refused reads "polkit denied or could not ask".** The
    run-states board captions it "Skipped · polkit denied the request". `pkexec`
    exits 127 both when polkit refuses and when it could not ask at all, as with
    no authentication agent running or a helper it cannot exec, and the two
    cannot be told apart (D173). The row's detail names both, so a user who
    never saw a dialog is not told they were denied (D182). The wire reason
    stays `polkit-denied`, and History still reads "skipped · gate".
38. **The Gate card says Leteo never sees the password.** The run-states board's
    hint names only the polkit action. The brief for this feature requires the
    gated Step to say "The system will ask for your password; Leteo never sees
    it" beside what root will run, before Authenticate, so the installed card's
    hint opens with that sentence. It agrees with AGENTS.md §2: polkit asks, and
    nothing in Leteo reads the password (D184). The Stop message and the running
    Gate's note still never mention a password.
39. **A Gate whose helper is missing opens no card.** The run-states board draws
    a "Needs the installed package" card with **Skip** only, which would stop the
    Run at every such Gate until the user dismissed a Step that can never run.
    The app ends the Gate Skipped at once, with "needs the installed package:
    leteo-bin from the AUR, or the .deb or .rpm" as its detail, sends no
    `gate-waiting`, shows no "Waiting on you" pill and announces nothing, and the
    Run goes on to the next Step (D187). The Review sheet's dry run already labels
    the Step the same way before the Run starts, and its hint says gated Steps
    will be skipped.
40. **No rows for detectors that do not exist.** The Package caches, Containers
    and System & apps artboards draw rows the Scan cannot produce: Gradle,
    Maven and NuGet, Podman and libvirt.
    The Go build and module caches now exist (D280), and differ from the
    artboard: `go clean -modcache` is shown with the cache's path as a trailing
    `# <path>` comment, and only once a probe reports that path, which nothing
    does yet; until then the module cache's command is `chmod -R u+w -- <path>
    && rm -rf --one-file-system -- <path>`. Their age is unknown, so neither
    starts ticked.
    The journal and coredumps now exist (D239), and differ from the artboard: the
    journal row is amber, the user's call, not a pre-selected Gate, and its command
    is `/usr/bin/journalctl --vacuum-size=<bytes>`, with the 500 MiB target in
    bytes, not `--vacuum-size=500M`; a journal at or under its target, or an empty
    coredump directory, draws no row.
    The uv and pip caches now exist (D234), and differ from the artboard: their
    commands pin `--cache-dir <path>`, not bare `uv cache clean` and
    `pip cache purge`, and their age is unknown, so neither starts ticked.
    The pacman cache and the AUR caches (paru, yay) now exist (D213, D221), and
    differ from the artboard: the pacman row is emerald with the amber lock, not
    amber, and shows `CleanMethod::display()`, `/usr/bin/paccache -r -k 1 &&
    /usr/bin/paccache -r -u -k 0`, not `paccache -rk1 && paccache -ruk0`; the AUR
    rows show `rm -rf --one-file-system -- <path>`, and none starts ticked, so the
    artboard's "Orphaned: yay is no longer installed" row is not built. Each
    screen shows only the Items its Category's results hold, and draws no sample
    or placeholder row for the rest. Each missing detector is a deletion path or
    a privileged op, so adding one is a Gate of its own. The "Needs admin rights"
    Section of System & apps appears only when the Scan finds orphan packages,
    system Flatpak runtimes, a journal over its target or core dumps.
41. **Only an Item with an identical twin cannot be selected.** The artboard
    draws each prune with its own toggle, and since D284 so does Leteo: Items that
    share a path, such as every Docker or Podman row, are each selected by a key
    qualified with their detector and label, and the toggle's name says which
    ("Include Volumes at /var/lib/docker"). Only an Item whose path, detector and
    label another Item of the Scan also has, in any Category, is shown with its
    command but cannot be selected: its toggle is disabled, the reason "Another Item
    at this path is of the same kind, so Leteo cannot select this one alone." is
    shown under the row and read out, and Select all leaves it out. The Overview
    card and seeding apply the same rule (D192). The artboard has no such state.
42. **rustup toolchain rows, and the pacman cache without `paccache`, cannot be
    selected.** The artboard draws them as amber
    rows to opt in to. `rustup` is not yet a program a Plan may run (D59), so a
    ticked toolchain would make Review plan fail. Each toolchain row is shown with its
    `rustup toolchain uninstall <name>` command, stays amber, and has a disabled
    toggle whose reason, that Leteo cannot run `rustup toolchain uninstall` yet, is
    read out. Allowing it adds a deletion path, so it waits for approval. The pacman
    cache row is shown, not selectable, the same way on a host without `paccache`:
    the Scan sets the Item's `unavailable`, and its reason, the pacman-contrib hint
    "paccache is not installed. Install pacman-contrib to trim the pacman cache.",
    is read out on the disabled toggle (D220). The artboard has no such state.
43. **No "no project pins this" flag yet.** The Package caches artboard flags
    unpinned toolchains (D15) with a tooltip on what the pin index does not cover.
    Core now computes the flag after the walk, as each version Item's
    `toolchain.unpinned`, resolving directory names, aliases, mise backend names
    and the Scan's denied directories (D230). It is not shown: the Scan reads no
    manager's global default yet, so every flag is `false`, and Package caches
    passes none. No toolchain is labelled unpinned and none is ticked because of
    it.
44. **Group labels come from the screen.** The Build artifacts artboard groups by
    Project, and the other artboards draw no grouping control. The Category table's
    middle Group by option and its fallback group take their labels from the
    instance: Project and "No project" on Build artifacts, **Tool** on Package
    caches and **Kind** on Containers (both the Item's label), and **Section** on
    System & apps ("Your account" and "Needs admin rights"). Build artifacts is
    unchanged.
45. **The title is "System & apps".** The artboard titles the screen "System and
    apps". The header and the table's label use "System & apps", the rail label
    D14 named, so the entry and its screen read the same.
40. **Detector rows come from the real registry.** The Settings artboard lists its
    own detector names. The Detectors panel draws one row per detector
    `list_detectors` returns: the Scan's `REGISTRY`, in its order, then
    `cache-remainder`, each with its label and safety dot. A detector the artboard
    names that does not exist has no row (as Departure 34), and one it leaves out
    still gets its switch.
41. **"Applies from the next Scan" is cyan and in sentence case.** The artboard
    draws the header line in grey and lower case. It is a hint, so it takes the
    cyan hint tone, and it starts with a capital like the rest of the screen's
    copy. It replaces the version in the meta line on this screen only.
42. **No exists or not-found status on Excluded paths and Agent checkout roots.**
    The artboard marks each entry "exists" or "not found · kept", and the new
    excluded path "Exists · a directory". Neither list needs its paths to exist
    (D196, D202) and the checks are lexical, so nothing tells the webview what is
    on disk; showing a status would take an adapter-side existence check returned
    with the Settings. Protected paths keep their own rule (Departure 24).
43. **No checkout count.** The artboard shows "14 checkouts" beside the default
    Agent checkout root. Counting needs a walk of the root, which Settings does not
    do; a matching checkout is shown by its badge after a Scan instead.
44. **"Scan cache age" is a stale-display threshold.** The artboard's hint says to
    "reuse a Scan younger than this instead of walking the Volume again". The app
    never reuses a cached Scan in place of a walk: a cached Scan is shown as it was,
    and the threshold only decides when it reads as stale and offers a Rescan
    (D127, D201). The hint says so.
46. **The review sheet fills the main area.** The artboard draws the sheet 760px
    wide on a 1440px canvas. Real Steps carry long paths, and a `cargo clean`
    with its manifest, target dir and build-dir pin wrapped onto three or four
    lines at that width. The sheet now covers the main area beside the rail, at
    least 760px and at most 1200px, and never wider than the window. The rail
    stays visible, so the sheet still reads as a layer over the Overview.
47. **Privileged actions show each argv.** The History artboard shows an entry's op
    and args only. Each command the op built is shown under it, one `<code>` per
    argv with its elements joined by a space (`/usr/bin/paccache -r -k 1`), so the
    log shows exactly what ran as root. A refusal has no argv and shows none.
48. **Args are camelCase compact JSON.** The artboard writes
    `{"keep": 1, "keep_uninstalled": 0}`. The helper writes args camelCase, and
    the panel shows them as compact JSON text (`{"keep":1,"keepUninstalled":0}`),
    or verbatim when the helper cut a refusal's args to 1 KiB.
49. **No bytes per entry.** The artboard ends some entries with a size
    (`· 131 GB`). An audit line records no size, so the meta line is
    `uid N · exit N` and its exit statuses; the Run the entry links to carries
    the sizes.
50. **Query ops are entries like any op.** The artboard lists a `snapshot-list {}`
    op. The helper now runs `snapshot-list` and `qgroup-show` as read-only queries
    (D240), and the panel shows the `snapshot-list` and `qgroup-show` entries the
    audit log holds, like any op, with the argvs each one captured.
51. **A failed entry is ruby, like a refused one.** The artboard draws only ok
    (emerald) and refused (ruby). A `failed` result is an error too, so its badge
    takes the same ruby tone. A refused entry still shows `exit N`, and its reason
    on its own line rather than in place of the exit.
52. **Each entry links to its Run.** The artboard has no link. An entry inside a
    Run's time window has a **Show the Run of <date>** button that opens that
    Run's row and focuses its toggle; one outside every window reads "No matching
    Run" (D207).
53. **Not-measured and negative Runs.** The artboard has neither. A Run whose freed
    reading is missing draws a short slate marker on the zero line, and its title
    and the summary say "not measured", never `0`. A Run during which the Volume
    lost space draws no freed bar; its not-yet-returned part, if any, rises from
    the zero line, and its title, summary and direct label carry the `−` value.
54. **The chart draws at most 12 Runs.** The artboard draws all nine of its Runs.
    The chart draws the newest 12 and its summary says "last 12 of N Runs"; the
    table below lists every Run (D212).
55. **Tick labels choose their unit.** The artboard labels the panel "Space freed
    per Run · GB" and its ticks in GB. The label drops "· GB", and each tick is
    formatted like every other size (`formatBytes`), so a machine that freed
    megabytes does not read "0 GB" on every gridline.
56. **No new tokens for three artboard colours.** The artboard's 0.55-alpha amber
    hatch stripe, `#fca5a5` refused text and `#e5e7eb` op text have no token. The
    hatch stripe uses `--tone-decision` on a `--tone-note-edge` ground, the
    refused and failed text `--tone-error`, and the op text `--tone-text`.
57. **Snapshot configs share one table.** The Snapshots artboards draw a config
    switcher above the table. The app lists every config's snapshots in one
    table, grouped by Config, with a Config column, so no config is out of sight.
58. **A snapshot's path is `snapper:<config>/<n>`.** The artboards' path column
    shows the snapshot's subvolume path. That path is not known without reading
    more of the snapper config file than its `SUBVOLUME` mount point (D251), so
    the row shows the identifier `snapper:root/412` instead (D247). The Will run line is the exact
    `snapper --config root delete` command.
59. **No "may pin this" marks and no not-yet-returned total.** With quotas off the
    artboard marks candidates "may pin this" and the panel shows the space
    deleted but not yet returned (D18). Both need the last Run's Reconciliation,
    which the screen does not read, so neither is built; the screen says only
    that sizes need quotas, which Leteo does not enable.
    *Retired by D297:* the screen now marks the newest checkable Run's pinning
    set "may pin this" in an amber Pins column and names that Run's Not yet
    returned total in a cyan note.
60. **No Snapshots keyboard hints.** The Snapshots artboard's key legend offers
    `Shift ↑ ↓` to extend a range and `C` to copy the command. Neither is built,
    and the screen draws no key legend.
61. **Steam game rows are built but not fed, and Move opens the storage
    manager.** The Large files & games artboard lists Steam games with "Move in
    Steam" and "Uninstall in Steam". The app builds both on every `steam-game`
    Item, through `tauri-plugin-opener` and a capability that allows `steam://*`
    and nothing else (D276). When Steam isn't installed, both are disabled with a
    cyan hint. No engine feeds `steam-game` Items yet (D272), so game rows don't
    appear in the running app. "Move in Steam" opens `steam://open/storage`,
    core's `STEAM_MOVE_URL`, not the artboard's
    `steam://nav/games/details/<appid>`. Neither URL has been checked against a
    real Steam client. Proton prefixes and shader caches have no Section of their
    own and fall under Other (D273). Steam's library files are left out of the
    largest unclaimed files: Leteo never edits Steam's files (D17, D258).
62. **"Move…" is the user's own Step, not a Gate.** The artboard offers "Move…"
    on VM images and unclaimed files and badges the copy-verify-remove Step
    "Gate". The app builds "Move…" on those rows only, never on an AI model. The
    Step runs as the user, so it is not a Gate: it needs no admin rights, and in
    this app "Gate" means polkit (D172). The panel, the Review sheet and the Will
    run panel show it in the amber decision tone with a **Move** badge. It is never
    counted as gated, and its copy never mentions polkit (D262). The user approves
    it at the Review sheet, where its exact commands are shown, and the Plan
    fingerprint binds that approval to them. The Run adds no pause before the `rm`.
    Its final `rm -- <source>` is the one deletion path covered by the approval
    this feature was commissioned under (D261). An image the user cannot remove,
    such as one under `/var/lib/libvirt/images`, cannot be moved (D263). The
    panel's heading reads "Move to another Volume", not the artboard's "Move".
63. **A file is removed with `rm -rf --one-file-system --`.** The artboard shows a
    file's command as `rm <path>`. VM image and largest-unclaimed-file Items use
    `RemoveTree`, the method every walked Item uses, so the Will run line is the
    exact `rm -rf --one-file-system -- <path>` that runs. A file-only method is a
    new deletion code path that waits for approval (D256).
64. **The Move commands carry their flags, a sync and `--`.** The artboard shows
    three bare lines: `cp <src> /mnt/data/VMs/`, `cmp <src> <dst>` and
    `rm <src>`. The app shows the four argvs that run, in order, each quoted as
    the Plan displays it (D264):
    `cp --no-dereference --no-target-directory --no-clobber --sparse=auto --preserve=timestamps -- <src> <dst>`,
    `sync --data -- <dst>`, `cmp --silent -- <src> <dst>` and `rm -- <src>`.
    `cp` names the full destination rather than the folder. `sync` flushes the
    copy before `cmp` reads it back. Each command runs only once the one before
    it has exited 0. On the Run screen, a failed or stopped move names its stage
    and says the source was kept and where the copy was left. That copy is never
    deleted (D267).
65. **The folder is typed, and no target starts checked.** The artboard draws
    `/mnt/data` already checked, with the folder `/mnt/data/VMs/` only inside
    the `cp` line and no way to choose it. The app checks no target until the
    user picks one that fits. It then shows a **Folder** text field, pre-filled
    with that Volume's first mount target and editable. The folder must already
    exist: Leteo never runs `mkdir`, and the hint says so. There is no folder
    chooser, since a native dialog needs `tauri-plugin-dialog` and a
    `src-tauri/capabilities/` change, both AGENTS.md §6 Gates (D265).
66. **The settling Reconciliation says "interim reading" and names the Volume's
    own commit interval.** The Reconciliation board's Settling state (D275)
    differs in these ways:
    - Free space gained's sub-line reads `interim reading +X`, not
      `first reading +X`. The figure is the latest good reading, re-read every
      5 s, so after the first poll it is no longer the first.
    - The copy reads "every `C s` on this Volume", not "every 30 s by default".
      C is the largest `commit=` across the touched mounts, so a Volume mounted
      with `commit=120` says 120 s. At N = 0 the copy reads "Taking the final
      `df` reading…" rather than "in 0 s".
    - The bar runs from 0 to the deadline, the commit interval plus 10 s, not to
      the commit interval: that is when the final reading is taken.
    - The panel has no "Settling" dot label over the figures; the header pill
      carries Settling. Deleted has no "N of M steps ran" sub-line.
    - The bar's track is `--tone-hint-fill`, not the board's near-transparent
      white, with no border.
67. **Pinned snapshots have amber toggles, none pre-selected.** The Reconciliation
    board's Pinned by snapshots panel draws grey checkboxes that turn violet when
    ticked, with two snapshots already ticked. A snapshot is the user's decision,
    so each row's toggle is amber (`--tone-decision`), as on the Snapshots screen,
    and every one starts unpressed (D18, D277). The panel's selection is its own
    and does not touch the Overview's. The panel also differs in layout: it is
    headed "Pinned by snapshots", not "46 GB not yet returned: snapshots may be
    holding it"; each row shows the `snapper:<config>/<n>` path (Departure 58),
    description and date, with no Type column; and Not yet returned is a separate
    total.
68. **The snapshot check is a post-Run query Gate, not a Plan Step.** The board
    draws the panel already "listed by snapshot-list {}", and its **Prune
    selected** "Adds a gated Step to this Run", drawn as a queued gated
    `snapper-delete` Step under the panel. The Plan is fingerprinted, its Steps
    are what `RunReport` and History record, and a Plan never holds a query op, so
    neither the listing nor the prune is added to the Run (D277). The listing is a
    row the Run screen appends to its Steps list once the Run has ended, "Check
    snapper snapshots pinning freed space", using the Snapshots screen's listing
    Gate and `list_snapshots`. It never lists without the user's Authenticate and
    is not recorded in History. **Prune selected** opens the review sheet for a
    new Plan, and the prune is a Run of its own.
    *Amended by D295 and D296:* History offers the same Gate and panel on a
    recorded Run, under **Check pinned snapshots** in its expanded row, and
    **Prune selected** opens the review sheet in place instead of returning to
    the Overview. The check is still not a recorded Step.
69. **The review sheet can approve every gated Step at once.** The board has no
    such control: each Gate waits on its own card in the Run. A Plan of a dozen
    orphan packages meant a dozen Authenticate clicks, though polkit itself asked
    only once (`auth_admin_keep`, D11). The sheet adds an amber, unticked checkbox
    beside the hint; approved Gates show no card, and their rows go from Queued
    to Running like any Step's (D285).
70. **Every screen's header ends with a Plan tray.** The canvas draws Review plan
    only in the Overview header. Here a small "Plan" label over "N Items · size"
    in mono and violet, then Review plan, sits on every screen, so the Plan can be
    reviewed from anywhere (D289). The button still has no size badge (5).
71. **A Category screen's Update plan is Review plan.** It opens the review sheet in
    place over the Category screen instead of returning to the Overview, and the
    Selected panel adds a "Plan total" line beside the screen's subtotal (D289).
72. **A Step can be left out at review.** Each Step row carries a quiet slate Leave
    out button under its size; after a dry run an amber row offers "Leave out N
    Steps that won't run", and a cyan note says what was left out. Gated rows keep
    the backend `display` in view and put the helper op under Details (refines 22).
73. **Content type is never under 12px.** The canvas draws section labels at 10px
    and second lines at 11px. `--text-2xs` is 11px, for uppercase mono labels and
    badges only, and `--text-xs` is 12px (D290).
74. **The Overview card's privilege tag is an amber lock reading "gated · admin"**,
    where the canvas draws a slate `sudo` tag (D290).
75. **The Gate card folds the helper op and commands under Details**, where the
    canvas shows the whole well open. The `pkexec` line and the hint stay in view.
76. **The Overview notes remembered choices, and a finished Run offers Rescan now.**
    A quiet line under "Scanned …" reads "Kept N choices from your last Plan" when
    the last seed took any (D287); a done or failed Run's header holds a secondary
    Rescan now where Stop run sat (D288).
77. **The Reconciliation explains its gap.** The canvas has no such panel. When a
    finished Run has gap causes, a folded `<details>`, "Why hasn't all of it come
    back?", sits under the split bar. Each cause is a row: a title, its size in
    mono on the right ("unknown", never 0), one line in `--tone-subtle`, and cyan
    hints, e.g. "Closing `firefox` (pid `41`) frees about `20 MB`." with each
    machine value in mono, or "N processes could not be inspected". Only a cause
    that comes back on its own (settling, files held open) draws its size amber;
    the rest are slate; nothing is ruby. When the panel lists settling or
    compression, the older one-line notes are not repeated (D293, D294).
78. **Scanning shows a meter.** The canvas draws none. A thin cyan bar on
    `--tone-hint-fill`, filled through `--share`, labelled in mono "about N% of
    used space", held at 99% until the walk ends, with the elapsed time and no
    ETA; its fill animation is off under reduced motion (D300).
79. **"Found so far" while Scanning.** The canvas has no early-findings state. The
    early Category totals are listed largest first, labels in the subtle tone and
    sizes in cyan mono with `≥` for a lower bound, with no toggle, link or
    selection colour, because they are never Plan input (D299).
80. **A cancelled Scan is an inert panel.** "Incomplete — Scan cancelled" in slate,
    not ruby (a cancel is not an error), holding the counted figures, "Found before
    the cancel", "Finish a Scan to plan." and a primary **Scan <mount point>**. A
    held completed report stays below it (D301).
81. **Free after plan can read "up to".** The canvas draws a bare number. On btrfs
    with snapper or a compressing mount an amber "up to" in `--text-md` precedes the
    value; the reclaim segment gets a 1px amber inset edge and its legend an amber
    mono "up to". With unknown sizes the values carry an inline `≥` (D303).
82. **Capacity notes.** The canvas has nothing under the Capacity legend. Leteo adds
    `--text-sm` lines there: amber when a figure may be wrong (snapshots may hold
    space, snapshots of unknown size), cyan for hints (compression, a Move that
    stays on the Volume) (D302, D303, D304).
83. **Snapshots on a cached report.** Replacing the Scan-first refusal, a listing on
    a cached report adds "The rest of this Volume is from its last Scan, so a Plan
    here holds only the snapshots just listed. Scan to plan the rest." with a
    secondary **Scan** and a primary **Review N snapshots** (D298).
84. **Settings has a Remembered choices panel**, last in the right column: a hint,
    the count with its number in mono, and a secondary **Forget remembered
    choices**, disabled at 0 or while a forget runs. Success reads in cyan,
    failure in ruby; no amber (D305).
85. **Snapshots say how much they can hold.** The canvas has no such figure. When
    the Run measured it, the gap panel's snapshots row reads "at most X" in mono,
    in place of "unknown". The Pinned by snapshots panel sets a second figure,
    "Snapshots can hold at most", beside Not yet returned in the same type, and
    adds a `--tone-subtle` line saying pruning cannot return the rest (D306).
86. **A failed or stopped removal shows what it removed.** On the Run screen a
    stopped Step keeps its size column empty unless it was measured to have
    removed something. History's result text gains "· X removed" after "failed ·
    exit N" or "stopped" (D307).
87. **Read-only folders are hinted.** The canvas has no such line. An Item whose tree
    holds a non-empty read-only folder shows a cyan line, "Holds read-only folders,
    so removing it may fail partway.", under its command in the Category table
    (`.category-table__note`) and under its Step in the review sheet
    (`.review-sheet__step-hint`, `--text-xs`). It only warns: the row stays
    unticked and the command is unchanged (D309).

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
