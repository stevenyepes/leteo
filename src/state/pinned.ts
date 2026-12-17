import type { RunRecord } from '../lib/history';
import type { GapCause, Plan, RunReport } from '../lib/run';
import type { ScanItem } from '../lib/scan';
import type { SnapshotsView } from '../lib/snapshots';
import type { PinCheckKey } from './pinCheck';
import type { RunState } from './run';
import { QUOTAS_OFF } from './snapshots';

/** The title of the post-Run row that lists the snapshots that may pin freed space (D277). */
export const PIN_CHECK_TITLE = 'Check snapper snapshots pinning freed space';

/** Shown in place of per-snapshot sizes when btrfs quotas are off. */
export const PINNED_NEEDS_QUOTAS = `btrfs quotas are off, so Leteo can't tell which snapshot holds this space. ${QUOTAS_OFF}`;

const SNAPPER_PREFIX = 'snapper:';

/** Shown on a History Run recorded before Leteo kept what the pin check needs. */
export const PIN_CHECK_UNRECORDED =
  "This Run was recorded before Leteo kept what a snapshot check needs, so its snapper snapshots can't be checked from here.";

/** The mounts of a Volume, which is all the pin check reads of it. */
export interface PinMounts {
  mounts: readonly { target: string }[];
}

/** One Run whose space not yet returned snapper snapshots may pin: what the check judges by. */
export interface PinSubject extends PinMounts {
  /** Which Run the user's decision is for. */
  key: PinCheckKey;
  /** The Run's Volume: the listing is placed on it. */
  volumeId: string;
  /** The Volume's first mount, to name it; null when it had none. */
  mountPoint: string | null;
  /** When the Run started, in epoch ms. */
  startedAtMs: number;
  /** The paths its done Steps deleted, minus `snapper:` identifiers; never empty. */
  deleted: string[];
  /** Its Not yet returned, above 0. */
  notYetReturnedBytes: number;
  /** The most its snapshots can pin, from its snapshots gap cause; null when not known. */
  atMostBytes: number | null;
}

/** The most snapshots can pin of a Run's Not yet returned, from its gap `causes` (D306). */
export function snapshotsAtMost(causes: readonly GapCause[] | undefined): number | null {
  const snapshots = causes?.find((cause) => cause.cause === 'snapshots');
  return snapshots?.cause === 'snapshots' ? (snapshots.atMostBytes ?? null) : null;
}

function withoutSnapshots(paths: readonly string[]): string[] {
  return paths.filter((path) => !path.startsWith(SNAPPER_PREFIX));
}

/** The `itemPaths` of `plan`'s Steps whose result in `report` is `done`, minus `snapper:` ids. */
export function deletedPaths(plan: Plan, report: RunReport): string[] {
  const done = new Set(
    report.steps.filter((result) => result.outcome.outcome === 'done').map(({ step }) => step),
  );
  return withoutSnapshots(
    plan.steps.filter((step) => done.has(step.id)).flatMap((step) => step.itemPaths),
  );
}

/**
 * What the pin check judges for a Run with these facts, or `null` when it gets no check: a
 * btrfs Volume with snapper configured, space not yet returned, and at least one deleted path
 * that is not a snapshot. Whether the figures may still be settling does not matter.
 */
function subjectOf(
  facts: Omit<PinSubject, 'notYetReturnedBytes'> & {
    fsType: string;
    snapperConfigured: boolean;
    notYetReturnedBytes: number | null;
  },
): PinSubject | null {
  const { fsType, snapperConfigured, notYetReturnedBytes, ...subject } = facts;
  if (
    fsType !== 'btrfs' ||
    !snapperConfigured ||
    notYetReturnedBytes === null ||
    notYetReturnedBytes <= 0 ||
    subject.deleted.length === 0
  ) {
    return null;
  }
  return { ...subject, notYetReturnedBytes };
}

/** What the pin check judges for the finished Run; `null` when it gets no check. */
export function pinSubjectOfRun(run: RunState): PinSubject | null {
  if (run.phase !== 'done' || run.volume === null) return null;
  return subjectOf({
    key: run.startedAt,
    volumeId: run.volume.uuid,
    mountPoint: run.volume.mounts[0]?.target ?? null,
    mounts: run.volume.mounts,
    startedAtMs: run.startedAt,
    deleted: deletedPaths(run.plan, run.report),
    fsType: run.volume.fsType,
    snapperConfigured: run.snapperConfigured,
    notYetReturnedBytes: run.report.reconciliation.notYetReturnedBytes,
    atMostBytes: snapshotsAtMost(run.report.reconciliation.gapCauses),
  });
}

/** Whether the finished Run gets the snapshot check; see `pinSubjectOfRun`. */
export function needsPinCheck(run: RunState): boolean {
  return pinSubjectOfRun(run) !== null;
}

/**
 * Whether a History Run can be checked for pinning snapshots: `offered` with what the check
 * judges; `unrecorded` when it is a btrfs Run with space not yet returned whose record predates
 * the facts the check needs, so the user is told rather than shown nothing; else `none`.
 */
export type RecordPinCheck =
  { state: 'offered'; subject: PinSubject } | { state: 'unrecorded' } | { state: 'none' };

export function recordPinCheck(record: RunRecord): RecordPinCheck {
  const { volume, reconciliation } = record;
  const notYetReturned = reconciliation.notYetReturnedBytes;
  if (volume.fsType !== 'btrfs' || notYetReturned === null || notYetReturned <= 0) {
    return { state: 'none' };
  }
  const mounts = volume.mounts ?? null;
  const snapperConfigured = record.snapperConfigured ?? null;
  const planned = record.plannedSteps;
  if (
    mounts === null ||
    snapperConfigured === null ||
    planned.some((step) => step.deletedPaths === undefined || step.deletedPaths === null)
  ) {
    return { state: 'unrecorded' };
  }
  const subject = subjectOf({
    key: record.id,
    volumeId: volume.uuid,
    mountPoint: volume.mountPoint,
    mounts,
    startedAtMs: record.startedAt * 1000,
    deleted: withoutSnapshots(planned.flatMap((step) => step.deletedPaths ?? [])),
    fsType: volume.fsType,
    snapperConfigured,
    notYetReturnedBytes: notYetReturned,
    atMostBytes: snapshotsAtMost(reconciliation.gapCauses),
  });
  return subject === null ? { state: 'none' } : { state: 'offered', subject };
}

/**
 * The newest Run on the Volume `volumeId` the pin check can judge, among the finished Run's
 * `live` subject and the History `records`; `null` when none can be.
 */
export function latestPinSubject(
  live: PinSubject | null,
  records: readonly RunRecord[],
  volumeId: string,
): PinSubject | null {
  const candidates = records
    .map((record) => recordPinCheck(record))
    .flatMap((check) => (check.state === 'offered' ? [check.subject] : []));
  if (live !== null) candidates.push(live);
  return candidates
    .filter((subject) => subject.volumeId === volumeId)
    .reduce<PinSubject | null>(
      (newest, subject) =>
        newest === null || subject.startedAtMs > newest.startedAtMs ? subject : newest,
      null,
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
function owningMounts(paths: readonly string[], volume: PinMounts): Set<string> {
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
  volume: PinMounts,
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
