# Design mockups

The artboards of the design canvas,
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>, plus the screens it does not
draw yet. The canvas copies were taken 2026-10-01. The canvas is a JavaScript app, so
a plain HTTP fetch of it returns an empty shell, and the canvas is private to the
maintainer. These files are how contributors, and agents without a browser, read the
design.

Origin says where a file comes from: a **canvas copy** is taken from the canvas
unchanged; **drawn in-repo** means it was drawn here, in the same markup, for a screen
or state the canvas does not draw. A drawn-in-repo file has no canvas artboard.

| File | Screen | Origin | Canvas artboard |
|---|---|---|---|
| [overview.dc.html](overview.dc.html) | 1 · Overview | canvas copy | `Main.dc.html` |
| [build-artifacts.dc.html](build-artifacts.dc.html) | 2 · Build artifacts | canvas copy | `Build.dc.html` |
| [run-results.dc.html](run-results.dc.html) | 3 · Run & results | canvas copy | `Run.dc.html` |
| [review-plan.dc.html](review-plan.dc.html) | 4 · Review plan | drawn in-repo | — |
| [dry-run.dc.html](dry-run.dc.html) | 5 · Dry run | drawn in-repo | — |
| [run-states.dc.html](run-states.dc.html) | 6 · Run states | drawn in-repo | — |
| [run-reconciliation.dc.html](run-reconciliation.dc.html) | 7 · Run reconciliation | drawn in-repo | — |
| [history.dc.html](history.dc.html) | 8 · History | drawn in-repo | — |
| [settings.dc.html](settings.dc.html) | 9 · Settings | drawn in-repo | — |
| [package-caches.dc.html](package-caches.dc.html) | Package caches | drawn in-repo | — |
| [containers.dc.html](containers.dc.html) | Containers | drawn in-repo | — |
| [system-apps.dc.html](system-apps.dc.html) | System & apps | drawn in-repo | — |
| [snapshots.dc.html](snapshots.dc.html) | Snapshots, btrfs quotas on | drawn in-repo | — |
| [snapshots-no-quotas.dc.html](snapshots-no-quotas.dc.html) | Snapshots, btrfs quotas off | drawn in-repo | — |
| [large-files-games.dc.html](large-files-games.dc.html) | Large files & games | drawn in-repo | — |
| [states.dc.html](states.dc.html) | States used on every screen | drawn in-repo | — |

## Reading them

They are source, not pages: opened directly in a browser they render nothing, because
they need the canvas's runtime (`support.js`). Read the markup instead.

- Each artboard is 1440×900 and styled inline. Colours, sizes, spacing, radii and
  type are the literal values in each `style="…"`.
- `{{name}}` is a value computed in the `<script type="text/x-dc">` block at the end
  of the file. `<sc-for>` repeats its contents over a list; `<sc-if>` shows them
  conditionally.
- The data in the canvas copies (sizes, paths, counts) is real output from one
  machine, used as sample data. The data in the drawn-in-repo files is invented.
  Neither is a spec for what Leteo detects.
- Links between the canvas copies use the canvas filenames in the table above.
- Every drawn-in-repo file opens with an HTML comment saying what it shows. The
  drawn-in-repo files show the 8-entry design rail (D14), with System & apps after
  Containers; the canvas copies show the canvas's 7-entry rail, without System &
  apps, and are not edited to match.
- Screens 4–9 (review plan to Settings) link to the repo filenames
  (`overview.dc.html`, …) and use no `{{name}}` values: everything is written out.
  Their opening comment also notes any behaviour the drawing can't show (focus,
  Escape). They draw Settings in the rail footer. The review sheet, the dry run and
  the Run variants share one sample Plan, so a Step shows the same command on each.
- The category screens (Package caches to Large files & games) and the states file
  label their invented data "Sample data" in the header and in a comment in their
  script. They link to each other by repo filename, and to the canvas copies by
  canvas filename. They load no fonts: they name Outfit, Inter and Fira Code in
  `font-family` but have no CDN `<link>`.

## Keeping them current

The canvas wins over these files. When the canvas changes, replace the canvas copies
here and update the date above. Don't edit them by hand to match the code: record
differences under "Departures from the canvas" in [../DESIGN.md](../DESIGN.md).

The drawn-in-repo files stand in until the canvas draws their screen. Until then, edit
them by hand, in the same markup; they have no canvas to drift from. They reuse the
literals the canvas copies draw; the few they add are listed under
[Literals the in-repo artboards add](../DESIGN.md#literals-the-in-repo-artboards-add).
When the canvas draws the screen, replace the file with the canvas copy, change its
row's origin and canvas artboard, and record any differences as departures.
