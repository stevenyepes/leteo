import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import {
  getSelection,
  resetSelection,
  seedSelection,
  setCategorySelected,
  setItemSelected,
  useSelection,
} from './selection';

function item(path: string, safety: ScanItem['safety'], preselected: boolean): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety,
    clean: { kind: 'remove-tree', path },
    sizeBytes: 1024,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'cargo-target',
    label: 'Cargo target',
    recurrenceTip: null,
    note: null,
    preselected,
    sizeComplete: true,
    command: `rm -rf --one-file-system -- ${path}`,
  };
}

function result(id: string, items: ScanItem[]): CategoryResult {
  return {
    id,
    category: 'build-artifacts',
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
      mounts: [{ target: '/data', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: false,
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

const safePre = item('/home/u/a/target', 'regenerates', true);
const safeNotPre = item('/home/u/b/target', 'regenerates', false);
// Core never sends this, but the store must not trust that.
const amberPre = item('/home/u/games/big.iso', 'your-call', true);
const amber = item('/home/u/vm/disk.qcow2', 'your-call', false);
const otherSafe = item('/home/u/c/target', 'regenerates', true);

const mixed = result('mixed', [safePre, safeNotPre, amberPre, amber]);
const other = result('other', [otherSafe]);

afterEach(() => {
  act(() => resetSelection());
});

describe('seedSelection', () => {
  it('selects exactly the preselected emerald Items', () => {
    seedSelection(report([mixed, other]));
    expect([...getSelection()].sort()).toEqual([otherSafe.path, safePre.path].sort());
  });

  it('never seeds an amber Item, even a preselected one', () => {
    seedSelection(report([mixed]));
    expect(getSelection().has(amberPre.path)).toBe(false);
    expect(getSelection().has(amber.path)).toBe(false);
  });

  it('drops the paths of the previous report when reseeded', () => {
    seedSelection(report([mixed, other]));
    setItemSelected(amber, true);
    seedSelection(report([other]));
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });
});

describe('setCategorySelected', () => {
  it('selects only that result’s emerald Items, leaving amber ones unselected', () => {
    setCategorySelected(mixed, true);
    expect([...getSelection()].sort()).toEqual([safeNotPre.path, safePre.path].sort());
    expect(getSelection().has(otherSafe.path)).toBe(false);
  });

  it('clears only that result’s emerald Items', () => {
    seedSelection(report([mixed, other]));
    setItemSelected(amber, true);
    setCategorySelected(mixed, false);
    expect([...getSelection()].sort()).toEqual([amber.path, otherSafe.path].sort());
  });
});

describe('setItemSelected', () => {
  it('opts an amber Item in and out', () => {
    setItemSelected(amber, true);
    expect(getSelection().has(amber.path)).toBe(true);
    setItemSelected(amber, false);
    expect(getSelection().has(amber.path)).toBe(false);
  });
});

describe('snapshots', () => {
  it('publishes a new Set on every change', () => {
    const seen = [getSelection()];
    seedSelection(report([mixed]));
    seen.push(getSelection());
    setCategorySelected(mixed, true);
    seen.push(getSelection());
    setItemSelected(amber, true);
    seen.push(getSelection());
    resetSelection();
    seen.push(getSelection());
    expect(new Set(seen).size).toBe(seen.length);
  });

  it('keeps the same Set between changes', () => {
    seedSelection(report([mixed]));
    expect(getSelection()).toBe(getSelection());
  });

  it('re-renders useSelection subscribers on change', () => {
    const { result: hook } = renderHook(() => useSelection());
    expect(hook.current.size).toBe(0);
    act(() => {
      seedSelection(report([mixed]));
    });
    expect([...hook.current]).toEqual([safePre.path]);
  });
});
