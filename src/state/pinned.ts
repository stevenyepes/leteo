import type { Plan, RunReport } from '../lib/run';
import type { ScanItem } from '../lib/scan';
import type { SnapshotsView } from '../lib/snapshots';
import type { Volume } from '../lib/volumes';
import type { RunState } from './run';
import { QUOTAS_OFF } from './snapshots';

/** The title of the post-Run row that lists the snapshots that may pin freed space (D277). */
export const PIN_CHECK_TITLE = 'Check snapper snapshots pinning freed space';

/** Shown in place of per-snapshot sizes when btrfs quotas are off. */
export const PINNED_NEEDS_QUOTAS = `btrfs quotas are off, so Leteo can't tell which snapshot holds this space. ${QUOTAS_OFF}`;

const SNAPPER_PREFIX = 'snapper:';

/** The `itemPaths` of `plan`'s Steps whose result in `report` is `done`, minus `snapper:` ids. */
export function deletedPaths(plan: Plan, report: RunReport): string[] {
  const done = new Set(
    report.steps.filter((result) => result.outcome.outcome === 'done').map(({ step }) => step),
  );
  return plan.steps
    .filter((step) => done.has(step.id))
    .flatMap((step) => step.itemPaths.filter((path) => !path.startsWith(SNAPPER_PREFIX)));
}

/**
 * Whether the finished Run gets the snapshot check: a btrfs Volume with snapper configured,
 * space not yet returned, and at least one deleted path that is not a snapshot. Whether the
 * figures may still be settling does not matter.
 */
export function needsPinCheck(run: RunState): boolean {
  if (run.phase !== 'done') return false;
  const notYetReturned = run.report.reconciliation.notYetReturnedBytes;
  return (
    run.volume?.fsType === 'btrfs' &&
    run.snapperConfigured &&
    notYetReturned !== null &&
    notYetReturned > 0 &&
    deletedPaths(run.plan, run.report).length > 0
  );
}

const SNAPPER_DATE = /^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}):(\d{2})$/;

/**
 * A snapper date, `YYYY-MM-DD HH:MM:SS` in local time, as epoch ms; `null` when it does not
 * match or names a time that does not exist, such as month 13.
 */
export function snapperDateMs(date: string): number | null {
  const match = SNAPPER_DATE.exec(date);
  if (match === null) return null;
  // Every group matched; the defaults only satisfy the index types, and would fail the check.
  const [y = 0, m = 0, d = 0, h = 0, mi = 0, s = 0] = match.slice(1).map(Number);
  const parsed = new Date(y, m - 1, d, h, mi, s);
  // The constructor rolls out-of-range fields over, so any field that moved was out of range.
  if (
    parsed.getFullYear() !== y ||
    parsed.getMonth() !== m - 1 ||
    parsed.getDate() !== d ||
    parsed.getHours() !== h ||
    parsed.getMinutes() !== mi ||
    parsed.getSeconds() !== s
  ) {
    return null;
  }
  return parsed.getTime();
}

function components(path: string): string[] {
  return path.split('/').filter((part) => part !== '' && part !== '.');
}

/** Whether `ancestor` is `path` or one of its ancestors, component by component. */
function holds(ancestor: readonly string[], path: readonly string[]): boolean {
  return ancestor.length <= path.length && ancestor.every((part, index) => part === path[index]);
}

/**
 * The mount targets of `volume` that own some of `paths`, as normalised `/a/b` strings. A path
 * is owned by the deepest target that holds it, as core's `touched_mounts` decides.
 */
function owningMounts(paths: readonly string[], volume: Volume): Set<string> {
  const targets = volume.mounts.map((mount) => components(mount.target));
  const owners = new Set<string>();
  for (const path of paths) {
    const parts = components(path);
    let best: readonly string[] | null = null;
    for (const target of targets) {
      if (holds(target, parts) && (best === null || target.length >= best.length)) best = target;
    }
    if (best !== null) owners.add(`/${best.join('/')}`);
  }
  return owners;
}

/** A snapshot Item's config and number, from its `snapper:<config>/<n>` path or its meta. */
function snapshotId(item: ScanItem): { config: string; number: number } | null {
  const match = /^snapper:(.+)\/(\d+)$/.exec(item.path);
  if (match?.[1] !== undefined && match[2] !== undefined) {
    return { config: match[1], number: Number(match[2]) };
  }
  return item.snapshot ? { config: item.snapshot.config, number: item.snapshot.number } : null;
}

/**
 * The snapshot Items of a snapper `view` that may pin the space of `deleted`: taken at or
 * before the second the Run started (local time), by a config whose subvolume is the mount of
 * `volume` that owns a deleted path. Ordered by config name, then number; each Item keeps its
 * `unavailable` reason. A btrfs-source view has no snapper snapshots, so it returns none.
 */
export function pinningSnapshots(
  view: SnapshotsView,
  deleted: readonly string[],
  volume: Volume,
  startedAtMs: number,
): ScanItem[] {
  if (view.source !== 'snapper') return [];
  const owners = owningMounts(deleted, volume);
  const covering = new Set(
    view.configs
      .filter(
        ({ subvolume }) => subvolume !== null && owners.has(`/${components(subvolume).join('/')}`),
      )
      .map(({ config }) => config),
  );
  // A date equal to the start's second counts as before: the snapshot may pin.
  const startSecond = Math.floor(startedAtMs / 1000) * 1000;
  return view.category.items
    .flatMap((item) => {
      const id = snapshotId(item);
      const taken = item.snapshot ? snapperDateMs(item.snapshot.date) : null;
      if (id === null || taken === null || taken > startSecond || !covering.has(id.config)) {
        return [];
      }
      return [{ item, ...id }];
    })
    .sort((a, b) => (a.config === b.config ? a.number - b.number : a.config < b.config ? -1 : 1))
    .map(({ item }) => item);
}
