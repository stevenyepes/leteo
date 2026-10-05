# Design mockups

The artboards of the design canvas,
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>, plus the screens it does not
draw yet. The canvas copies were taken 2026-10-01. The canvas is a JavaScript app, so
a plain HTTP fetch of it returns an empty shell. These files are how an agent without
a browser reads the design.

Origin says where a file comes from: a **canvas copy** is taken from the canvas
unchanged; **drawn in-repo** means it was drawn here, in the same markup, for a screen
or state the canvas does not draw. A drawn-in-repo file has no canvas artboard.

| File | Screen | Origin | Canvas artboard |
|---|---|---|---|
| [overview.dc.html](overview.dc.html) | 1 · Overview | canvas copy | `Main.dc.html` |
| [build-artifacts.dc.html](build-artifacts.dc.html) | 2 · Build artifacts | canvas copy | `Build.dc.html` |
| [run-results.dc.html](run-results.dc.html) | 3 · Run & results | canvas copy | `Run.dc.html` |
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
  machine, used as sample data. The data in the drawn-in-repo files is invented, and
  each says so with a "Sample data" label in its header and a comment in its script.
  Neither is a spec for what Leteo detects.
- Links between canvas copies use the canvas filenames in the table above. The
  drawn-in-repo files link to each other by repo filename, and to the canvas copies by
  canvas filename.
- The canvas copies show the canvas's 7-entry rail, without System & apps. The
  drawn-in-repo files show the 8-entry design rail (D14), with System & apps after
  Containers. The copies are not edited to match.
- The drawn-in-repo files load no fonts: they name Outfit, Inter and Fira Code in
  `font-family` but have no CDN `<link>`.

## Keeping them current

The canvas wins over these files. When the canvas changes, replace the canvas copies
here and update the date above. Don't edit them by hand to match the code: record
differences under "Departures from the canvas" in [../DESIGN.md](../DESIGN.md).

The drawn-in-repo files stand in until the canvas draws their screen. Until then, edit
them by hand; they have no canvas to drift from. When the canvas draws the screen,
replace the file with the canvas copy and change its row's origin and canvas artboard.
