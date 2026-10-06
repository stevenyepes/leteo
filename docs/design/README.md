# Design mockups

Copies of the artboards on the design canvas,
<https://claude.ai/artifact/TuGZv7gmmE6BwscnANuR3f>, taken 2026-10-01. The canvas is
a JavaScript app, so a plain HTTP fetch of it returns an empty shell. These files are
how an agent without a browser reads the design.

Files marked **drawn in-repo** are not copies. They were drawn here, in the same
markup, for screens the canvas does not have yet (milestone M0).

| File | Screen | Canvas artboard |
|---|---|---|
| [overview.dc.html](overview.dc.html) | 1 · Overview | `Main.dc.html` |
| [build-artifacts.dc.html](build-artifacts.dc.html) | 2 · Build artifacts | `Build.dc.html` |
| [run-results.dc.html](run-results.dc.html) | 3 · Run & results | `Run.dc.html` |
| [review-plan.dc.html](review-plan.dc.html) | 4 · Review plan | none: **drawn in-repo** |
| [dry-run.dc.html](dry-run.dc.html) | 5 · Dry run | none: **drawn in-repo** |
| [run-states.dc.html](run-states.dc.html) | 6 · Run states | none: **drawn in-repo** |
| [run-reconciliation.dc.html](run-reconciliation.dc.html) | 7 · Run reconciliation | none: **drawn in-repo** |
| [history.dc.html](history.dc.html) | 8 · History | none: **drawn in-repo** |
| [settings.dc.html](settings.dc.html) | 9 · Settings | none: **drawn in-repo** |

## Reading them

They are source, not pages: opened directly in a browser they render nothing, because
they need the canvas's runtime (`support.js`). Read the markup instead.

- Each artboard is 1440×900 and styled inline. Colours, sizes, spacing, radii and
  type are the literal values in each `style="…"`.
- `{{name}}` is a value computed in the `<script type="text/x-dc">` block at the end
  of the file. `<sc-for>` repeats its contents over a list; `<sc-if>` shows them
  conditionally.
- The data in the canvas copies (sizes, paths, counts) is real output from one
  machine, used as sample data; the drawn-in-repo artboards extend it with made-up
  values. Neither is a spec for what Leteo detects.
- Links between the canvas copies use the canvas filenames in the table above.
- The drawn-in-repo artboards link to the repo filenames (`overview.dc.html`, …) and
  use no `{{name}}` values: everything is written out. Each opens with an HTML comment
  saying what it shows and any behaviour the drawing can't (focus, Escape). They draw
  the app's eight-entry rail, with Settings in its footer, not the canvas's seven.
- The review sheet, the dry run and the Run variants share one sample Plan, so a Step
  shows the same command on each.

## Keeping them current

The canvas wins over these copies. When the canvas changes, replace the files here
and update the date above. Don't edit them by hand to match the code: record
differences under "Departures from the canvas" in [../DESIGN.md](../DESIGN.md).

The drawn-in-repo artboards are edited here by hand, in the same markup. They reuse
the literals the canvas copies draw; the few they add are listed under
[Literals the in-repo artboards add](../DESIGN.md#literals-the-in-repo-artboards-add).
If the canvas gains an artboard for the same screen, it replaces the in-repo one: copy
it in, change its row's last column to the canvas filename, and record any differences
as departures.
