# Findings — M1 spike: OQ1, scanner implementation

**Outcome: approved and hardened.** The std walker in `crates/leteo-bench` is Leteo's
Scan engine ([D26](../../docs/DECISIONS.md)). The cold-cache rows are still pending a
user run ([OPEN_QUESTIONS §1](../../docs/OPEN_QUESTIONS.md)).

## What was tried

The hypothesis: a parallel walker built on `std::fs`, `std::thread` and
`std::sync::mpsc` matches `du -sx` exactly, is at most 1.5× slower than du, peaks under
300 MB, and loses to `jwalk` by no more than 20%.

- `walk_std` lists directories from a shared queue, `lstat`s every entry once,
  never follows links, skips entries on another `st_dev`, and counts each hard-linked
  inode once. It applies du's counting rules, so its totals can be compared with
  `du -sxb` and `du -sxB1` byte for byte.
- The `leteo-bench` binary runs each contestant as its own process, so each one's
  `VmHWM` is its own. It uses one discarded warm-up, then N = 5 rotating rounds.
  Exactness is checked with a du → walker → du sandwich that accepts no tolerance.
- The rows were btrfs `/` and `$HOME`, warm, with 16 threads on kernel 7.2.
- `jwalk` was pre-approved as a third contestant. It could not be fetched offline, so
  it was never built.

## What was learned

| Row | std median | du -sxb median | std / du | std peak RSS | Exact |
|---|---|---|---|---|---|
| `/` warm | 224 ms | 1 588 ms | 0.141 | 7 040 kB | ✓ ✓ |
| `$HOME` warm | 580 ms | 4 475 ms | 0.130 | 14 036 kB | ✓ ✓ |

- **Speed doesn't decide between the walker and du.** On 16 threads the walker is about
  7× faster than single-threaded du. It costs about 1.6× du's total CPU, mostly system
  time: the walk is bound by `getdents64` and `statx`, not by the queue. A background
  Scan therefore needs a thread cap.
- **du's rules are subtler than the hypothesis stated.** du gives directories and
  special files 0 apparent bytes (`usable_st_size`). The hypothesis said to count every
  directory's `st_size`, and on btrfs that would have mismatched every row. A fixture
  test checked against du itself caught it.
- **Exactness on a live tree is a matter of window length.** One sandwich covering both
  measures (four du runs, about 17 s) never held still on `$HOME`. One sandwich per
  measure settled within two attempts. The Reconciliation will meet the same churn and
  needs the same answer: before and after brackets, and "not determinable" instead of
  a looser tolerance.
- **Memory is no constraint for totals:** 7–14 MB for 0.8–1.8 M entries. Per-Item
  aggregation, which a real Scan needs, is still unmeasured.
- **A contestant must be obtainable before the spike starts.** Nobody checked that
  `jwalk` was in the offline cache, so the step ended without the one measurement
  rule 3 depended on.
- **The prototype's queue could hang.** A worker that panicked holding a directory left
  the pending count above zero, and every other worker then waited forever. Hardening
  fixed it.

## What the recommendation was

The evaluation rated the hypothesis **inconclusive** and recommended a **narrow
pivot**: measure jwalk and add its agreement test, or have the user waive them in
writing. Its reason: every measured criterion passed by a wide margin, but the
pre-registration forbade a verdict while a required test was missing.

The gate **approved hardening instead**. D26 records that approval as the waiver of
rule 3 and the jwalk test. Hardening then resolved every `// PROTOTYPE:` shortcut:

- **Queue (`lib.rs`).** A worker that panics now stops the walk, which returns an
  error instead of hanging. A cancel flag and a thread cap come in through
  `WalkOptions`. A progress callback runs on the coordinator after each directory. The
  single mutex-guarded queue stays, with the measurement that justifies it written
  down. `walk_std` is unchanged for callers.
- **10-minute cap (`main.rs`).** Every contestant runs under `timeout -s KILL 600`. A
  capped run is a lower bound: it can prove FAIL but never PASS, and S1 and S3 report
  it as "not determinable".
- **Sandwich per measure (`main.rs`).** Kept, and documented as the protocol reading
  D26 fixes.
- **jwalk (`Cargo.toml`).** The note is gone. The crate has no dependencies.

Tests went from 3 to 11. The new ones cover cancellation, the thread cap, progress, a
file root, an unreadable directory with error counts checked against du, and the
queue's behaviour under panic, stop and cancel. The D25 numbers predate the cap. The
`timeout` wrapper adds one exec to every contestant alike, so the ratios don't change.

**Next:** the user runs the two cold rows. Then the Scan feature builds a pure Scan
port in `leteo-core` and the disk adapter in `src-tauri` from this walker, with
per-Item aggregation, and checks its memory against the 300 MB ceiling again.
