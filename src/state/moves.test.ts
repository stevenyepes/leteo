import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { cancelMove, getMoves, queueMove, resetMoves, subscribeMoves, useMoves } from './moves';
import {
  getSelection,
  keepSelectionWithin,
  reseedSelectionDelta,
  resetSelection,
  seedSelection,
  setCategorySelected,
  setItemSelected,
  setItemsSelected,
  setProtectedPaths,
} from './selection';

function item(
  path: string,
  safety: ScanItem['safety'],
  preselected: boolean,
  detector = 'large-file',
): ScanItem {
  return {
    path,
    category: safety === 'regenerates' ? 'build-artifacts' : 'large-files',
    safety,
    clean: { kind: 'remove-tree', path },
    sizeBytes: 4096,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector,
    label: 'Large file',
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected,
    protected: false,
    sizeComplete: true,
    command: `rm -- ${path}`,
  };
}

function result(id: string, items: ScanItem[]): CategoryResult {
  return {
    id,
    category: items[0]?.category ?? 'large-files',
    label: id,
    items,
    readings: [],
    totalBytes: items.reduce((sum, i) => sum + i.sizeBytes, 0),
    error: null,
    denied: null,
  };
}

function report(categories: CategoryResult[]): ScanReport {
  return {
    volume: {
      uuid: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 500_000_000_000,
      usedBytes: 200_000_000_000,
      availBytes: 275_000_000_000,
      mounts: [{ target: '/', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: true,
    },
    categories,
    denied: [],
    unclaimedBytes: 0,
    durationMs: 1,
    scannedAt: 1_700_000_000,
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
}

const disk = item('/home/u/vm/disk.qcow2', 'your-call', false, 'vm-image');
const iso = item('/home/u/iso/arch.iso', 'your-call', false);
// queueMove takes any path; the Plan refuses a move of the wrong detector. An emerald Item
// shows that a Category tick, which never touches amber Items, still cancels a move.
const target = item('/home/u/a/target', 'regenerates', true, 'cargo-target');
const otherTarget = item('/home/u/b/target', 'regenerates', false, 'cargo-target');
const large = result('large', [disk, iso]);
const build = result('build', [target, otherTarget]);

afterEach(() => {
  act(() => {
    resetMoves();
    resetSelection();
  });
});

describe('queueMove', () => {
  it('queues an Item to move into a folder', () => {
    queueMove(disk.path, '/run/media/u/Archive');
    expect(getMoves()).toEqual([{ path: disk.path, targetDir: '/run/media/u/Archive' }]);
  });

  it('replaces the folder of a move already queued, keeping its place', () => {
    queueMove(disk.path, '/run/media/u/Archive');
    queueMove(iso.path, '/run/media/u/Archive');
    queueMove(disk.path, '/mnt/backup');
    expect(getMoves()).toEqual([
      { path: disk.path, targetDir: '/mnt/backup' },
      { path: iso.path, targetDir: '/run/media/u/Archive' },
    ]);
  });

  it("unticks that Item's removal and leaves the others ticked", () => {
    setItemSelected(disk, true);
    setItemSelected(iso, true);
    queueMove(disk.path, '/mnt/backup');
    expect([...getSelection()]).toEqual([iso.path]);
  });

  it('returns a fresh array the caller may change', () => {
    queueMove(disk.path, '/mnt/backup');
    getMoves().pop();
    expect(getMoves()).toHaveLength(1);
  });
});

describe('cancelMove', () => {
  it('cancels only the move of that path', () => {
    queueMove(disk.path, '/mnt/backup');
    queueMove(iso.path, '/mnt/backup');
    cancelMove(disk.path);
    expect(getMoves()).toEqual([{ path: iso.path, targetDir: '/mnt/backup' }]);
  });

  it('publishes nothing when the path has no move', () => {
    const listener = vi.fn();
    const unsubscribe = subscribeMoves(listener);
    cancelMove(disk.path);
    unsubscribe();
    expect(listener).not.toHaveBeenCalled();
  });

  it('leaves the selection alone', () => {
    queueMove(disk.path, '/mnt/backup');
    setItemSelected(iso, true);
    cancelMove(disk.path);
    expect([...getSelection()]).toEqual([iso.path]);
  });
});

describe('ticking removal', () => {
  it('cancels the move of an Item ticked on its own', () => {
    queueMove(disk.path, '/mnt/backup');
    queueMove(iso.path, '/mnt/backup');
    setItemSelected(disk, true);
    expect(getMoves()).toEqual([{ path: iso.path, targetDir: '/mnt/backup' }]);
    expect(getSelection().has(disk.path)).toBe(true);
  });

  it('keeps the move when the Item is unticked', () => {
    queueMove(disk.path, '/mnt/backup');
    setItemSelected(disk, false);
    expect(getMoves()).toHaveLength(1);
  });

  it('keeps the move when opting in is refused', () => {
    const missing = { ...disk, unavailable: 'Not available.' };
    queueMove(disk.path, '/mnt/backup');
    setItemSelected(missing, true);
    expect(getMoves()).toHaveLength(1);
  });

  it('cancels the moves of the Items a Category tick selects', () => {
    queueMove(target.path, '/mnt/backup');
    queueMove(disk.path, '/mnt/backup');
    setCategorySelected(build, true);
    expect(getMoves()).toEqual([{ path: disk.path, targetDir: '/mnt/backup' }]);
    expect(getSelection().has(target.path)).toBe(true);
  });

  it('keeps the moves of amber Items a Category tick leaves alone', () => {
    queueMove(disk.path, '/mnt/backup');
    setCategorySelected(large, true);
    expect(getMoves()).toHaveLength(1);
  });

  it('cancels moves when Items are selected across Categories', () => {
    queueMove(otherTarget.path, '/mnt/backup');
    setItemsSelected([target, otherTarget], true);
    expect(getMoves()).toEqual([]);
  });

  it('keeps the moves when a Category is cleared', () => {
    queueMove(otherTarget.path, '/mnt/backup');
    setCategorySelected(build, false);
    expect(getMoves()).toHaveLength(1);
  });
});

describe('the selection seeded from a report', () => {
  it('never queues a move, even for a preselected Item', () => {
    const preselectedDisk = { ...disk, preselected: true };
    seedSelection(report([result('large', [preselectedDisk, iso]), build]));
    expect(getMoves()).toEqual([]);
  });

  it('cancels the moves queued against the previous report', () => {
    queueMove(disk.path, '/mnt/backup');
    seedSelection(report([large, build]));
    expect(getMoves()).toEqual([]);
  });

  it('never queues a move when a changed threshold reseeds it', () => {
    const before = report([large, build]);
    const after = report([
      result('large', [{ ...disk, preselected: true }, iso]),
      result('build', [target, { ...otherTarget, preselected: true }]),
    ]);
    seedSelection(before);
    reseedSelectionDelta(before, after);
    expect(getMoves()).toEqual([]);
  });
});

describe('keepSelectionWithin', () => {
  it('cancels the moves whose path left the report', () => {
    queueMove(disk.path, '/mnt/backup');
    queueMove(iso.path, '/mnt/backup');
    keepSelectionWithin(report([result('large', [iso])]));
    expect(getMoves()).toEqual([{ path: iso.path, targetDir: '/mnt/backup' }]);
  });

  it('cancels the move of an Item now unavailable', () => {
    queueMove(disk.path, '/mnt/backup');
    keepSelectionWithin(report([result('large', [{ ...disk, unavailable: 'Gone.' }])]));
    expect(getMoves()).toEqual([]);
  });

  it('publishes nothing when every move is still in the report', () => {
    queueMove(disk.path, '/mnt/backup');
    const listener = vi.fn();
    const unsubscribe = subscribeMoves(listener);
    keepSelectionWithin(report([large]));
    unsubscribe();
    expect(listener).not.toHaveBeenCalled();
  });
});

describe('setProtectedPaths', () => {
  it('cancels the moves a protected path covers', () => {
    queueMove(disk.path, '/mnt/backup');
    queueMove(iso.path, '/mnt/backup');
    setProtectedPaths(['/home/u/vm']);
    expect(getMoves()).toEqual([{ path: iso.path, targetDir: '/mnt/backup' }]);
  });
});

describe('useMoves', () => {
  it('re-renders with every change', () => {
    const { result: hook } = renderHook(() => useMoves());
    expect(hook.current.size).toBe(0);
    act(() => queueMove(disk.path, '/mnt/backup'));
    expect(hook.current.get(disk.path)).toBe('/mnt/backup');
    act(() => setItemSelected(disk, true));
    expect(hook.current.size).toBe(0);
  });
});
