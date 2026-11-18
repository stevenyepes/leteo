import { describe, expect, it } from 'vitest';
import type { Plan, PreflightResult, Step, StepPreflight } from '../lib/run';
import { countResults, describeResult, type ResultView, summarizePlan } from './review';

function step(id: number, expectedBytes: number, needsRoot: boolean): Step {
  return {
    id,
    title: `Step ${id}`,
    category: 'build-artifacts',
    itemIds: [id],
    itemPaths: [`/home/ana/project-${id}/target`],
    display: `rm -- /home/ana/project-${id}/target`,
    kind: needsRoot
      ? { kind: 'privileged', op: { op: 'coredump-clean' } }
      : { kind: 'user-command', argv: ['rm', '--', `/home/ana/project-${id}/target`] },
    needsRoot,
    expectedBytes,
    dependsOn: [],
  };
}

describe('summarizePlan', () => {
  it('sums expected bytes and counts gated and user Steps', () => {
    const plan: Plan = {
      steps: [step(1, 1024, false), step(2, 2048, true), step(3, 512, false)],
      fingerprint: 'a1b2c3d4e5f60718',
    };

    expect(summarizePlan(plan)).toStrictEqual({
      stepCount: 3,
      totalBytes: 3584,
      gatedCount: 1,
      userCount: 2,
    });
  });

  it('never counts a Move Step as gated', () => {
    const move: Step = {
      ...step(2, 4096, false),
      display: 'cp -- /a /b\nsync -- /b\ncmp -- /a /b\nrm -- /a',
      kind: {
        kind: 'move',
        source: '/a',
        destination: '/b',
        argvs: [
          ['cp', '--', '/a', '/b'],
          ['sync', '--', '/b'],
          ['cmp', '--', '/a', '/b'],
          ['rm', '--', '/a'],
        ],
      },
    };
    const plan: Plan = { steps: [step(1, 1024, true), move], fingerprint: 'a1b2c3d4e5f60718' };

    expect(move.needsRoot).toBe(false);
    expect(summarizePlan(plan)).toStrictEqual({
      stepCount: 2,
      totalBytes: 5120,
      gatedCount: 1,
      userCount: 1,
    });
    // Even a malformed Move marked needsRoot is not shown as a polkit Gate.
    expect(summarizePlan({ ...plan, steps: [{ ...move, needsRoot: true }] }).gatedCount).toBe(0);
  });

  it('returns zero counts for an empty Plan', () => {
    expect(summarizePlan({ steps: [], fingerprint: '0000000000000000' })).toStrictEqual({
      stepCount: 0,
      totalBytes: 0,
      gatedCount: 0,
      userCount: 0,
    });
  });
});

const changed = { label: 'changed since the Scan', tone: 'error', glyph: 'changed' } as const;
const cases: { result: PreflightResult; expected: ResultView }[] = [
  { result: { kind: 'ok' }, expected: { label: 'ok', tone: 'safe', glyph: 'check' } },
  {
    result: { kind: 'missing', path: '/missing' },
    expected: { label: 'missing', tone: 'inert', glyph: 'dash', detail: '/missing' },
  },
  {
    result: { kind: 'in-use', pid: 42, comm: 'cargo', cwd: '/project' },
    expected: { label: 'in use', tone: 'decision', glyph: 'pause', detail: 'PID 42 · cargo' },
  },
  {
    result: {
      kind: 'protected',
      path: '/home/ana/.ssh',
      resolved: '/home/ana/.ssh',
      protected: { kind: 'floor', floor: '/home/ana/.ssh' },
    },
    expected: { label: 'protected', tone: 'inert', glyph: 'shield', detail: '/home/ana/.ssh' },
  },
  {
    result: { kind: 'unreadable', path: '/secret', error: 'Permission denied (os error 13)' },
    expected: {
      label: 'unreadable',
      tone: 'error',
      glyph: 'lock',
      detail: 'Permission denied (os error 13)',
    },
  },
  {
    result: { kind: 'symlink', path: '/link' },
    expected: { ...changed, detail: '/link' },
  },
  {
    result: { kind: 'resolves-elsewhere', path: '/named', resolved: '/actual' },
    expected: { ...changed, detail: '/named → /actual' },
  },
  {
    result: { kind: 'device-changed', path: '/other-volume', recorded: 1, now: 2 },
    expected: { ...changed, detail: '/other-volume' },
  },
  {
    result: { kind: 'device-unknown', path: '/unknown-volume' },
    expected: { ...changed, detail: '/unknown-volume' },
  },
  {
    result: { kind: 'gate-not-available-yet' },
    expected: { label: 'not available yet', tone: 'inert', glyph: 'lock' },
  },
  {
    result: { kind: 'gate-asks-polkit' },
    expected: { label: 'asks for your password through polkit', tone: 'decision', glyph: 'lock' },
  },
  {
    result: { kind: 'gate-needs-package' },
    expected: {
      label: 'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm',
      tone: 'inert',
      glyph: 'lock',
    },
  },
  {
    result: { kind: 'not-a-file', path: '/home/ana/vms' },
    expected: { label: 'not a file', tone: 'error', glyph: 'changed', detail: '/home/ana/vms' },
  },
  {
    result: {
      kind: 'open-by',
      path: '/home/ana/vms/win.qcow2',
      pid: 4242,
      comm: 'qemu-system-x86',
    },
    expected: {
      label: 'open in a program',
      tone: 'decision',
      glyph: 'pause',
      detail: 'PID 4242 · qemu-system-x86',
    },
  },
  {
    result: { kind: 'destination-exists', path: '/mnt/big/win.qcow2' },
    expected: {
      label: 'destination already exists',
      tone: 'decision',
      glyph: 'shield',
      detail: '/mnt/big/win.qcow2',
    },
  },
  {
    result: { kind: 'destination-parent-missing', path: '/mnt/big/vms' },
    expected: {
      label: 'target folder is gone',
      tone: 'inert',
      glyph: 'dash',
      detail: '/mnt/big/vms',
    },
  },
  {
    result: { kind: 'destination-not-directory', path: '/mnt/big/vms' },
    expected: {
      label: 'target is not a folder',
      tone: 'error',
      glyph: 'changed',
      detail: '/mnt/big/vms',
    },
  },
  {
    result: { kind: 'destination-same-device', path: '/home/ana/elsewhere' },
    expected: {
      label: 'target is on the same Volume',
      tone: 'inert',
      glyph: 'dash',
      detail: '/home/ana/elsewhere · moving there frees nothing',
    },
  },
  {
    result: { kind: 'destination-pseudo-fs', path: '/tmp', fsType: 'tmpfs' },
    expected: {
      label: 'target is not a disk Volume',
      tone: 'error',
      glyph: 'dash',
      detail: '/tmp · is on tmpfs, not a disk Volume the file would survive on',
    },
  },
  {
    result: { kind: 'destination-pseudo-fs', path: '/mnt/remote', fsType: 'fuse.sshfs' },
    expected: {
      label: 'target is not a disk Volume',
      tone: 'error',
      glyph: 'dash',
      detail: '/mnt/remote · is on fuse.sshfs, not a disk Volume the file would survive on',
    },
  },
  {
    result: {
      kind: 'destination-too-large',
      path: '/run/media/ana/STICK',
      needed: 8_000_000_000,
      fsType: 'vfat',
    },
    expected: {
      label: 'too large for the target',
      tone: 'error',
      glyph: 'dash',
      detail: '/run/media/ana/STICK · vfat cannot hold one file of 8.0 GB',
    },
  },
  {
    result: { kind: 'no-space', path: '/mnt/big', needed: 40_000_000_000, avail: 12_400_000_000 },
    expected: {
      label: 'not enough space',
      tone: 'error',
      glyph: 'dash',
      detail: '/mnt/big · needs 40 GB plus room to spare, 12 GB free',
    },
  },
];

describe('describeResult', () => {
  it.each(cases)(
    'maps $result.kind to its label, tone, glyph and detail',
    ({ result, expected }) => {
      expect(describeResult(result)).toStrictEqual(expected);
    },
  );

  it('shows both protected paths when the resolved path differs', () => {
    expect(
      describeResult({
        kind: 'protected',
        path: '/named',
        resolved: '/home/ana/.ssh',
        protected: { kind: 'floor', floor: '/home/ana/.ssh' },
      }),
    ).toStrictEqual({
      label: 'protected',
      tone: 'inert',
      glyph: 'shield',
      detail: '/named → /home/ana/.ssh',
    });
  });

  it.each(cases.filter(({ result }) => result.kind !== 'gate-asks-polkit'))(
    'never says polkit or admin for $result.kind',
    ({ result }) => {
      const { label, detail } = describeResult(result);
      expect(`${label} ${detail ?? ''}`).not.toMatch(/polkit|admin/i);
    },
  );
});

describe('countResults', () => {
  it('counts results by displayed label, including kinds that share a label', () => {
    const results: StepPreflight[] = [
      { step: 1, result: { kind: 'ok' } },
      { step: 2, result: { kind: 'missing', path: '/missing' } },
      { step: 3, result: { kind: 'symlink', path: '/link' } },
      { step: 4, result: { kind: 'device-unknown', path: '/unknown' } },
      { step: 5, result: { kind: 'ok' } },
    ];

    expect(countResults(results)).toStrictEqual({
      ok: 2,
      missing: 1,
      'changed since the Scan': 2,
    });
    expect(countResults([])).toStrictEqual({});
  });
});
