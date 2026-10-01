# Design

Leteo uses the Demeteo design system: dark only, glass panels on a near-black
background, colour by meaning, and a mono face for anything a machine produced.
This document is the reference for how that system is applied here.

## Source of truth

The design canvas is the source of truth:
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>

The canvas needs a browser. Its three artboards are copied into
[docs/design/](design/README.md), which also explains how to read them. Use those
copies when the canvas can't be opened.

**If this doc and the canvas disagree, the canvas wins.** Fix this doc (and
`src/styles/tokens.css`) to match, and record the change under
[Departures from the canvas](#departures-from-the-canvas) if the code still
differs.

## Rules

- `src/styles/tokens.css` is the only file under `src/` that holds a hex colour.
  Everything else reads tokens through `var(--…)`.
- Components colour by meaning: use a `--tone-*` token, not an `--accent-*` one,
  whenever the colour says something.
- No `style=` props for colour, font or spacing. Icons are inline SVG in
  `src/components/icons.tsx` and draw with `currentColor`.
- Cards and panels use the `.glass-panel` surface: `--bg-panel`, a hairline
  `--border-glass`, `--radius-panel` and a 12px backdrop blur.

## Tokens

Every custom property defined in `src/styles/tokens.css`. "Copied" means copied
from Demeteo `src/App.css` (`:root` and `@theme`); "added" means Leteo defines it
and Demeteo does not.

| Token | Value | Source |
|---|---|---|
| `--bg-app` | `#08090c` | copied from Demeteo `src/App.css` |
| `--bg-sidebar` | `#0d0f14` | copied from Demeteo `src/App.css` |
| `--bg-well` | `#050608` | copied from Demeteo `src/App.css` |
| `--bg-panel` | `rgba(18, 22, 30, 0.92)` | copied from Demeteo `src/App.css` |
| `--bg-panel-hover` | `rgba(28, 34, 46, 0.85)` | copied from Demeteo `src/App.css` |
| `--bg-input` | `rgba(10, 12, 16, 0.6)` | copied from Demeteo `src/App.css` |
| `--border-glass` | `rgba(255, 255, 255, 0.05)` | copied from Demeteo `src/App.css` |
| `--border-glass-focus` | `rgba(139, 92, 246, 0.4)` | copied from Demeteo `src/App.css` |
| `--radius-panel` | `12px` | copied from Demeteo `src/App.css` |
| `--accent-violet` | `#8b5cf6` | copied from Demeteo `src/App.css` (Demeteo's `--accent-purple`) |
| `--accent-violet-glow` | `rgba(139, 92, 246, 0.25)` | copied from Demeteo `src/App.css` (Demeteo's `--accent-purple-glow`) |
| `--accent-cyan` | `#06b6d4` | copied from Demeteo `src/App.css` |
| `--accent-cyan-glow` | `rgba(6, 182, 212, 0.25)` | copied from Demeteo `src/App.css` |
| `--accent-emerald` | `#10b981` | copied from Demeteo `src/App.css` |
| `--accent-emerald-glow` | `rgba(16, 185, 129, 0.2)` | copied from Demeteo `src/App.css` |
| `--accent-ruby` | `#ef4444` | copied from Demeteo `src/App.css` |
| `--accent-ruby-glow` | `rgba(239, 68, 68, 0.2)` | copied from Demeteo `src/App.css` |
| `--accent-amber` | `#f59e0b` | added (Tailwind amber-500) |
| `--accent-amber-glow` | `rgba(245, 158, 11, 0.2)` | added (amber-500 at 20%) |
| `--slate-300` | `#cbd5e1` | added (Tailwind slate-300) |
| `--slate-400` | `#94a3b8` | added (Tailwind slate-400) |
| `--slate-500` | `#64748b` | added (Tailwind slate-500) |
| `--tone-safe` | `var(--accent-emerald)` | added |
| `--tone-decision` | `var(--accent-amber)` | added |
| `--tone-primary` | `var(--accent-violet)` | added |
| `--tone-primary-glow` | `var(--accent-violet-glow)` | added |
| `--tone-hint` | `var(--accent-cyan)` | added |
| `--tone-error` | `var(--accent-ruby)` | added |
| `--tone-inert` | `var(--slate-500)` | added |
| `--tone-label` | `var(--slate-400)` | added |
| `--text-primary` | `#f3f4f6` | copied from Demeteo `src/App.css` |
| `--text-secondary` | `#9ca3af` | copied from Demeteo `src/App.css` |
| `--text-muted` | `#6b7280` | copied from Demeteo `src/App.css` |
| `--text-dark` | `#1f2937` | copied from Demeteo `src/App.css` |
| `--font-heading` | `"Outfit", sans-serif` | copied from Demeteo `src/App.css` |
| `--font-sans` | `"Inter", -apple-system, sans-serif` | copied from Demeteo `src/App.css` (`@theme`; Demeteo's `:root` calls it `--font-ui`) |
| `--font-mono` | `"Fira Code", "JetBrains Mono", monospace` | copied from Demeteo `src/App.css` |
| `--transition-fast` | `0.15s ease` | copied from Demeteo `src/App.css` |
| `--transition-normal` | `0.25s cubic-bezier(0.4, 0, 0.2, 1)` | copied from Demeteo `src/App.css` |
| `--transition-spring` | `0.35s cubic-bezier(0.34, 1.56, 0.64, 1)` | copied from Demeteo `src/App.css` |
| `--transition-smooth` | `0.4s cubic-bezier(0.16, 1, 0.3, 1)` | copied from Demeteo `src/App.css` |
| `--rail-width` | `232px` | added, **estimated** |
| `--header-height` | `56px` | added, **estimated** |
| `--space-1` | `4px` | added, **estimated** |
| `--space-2` | `8px` | added, **estimated** |
| `--space-3` | `12px` | added, **estimated** |
| `--space-4` | `16px` | added, **estimated** |
| `--space-5` | `20px` | added, **estimated** |
| `--space-6` | `24px` | added, **estimated** |
| `--space-8` | `32px` | added, **estimated** |
| `--text-xs` | `11px` | added, **estimated** |
| `--text-sm` | `13px` | added, **estimated** |
| `--text-base` | `14px` | added, **estimated** |
| `--text-lg` | `16px` | added, **estimated** |
| `--text-xl` | `20px` | added, **estimated** |
| `--text-2xl` | `24px` | added, **estimated** |
| `--tracking-label` | `0.08em` | added, **estimated** |

Amber and slate are added because Demeteo takes them from Tailwind's default
palette, not from a token. They are pinned here to the same Tailwind values.
The estimated tokens were not measured from the canvas; see
[Departures](#departures-from-the-canvas).

## Semantic colours

Six colours, each with one meaning. Leteo's meanings differ from Demeteo's (where
cyan marks selection and emerald marks running agents); here selection is violet.

| Colour | Meaning | Token |
|---|---|---|
| Emerald | Safe: regenerates on its own | `--tone-safe` |
| Amber | The user's decision, or a gated step | `--tone-decision` |
| Violet | Primary action and selection | `--tone-primary` |
| Cyan | Hints and live output | `--tone-hint` |
| Ruby | Errors and stop | `--tone-error` |
| Slate | Queued or inert | `--tone-inert` |

Ruby is the only red. Never use a raw red.

## Type

Fonts are named by role, not by face.

| Role | Token | Face | Used for |
|---|---|---|---|
| Headings | `--font-heading` | Outfit | Screen titles, panel headings, empty-state titles, the wordmark |
| UI | `--font-sans` | Inter | Body text, buttons, nav items, hints |
| Machine values | `--font-mono` | Fira Code | Paths, sizes, commands and statuses, the app version, and small section labels |

Small section labels (`.label`) are uppercase mono at `--text-xs`, tracked at
`--tracking-label`, in `--slate-400`. Anything a machine produced uses `.mono`.

## Screens

The rail (`src/nav.ts`, `src/components/Rail.tsx`) sits on `--bg-sidebar` at
`--rail-width` and lists the three screens below. The selected item is violet,
with a violet bar on its leading edge.

**Overview.** The landing screen and the only one built in the scaffold. A page
header shows the title "Overview" in Outfit and the app version in mono, read from
the backend through `getAppInfo()`; if there is no backend the version is left
blank rather than guessed. Below it a two-column grid of glass panels holds a wide
"Volumes" panel and a narrower "Summary" panel. Nothing has been scanned yet, so
both show their empty state: "No scan yet", a hint, and in Volumes a disabled
violet "Scan" button. There is no sample data: no sizes, paths or counts.

**Build artifacts.** Coming soon in the scaffold: selecting it shows the header
and one inert panel reading "Coming soon" (slate) with a cyan hint. The screen is
meant to list build output that regenerates on its own (emerald) apart from
anything that needs the user's judgement (amber), which is never pre-selected.

**Run & results.** Coming soon in the scaffold, with the same placeholder panel.
The screen is meant to show the exact command or path of each step before it runs,
stream live output (cyan), flag polkit-gated steps (amber) and errors (ruby), and
report what was deleted separately from the space actually freed.

## Departures from the canvas

**The canvas could not be opened.** The analysis steps had no network, and the
implementation step's request to the canvas URL returned HTTP 403. Nothing in the
UI has been checked against it (OQ3). As a result:

- The Overview is built from the brief's summary and Demeteo's design system, not
  from the canvas. Its panel layout (a wide Volumes panel beside a Summary panel)
  is a guess.
- The layout tokens are **estimates**: `--rail-width`, `--header-height`, the
  `--space-*` scale, the `--text-*` sizes and `--tracking-label`. Labels use 11px
  and `0.08em` rather than the Demeteo DS's 10px and `tracking-widest`.
- The rail lists only Overview, Build artifacts and Run & results, the minimum the
  spec names. Add the canvas's other rail items to `src/nav.ts` once it can be read.
- The rail icons and the brand mark are hand-drawn placeholders, not taken from
  the canvas.
- The amber and slate values are Tailwind defaults and have not been compared with
  the canvas.

Other departures, independent of the canvas:

- **Plain CSS instead of Tailwind.** Demeteo styles with Tailwind v4. Leteo uses
  plain CSS on custom properties (`tokens.css`, `fonts.css`, `app.css`) because
  Tailwind is not in the approved dependency set (D2).
- **Fonts bundled as files, not `@fontsource` packages.** Same reason; see below.

When the canvas can be opened, re-measure the estimated tokens against the
Overview, update `tokens.css` and this doc, and replace this section with the
differences that remain.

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
