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

## 5. Scheduled scan with a desktop notification

**Post-1.0.**

**Question.** Should Leteo scan on a schedule and notify the user when space can
be reclaimed?

**Options.**

- A systemd user timer that runs a Scan and sends a desktop notification.
- An autostart entry that does the same at login.
- No scheduled scan; the user opens Leteo when they want one.

**What would decide it.** Either option sits next to the "no background daemon"
exclusion, so it needs an explicit decision to relax it. It would also be the
first new plugin and the first capability change past `core:default`, both
AGENTS.md §6 Gates.
