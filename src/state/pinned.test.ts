import { describe, expect, it } from 'vitest';
import type { RunRecord } from '../lib/history';
import type { Plan, RunReport, Step, StepOutcome } from '../lib/run';
import type { CategoryResult, ScanItem, SnapshotMeta } from '../lib/scan';
import type { SnapperConfig, SnapshotsView } from '../lib/snapshots';
import type { Volume } from '../lib/volumes';
import {
  deletedPaths,
  latestPinSubject,
  needsPinCheck,
  PIN_CHECK_TITLE,
  PINNED_NEEDS_QUOTAS,
  type PinSubject,
  pinningSnapshots,
  pinSubjectOfRun,
  recordPinCheck,
  snapperDateMs,
  snapshotsAtMost,
} from './pinned';
import type { RunState } from './run';
import { QUOTAS_OFF } from './snapshots';

// Local wall-clock dates, so every case holds in any time zone.
const startedAt = new Date(2026, 9, 14, 18, 3, 10, 500).getTime();

function step(id: number, paths: string[]): Step {
  return {
    id,
    title: paths.join(', '),
    category: 'system-apps',
    itemIds: [id],
    itemPaths: paths,
    display: `rm -rf -- ${paths.join(' ')}`,
    kind: { kind: 'user-command', argv: ['rm', '-rf', '--', ...paths] },
    needsRoot: false,
    expectedBytes: 1024,
    dependsOn: [],
  };
}

function volume(fsType: string, targets: string[]): Volume {
  return {
    uuid: 'f00d',
    fsType,
    encrypted: false,
    sizeBytes: 100,
    usedBytes: 50,
    availBytes: 50,
    mounts: targets.map((target) => ({ target, fsroot: '/', subvolume: null, options: [] })),
    containsHome: true,
  };
}

function report(outcomes: StepOutcome[], notYetReturnedBytes: number | null): RunReport {
  return {
    steps: outcomes.map((outcome, index) => ({
      step: index + 1,
      outcome,
      deletedBytes: outcome.outcome === 'done' ? 1024 : 0,
    })),
    reconciliation: {
      deletedBytes: 1024,
      movedBytes: 0,
      availBeforeBytes: 1000,
      availAfterBytes: notYetReturnedBytes === null ? null : 2024 - notYetReturnedBytes,
      gainedBytes: notYetReturnedBytes === null ? null : 1024 - notYetReturnedBytes,
      notYetReturnedBytes,
      measuredAt: Math.floor(startedAt / 1000) + 5,
      mayStillBeSettling: true,
      mayBeCompressed: false,
    },
  };
}

const done: StepOutcome = { outcome: 'done' };
const failed: StepOutcome = {
  outcome: 'failed',
  exitCode: 1,
  signal: null,
  stderrTail: [],
};

const plan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [step(1, ['/var/log/journal/x', 'snapper:root/7']), step(2, ['/home/ana/.cache/uv'])],
};

function doneRun(overrides: Partial<Extract<RunState, { phase: 'done' }>> = {}): RunState {
  return {
    phase: 'done',
    plan,
    startedAt,
    volume: volume('btrfs', ['/']),
    snapperConfigured: true,
    steps: [],
    events: [],
    dropped: 0,
    report: report([done, failed], 512),
    ...overrides,
  };
}

describe('pin-check copy', () => {
  it('names the check and reuses the quotas-off text', () => {
    expect(PIN_CHECK_TITLE).toBe('Check snapper snapshots pinning freed space');
    expect(PINNED_NEEDS_QUOTAS).toBe(
      "btrfs quotas are off, so Leteo can't tell which snapshot holds this space. " +
        'Sizes need btrfs quotas, which Leteo does not enable.',
    );
    expect(PINNED_NEEDS_QUOTAS.endsWith(QUOTAS_OFF)).toBe(true);
  });
});

describe('deletedPaths', () => {
  it('takes only the done Steps and drops snapper identifiers', () => {
    expect(deletedPaths(plan, report([done, failed], 512))).toEqual(['/var/log/journal/x']);
    expect(deletedPaths(plan, report([failed, done], 512))).toEqual(['/home/ana/.cache/uv']);
    expect(deletedPaths(plan, report([done, done], 512))).toEqual([
      '/var/log/journal/x',
      '/home/ana/.cache/uv',
    ]);
    expect(deletedPaths(plan, report([], 512))).toEqual([]);
  });
});

describe('needsPinCheck', () => {
  it('is true for a finished btrfs Run with snapper and space not yet returned', () => {
    expect(needsPinCheck(doneRun())).toBe(true);
  });

  it('ignores whether the numbers may still be settling', () => {
    const settled = report([done, failed], 512);
    settled.reconciliation.mayStillBeSettling = false;
    expect(needsPinCheck(doneRun({ report: settled }))).toBe(true);
  });

  it('is false when any one condition changes', () => {
    expect(needsPinCheck(doneRun({ volume: volume('ext4', ['/']) }))).toBe(false);
    expect(needsPinCheck(doneRun({ report: report([done, failed], null) }))).toBe(false);
    expect(needsPinCheck(doneRun({ report: report([done, failed], 0) }))).toBe(false);
    expect(needsPinCheck(doneRun({ snapperConfigured: false }))).toBe(false);
    expect(needsPinCheck(doneRun({ volume: null }))).toBe(false);
    const snapperOnly: Plan = { ...plan, steps: [step(1, ['snapper:root/7', 'snapper:home/3'])] };
    expect(needsPinCheck(doneRun({ plan: snapperOnly, report: report([done], 512) }))).toBe(false);
  });

  it('is false while running, on error and when idle', () => {
    const { report: _, phase: __, ...rest } = doneRun() as Extract<RunState, { phase: 'done' }>;
    expect(needsPinCheck({ ...rest, phase: 'running', settling: null })).toBe(false);
    expect(needsPinCheck({ ...rest, phase: 'error', message: 'boom' })).toBe(false);
    expect(needsPinCheck({ phase: 'idle' })).toBe(false);
  });
});

describe('pinSubjectOfRun', () => {
  it("takes the finished Run's key, Volume, start, deleted paths and total", () => {
    expect(pinSubjectOfRun(doneRun())).toEqual({
      key: startedAt,
      volumeId: 'f00d',
      mountPoint: '/',
      mounts: volume('btrfs', ['/']).mounts,
      startedAtMs: startedAt,
      deleted: ['/var/log/journal/x'],
      notYetReturnedBytes: 512,
      atMostBytes: null,
    });
  });

  it('is null whenever needsPinCheck is false', () => {
    expect(pinSubjectOfRun(doneRun({ snapperConfigured: false }))).toBeNull();
    expect(pinSubjectOfRun({ phase: 'idle' })).toBeNull();
  });
});

/** A recorded Run that deleted `/var/log/journal/x` from `/` and left 512 bytes not yet returned. */
function runRecord(overrides: Partial<RunRecord> = {}): RunRecord {
  const secs = Math.floor(startedAt / 1000);
  return {
    schemaVersion: 1,
    id: `${secs}-7-0`,
    startedAt: secs,
    endedAt: secs + 5,
    volume: {
      uuid: 'f00d',
      fsType: 'btrfs',
      mountPoint: '/',
      mounts: [{ target: '/', subvolume: '/@' }],
    },
    fingerprint: 'a1b2c3d4e5f60718',
    plannedSteps: [
      {
        step: 1,
        title: 'journal',
        display: 'rm -rf -- /var/log/journal/x snapper:root/7',
        expectedBytes: 1024,
        gated: false,
        destination: null,
        deletedPaths: ['/var/log/journal/x', 'snapper:root/7'],
      },
      {
        step: 2,
        title: 'uv',
        display: 'uv cache clean',
        expectedBytes: 1024,
        gated: false,
        destination: null,
        deletedPaths: [],
      },
    ],
    steps: report([done, failed], 512).steps,
    reconciliation: report([done, failed], 512).reconciliation,
    snapperConfigured: true,
    ...overrides,
  };
}

describe('recordPinCheck', () => {
  it('offers the check with what the record kept, keyed by its id', () => {
    const record = runRecord();
    expect(recordPinCheck(record)).toEqual({
      state: 'offered',
      subject: {
        key: record.id,
        volumeId: 'f00d',
        mountPoint: '/',
        mounts: [{ target: '/', subvolume: '/@' }],
        startedAtMs: record.startedAt * 1000,
        deleted: ['/var/log/journal/x'],
        notYetReturnedBytes: 512,
        atMostBytes: null,
      },
    });
  });

  it('carries the most snapshots can pin from the recorded gap causes', () => {
    const record = runRecord();
    record.reconciliation = {
      ...record.reconciliation,
      gapCauses: [
        { cause: 'snapshots', atMostBytes: 660, bytes: null, returnsOnItsOwn: false },
        { cause: 'unexplained', bytes: 512, returnsOnItsOwn: false },
      ],
    };
    const check = recordPinCheck(record);
    expect(check.state === 'offered' && check.subject.atMostBytes).toBe(660);
  });

  it('says a btrfs Run with space not yet returned from before the check is unrecorded', () => {
    const { snapperConfigured: _, ...noFlag } = runRecord();
    expect(recordPinCheck(noFlag)).toEqual({ state: 'unrecorded' });
    const noMounts = runRecord();
    noMounts.volume = { uuid: 'f00d', fsType: 'btrfs', mountPoint: '/' };
    expect(recordPinCheck(noMounts)).toEqual({ state: 'unrecorded' });
    const noPaths = runRecord();
    noPaths.plannedSteps = noPaths.plannedSteps.map(({ deletedPaths: _paths, ...step }) => step);
    expect(recordPinCheck(noPaths)).toEqual({ state: 'unrecorded' });
  });

  it('offers nothing, and says nothing, when the check would not apply', () => {
    const ext4 = runRecord();
    ext4.volume = { ...ext4.volume, fsType: 'ext4' };
    expect(recordPinCheck(ext4)).toEqual({ state: 'none' });
    expect(recordPinCheck(runRecord({ reconciliation: report([done], 0).reconciliation }))).toEqual(
      { state: 'none' },
    );
    expect(
      recordPinCheck(runRecord({ reconciliation: report([done], null).reconciliation })),
    ).toEqual({ state: 'none' });
    expect(recordPinCheck(runRecord({ snapperConfigured: false }))).toEqual({ state: 'none' });
    const snapperOnly = runRecord();
    snapperOnly.plannedSteps = snapperOnly.plannedSteps.map((step) => ({
      ...step,
      deletedPaths: (step.deletedPaths ?? []).filter((path) => path.startsWith('snapper:')),
    }));
    expect(recordPinCheck(snapperOnly)).toEqual({ state: 'none' });
  });
});

describe('latestPinSubject', () => {
  const older = runRecord({ id: 'older', startedAt: Math.floor(startedAt / 1000) - 3600 });
  const newer = runRecord({ id: 'newer' });

  it('takes the newest Run on the Volume, recorded or live', () => {
    expect(latestPinSubject(null, [newer, older], 'f00d')?.key).toBe('newer');
    expect(latestPinSubject(null, [older, newer], 'f00d')?.key).toBe('newer');
    const live: PinSubject = {
      key: startedAt + 60_000,
      volumeId: 'f00d',
      mountPoint: '/',
      mounts: [{ target: '/' }],
      startedAtMs: startedAt + 60_000,
      deleted: ['/x'],
      notYetReturnedBytes: 1,
      atMostBytes: null,
    };
    expect(latestPinSubject(live, [older, newer], 'f00d')).toBe(live);
  });

  it('skips other Volumes and Runs that cannot be checked', () => {
    expect(latestPinSubject(null, [newer], 'other')).toBeNull();
    expect(latestPinSubject(null, [runRecord({ snapperConfigured: null })], 'f00d')).toBeNull();
    expect(latestPinSubject(null, [], 'f00d')).toBeNull();
  });
});

describe('snapperDateMs', () => {
  it('parses a snapper date as local time', () => {
    expect(snapperDateMs('2026-10-14 18:03:10')).toBe(new Date(2026, 9, 14, 18, 3, 10).getTime());
  });

  it('rejects anything but a valid YYYY-MM-DD HH:MM:SS', () => {
    for (const date of [
      '',
      '2026-10-14',
      '2026-13-01 00:00:00',
      '2026-02-30 00:00:00',
      '2026-10-14 24:00:00',
      '2026-10-14 18:60:00',
      '2026-10-14 18:03:10 CEST',
      ' 2026-10-14 18:03:10',
      '2026-10-14T18:03:10',
      'Wed 14 Oct 2026 06:03:10 PM',
    ]) {
      expect(snapperDateMs(date), date).toBeNull();
    }
  });
});

function pad(n: number): string {
  return String(n).padStart(2, '0');
}

/** A snapper date `offsetSecs` from the second the Run started, in local time. */
function dateAt(offsetSecs: number): string {
  const d = new Date(Math.floor(startedAt / 1000) * 1000 + offsetSecs * 1000);
  return (
    `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
    `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
  );
}

function snapshotItem(
  config: string,
  number: number,
  date: string,
  unavailable: string | null = null,
): ScanItem {
  const meta: SnapshotMeta = {
    config,
    number,
    kind: 'single',
    date,
    description: '',
    cleanup: '',
    preNumber: null,
  };
  return {
    path: `snapper:${config}/${number}`,
    category: 'snapshots',
    safety: 'your-call',
    clean: { kind: 'privileged', op: { op: 'snapper-delete', config, ids: [number] } },
    sizeBytes: 0,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'snapper',
    label: 'Snapper snapshot',
    recurrenceTip: null,
    note: null,
    unavailable,
    preselected: false,
    protected: false,
    sizeComplete: false,
    command: `/usr/bin/snapper --config ${config} delete ${number}`,
    snapshot: meta,
  };
}

function view(items: ScanItem[], configs: SnapperConfig[]): SnapshotsView {
  const category: CategoryResult = {
    id: 'snapper',
    category: 'snapshots',
    label: 'Snapper snapshots',
    items,
    readings: [],
    totalBytes: 0,
    error: null,
    denied: null,
  };
  return { source: 'snapper', category, failed: [], quotas: { state: 'off' }, configs };
}

const rootOnly = volume('btrfs', ['/']);
const rootConfig: SnapperConfig[] = [{ config: 'root', subvolume: '/' }];

function paths(items: readonly ScanItem[]): string[] {
  return items.map((item) => item.path);
}

describe('pinningSnapshots', () => {
  it('keeps snapshots taken before or at the start, and drops later or undated ones', () => {
    const items = [
      snapshotItem('root', 0, '', 'The live filesystem'),
      snapshotItem('root', 1, dateAt(-1)),
      snapshotItem('root', 2, dateAt(0)),
      snapshotItem('root', 3, dateAt(1)),
      snapshotItem('root', 4, 'yesterday'),
    ];
    const kept = pinningSnapshots(view(items, rootConfig), ['/var/log/x'], rootOnly, startedAt);
    expect(paths(kept)).toEqual(['snapper:root/1', 'snapper:root/2']);
  });

  it('covers a deleted path with the config of its deepest mount', () => {
    const items = [snapshotItem('root', 5, dateAt(-60))];
    expect(
      paths(pinningSnapshots(view(items, rootConfig), ['/var/log/x'], rootOnly, startedAt)),
    ).toEqual(['snapper:root/5']);

    const withPkg = volume('btrfs', ['/', '/var/cache/pacman/pkg']);
    expect(
      pinningSnapshots(view(items, rootConfig), ['/var/cache/pacman/pkg/x'], withPkg, startedAt),
    ).toEqual([]);
  });

  it('never covers with a config whose subvolume is unknown', () => {
    const items = [snapshotItem('root', 5, dateAt(-60))];
    const unknown: SnapperConfig[] = [{ config: 'root', subvolume: null }];
    expect(pinningSnapshots(view(items, unknown), ['/var/log/x'], rootOnly, startedAt)).toEqual([]);
  });

  it('covers with home only for paths under the /home mount', () => {
    const withHome = volume('btrfs', ['/', '/home']);
    const items = [snapshotItem('root', 5, dateAt(-60)), snapshotItem('home', 9, dateAt(-60))];
    const configs: SnapperConfig[] = [
      { config: 'root', subvolume: '/' },
      { config: 'home', subvolume: '/home' },
    ];
    expect(
      paths(pinningSnapshots(view(items, configs), ['/homes/x'], withHome, startedAt)),
    ).toEqual(['snapper:root/5']);
    expect(
      paths(pinningSnapshots(view(items, configs), ['/home/ana/x'], withHome, startedAt)),
    ).toEqual(['snapper:home/9']);
    // The deepest mount owns the path whatever order the mounts are listed in.
    const homeFirst = volume('btrfs', ['/home', '/']);
    expect(
      paths(pinningSnapshots(view(items, configs), ['/home/ana/x'], homeFirst, startedAt)),
    ).toEqual(['snapper:home/9']);
  });

  it('orders by config name, then snapshot number ascending', () => {
    const withHome = volume('btrfs', ['/', '/home']);
    const items = [
      snapshotItem('root', 10, dateAt(-60)),
      snapshotItem('root', 2, dateAt(-60)),
      snapshotItem('home', 7, dateAt(-60)),
      snapshotItem('home', 3, dateAt(-60)),
    ];
    const configs: SnapperConfig[] = [
      { config: 'root', subvolume: '/' },
      { config: 'home', subvolume: '/home' },
    ];
    expect(
      paths(
        pinningSnapshots(view(items, configs), ['/var/log/x', '/home/ana/x'], withHome, startedAt),
      ),
    ).toEqual(['snapper:home/3', 'snapper:home/7', 'snapper:root/2', 'snapper:root/10']);
  });

  it('keeps the unavailable reason of a returned Item', () => {
    const items = [snapshotItem('root', 1, dateAt(-60), 'The running system')];
    const kept = pinningSnapshots(view(items, rootConfig), ['/var/log/x'], rootOnly, startedAt);
    expect(kept.map((item) => item.unavailable)).toEqual(['The running system']);
  });

  it('returns nothing for a btrfs-source view', () => {
    const btrfs: SnapshotsView = { source: 'btrfs', filesystems: [] };
    expect(pinningSnapshots(btrfs, ['/var/log/x'], rootOnly, startedAt)).toEqual([]);
  });
});

describe('snapshotsAtMost', () => {
  it('reads the snapshots cause, and nothing from a record that predates it', () => {
    expect(snapshotsAtMost(undefined)).toBeNull();
    expect(snapshotsAtMost([])).toBeNull();
    expect(
      snapshotsAtMost([{ cause: 'snapshots', bytes: null, returnsOnItsOwn: false }]),
    ).toBeNull();
    expect(
      snapshotsAtMost([
        { cause: 'compression', bytes: null, returnsOnItsOwn: false },
        { cause: 'snapshots', atMostBytes: 7, bytes: null, returnsOnItsOwn: false },
      ]),
    ).toBe(7);
  });
});
