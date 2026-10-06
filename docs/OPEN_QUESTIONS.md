# Open questions

Questions that have to be answered before the feature that depends on them is
built. When one is settled, record the answer in [DECISIONS.md](DECISIONS.md) and
remove the section here.

## 1. Scanner implementation

**Pending cold-cache numbers only.** The std walker ships ([D26](DECISIONS.md)); the
jwalk contestant was waived at the gate. To fill the cold rows of D25:

`cargo run -p leteo-bench --release -- --cold /`, then
`cargo run -p leteo-bench --release -- --cold "$HOME"`. Before each run, the bench
prints `sync; echo 3 | sudo tee /proc/sys/vm/drop_caches` and waits for Enter. The
bench never runs that command itself.

D25 lists the thresholds that would change the outcome. Once both rows are recorded,
remove this section.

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

## 6. ZFS and multi-device bcachefs Volumes

**Question.** How should a filesystem without a UUID become a Volume? ZFS
datasets (source `pool/dataset`) and multi-device bcachefs get no UUID from
`findmnt`, so D37's "No UUID, no Volume" drops them ([D38](DECISIONS.md)). A ZFS
root is missing from the picker.

**Options.**

- Key a ZFS Volume by its pool, read from the source or from `zpool`, with
  its datasets as the Volume's mounts, as btrfs subvolumes are.
- Key a UUID-less filesystem by its source, one Volume per source.
- Keep dropping them, and say so in the picker's empty state.

**What would decide it.** Whether a pool or a dataset is the unit whose space
the user reclaims, and whether its sizes come from `findmnt` or need `zpool` or
`bcachefs` as new detection tools. A real capture from a ZFS and a multi-device
bcachefs machine, to become core fixtures.
