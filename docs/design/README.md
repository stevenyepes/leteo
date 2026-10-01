# Design mockups

Copies of the artboards on the design canvas,
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>, taken 2026-10-01. The canvas is
a JavaScript app, so a plain HTTP fetch of it returns an empty shell. These files are
how an agent without a browser reads the design.

| File | Screen | Canvas artboard |
|---|---|---|
| [overview.dc.html](overview.dc.html) | 1 · Overview | `Main.dc.html` |
| [build-artifacts.dc.html](build-artifacts.dc.html) | 2 · Build artifacts | `Build.dc.html` |
| [run-results.dc.html](run-results.dc.html) | 3 · Run & results | `Run.dc.html` |

## Reading them

They are source, not pages: opened directly in a browser they render nothing, because
they need the canvas's runtime (`support.js`). Read the markup instead.

- Each artboard is 1440×900 and styled inline. Colours, sizes, spacing, radii and
  type are the literal values in each `style="…"`.
- `{{name}}` is a value computed in the `<script type="text/x-dc">` block at the end
  of the file. `<sc-for>` repeats its contents over a list; `<sc-if>` shows them
  conditionally.
- The data in them (sizes, paths, counts) is real output from one machine, used as
  sample data. It is not a spec for what Leteo detects.
- Links between artboards use the canvas filenames in the table above.

## Keeping them current

The canvas wins over these copies. When the canvas changes, replace the files here
and update the date above. Don't edit them by hand to match the code: record
differences under "Departures from the canvas" in [../DESIGN.md](../DESIGN.md).
