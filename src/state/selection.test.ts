import { invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { itemKeysOf, qualifiedKey } from './itemKey';
import { getMoves, queueMove, resetMoves } from './moves';
import {
  clearRemovedInLastRun,
  deselectKeys,
  deselectPath,
  flushRememberedChoices,
  forgetChoices,
  getKeptFromLastPlan,
  getProtectedPaths,
  getRememberedCount,
  getRemovedInLastRun,
  getSelectedWorktrees,
  getSelection,
  keepSelectionWithin,
  markRemovedInLastRun,
  refreshProtectedPaths,
  rememberedChoicesReady,
  reseedSelectionDelta,
  resetSelection,
  SAVE_DELAY_MS,
  seedSelection,
  setCategorySelected,
  setItemSelected,
  setItemsSelected,
  setProtectedPaths,
  subscribeSelection,
  useKeptFromLastPlan,
  useProtectedPaths,
  useRememberedCount,
  useSelection,
} from './selection';

function item(
  path: string,
  safety: ScanItem['safety'],
  preselected: boolean,
  isProtected = false,
): ScanItem {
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
    unavailable: null,
    preselected,
    protected: isProtected,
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
// Core never preselects a protected Item, but the store must not trust that either.
const protectedPre = item('/home/u/work/target', 'regenerates', true, true);
// Core never preselects an unavailable Item, but the store must not trust that either.
const unavailablePre: ScanItem = {
  ...item('/var/cache/pacman/pkg', 'regenerates', true),
  unavailable: 'Install pacman-contrib to trim the pacman cache.',
};
const pacmanSibling = item('/home/u/.cache/yay', 'regenerates', true);

const mixed = result('mixed', [safePre, safeNotPre, amberPre, amber]);
const other = result('other', [otherSafe]);
const guarded = result('guarded', [protectedPre, safeNotPre]);
const toolless = result('toolless', [unavailablePre, pacmanSibling]);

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

  it('never seeds a protected Item, even a preselected emerald one', () => {
    seedSelection(report([guarded, other]));
    expect(getSelection().has(protectedPre.path)).toBe(false);
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });

  it('never seeds an unavailable Item, even a preselected emerald one', () => {
    seedSelection(report([toolless]));
    expect([...getSelection()]).toEqual([pacmanSibling.path]);
  });

  it('never seeds a path several Items share, even a preselected emerald one', () => {
    const sharedPre = item('/var/lib/docker', 'regenerates', true);
    const sharedAmber = item('/var/lib/docker', 'your-call', false);
    seedSelection(report([result('docker', [sharedPre, sharedAmber]), other]));
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });
});

describe('reseedSelectionDelta', () => {
  const flipped = (base: ScanItem, preselected: boolean): ScanItem => ({ ...base, preselected });

  it('keeps a manual opt-in on an Item whose flag did not change', () => {
    const before = report([mixed]);
    seedSelection(before);
    setItemSelected(safeNotPre, true);
    setItemSelected(amber, true);
    reseedSelectionDelta(before, report([mixed]));
    expect([...getSelection()].sort()).toEqual([amber.path, safeNotPre.path, safePre.path].sort());
  });

  it('keeps a manual opt-out on an Item whose flag did not change', () => {
    const before = report([mixed, other]);
    seedSelection(before);
    setItemSelected(safePre, false);
    reseedSelectionDelta(before, report([mixed, other]));
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });

  it('adds an Item flipped on and removes one flipped off, touching nothing else', () => {
    const before = report([mixed, other]);
    seedSelection(before);
    setItemSelected(otherSafe, false);
    const after = report([
      result('mixed', [flipped(safePre, false), flipped(safeNotPre, true), amberPre, amber]),
      other,
    ]);
    reseedSelectionDelta(before, after);
    expect([...getSelection()]).toEqual([safeNotPre.path]);
  });

  it('never adds an amber Item flipped on', () => {
    const before = report([mixed]);
    seedSelection(before);
    reseedSelectionDelta(before, report([result('mixed', [safePre, flipped(amber, true)])]));
    expect([...getSelection()]).toEqual([safePre.path]);
  });

  it('removes an amber opt-in flipped off', () => {
    const before = report([mixed]);
    seedSelection(before);
    setItemSelected(amberPre, true);
    reseedSelectionDelta(before, report([result('mixed', [safePre, flipped(amberPre, false)])]));
    expect([...getSelection()]).toEqual([safePre.path]);
  });

  it('never adds a protected Item flipped on, marked or protected since', () => {
    const marked = item('/home/u/work/target', 'regenerates', false, true);
    const since = item('/home/u/kept/target', 'regenerates', false);
    const before = report([result('guarded', [marked, since])]);
    seedSelection(before);
    setProtectedPaths(['/home/u/kept']);
    reseedSelectionDelta(
      before,
      report([result('guarded', [flipped(marked, true), flipped(since, true)])]),
    );
    expect(getSelection().size).toBe(0);
  });

  it('never adds an unavailable Item flipped on', () => {
    const flippedOff = { ...unavailablePre, preselected: false };
    const before = report([result('toolless', [flippedOff])]);
    seedSelection(before);
    reseedSelectionDelta(before, report([result('toolless', [unavailablePre])]));
    expect(getSelection().size).toBe(0);
  });

  it('never adds a path several Items share when one of them flips on', () => {
    const shared = item('/var/lib/docker', 'regenerates', false);
    const sharedAmber = item('/var/lib/docker', 'your-call', false);
    const before = report([result('docker', [shared, sharedAmber])]);
    seedSelection(before);
    reseedSelectionDelta(before, report([result('docker', [flipped(shared, true), sharedAmber])]));
    expect(getSelection().size).toBe(0);
  });

  it('publishes only when the selection changes', () => {
    const before = report([mixed]);
    seedSelection(before);
    const listener = vi.fn();
    const unsubscribe = subscribeSelection(listener);
    reseedSelectionDelta(before, report([mixed]));
    expect(listener).not.toHaveBeenCalled();
    reseedSelectionDelta(before, report([result('mixed', [flipped(safePre, false)])]));
    expect(listener).toHaveBeenCalledTimes(1);
    unsubscribe();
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

  it('skips a protected Item when selecting a result', () => {
    setCategorySelected(guarded, true);
    expect([...getSelection()]).toEqual([safeNotPre.path]);
  });

  it('skips an unavailable Item when selecting a result', () => {
    setCategorySelected(toolless, true);
    expect([...getSelection()]).toEqual([pacmanSibling.path]);
  });

  it('clears a protected Item that is somehow already selected', () => {
    // Selected while unprotected, then a rescan marked the same path protected.
    setItemSelected({ ...protectedPre, protected: false }, true);
    setCategorySelected(guarded, false);
    expect(getSelection().has(protectedPre.path)).toBe(false);
  });
});

describe('setItemsSelected', () => {
  // Items from several results, as one screen lists them.
  const listed = [safePre, safeNotPre, amberPre, amber, otherSafe, protectedPre];

  it('selects only the emerald selectable Items', () => {
    setItemsSelected(listed, true);
    expect([...getSelection()].sort()).toEqual(
      [otherSafe.path, safeNotPre.path, safePre.path].sort(),
    );
  });

  it('skips an unavailable emerald Item and selects its emerald sibling', () => {
    setItemsSelected([unavailablePre, pacmanSibling], true);
    expect([...getSelection()]).toEqual([pacmanSibling.path]);
  });

  it('skips an Item under a path protected since', () => {
    const work = item('/home/u/work/target', 'regenerates', true);
    setProtectedPaths(['/home/u/work']);
    setItemsSelected([work, safeNotPre], true);
    expect([...getSelection()]).toEqual([safeNotPre.path]);
  });

  it('clears the emerald Items and leaves an amber opt-in selected', () => {
    seedSelection(report([mixed, other]));
    setItemSelected(amber, true);
    setItemsSelected(listed, false);
    expect([...getSelection()]).toEqual([amber.path]);
  });

  it('notifies subscribers once per call', () => {
    const listener = vi.fn();
    const unsubscribe = subscribeSelection(listener);
    setItemsSelected(listed, true);
    expect(listener).toHaveBeenCalledTimes(1);
    setItemsSelected(listed, false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsubscribe();
  });

  it('publishes a new Set and leaves the previous one as it was', () => {
    seedSelection(report([other]));
    const before = getSelection();
    setItemsSelected(listed, true);
    expect(getSelection()).not.toBe(before);
    expect([...before]).toEqual([otherSafe.path]);
    const ticked = getSelection();
    setItemsSelected(listed, false);
    expect(getSelection()).not.toBe(ticked);
    expect(ticked.size).toBe(3);
  });
});

describe('setItemSelected', () => {
  it('opts an amber Item in and out', () => {
    setItemSelected(amber, true);
    expect(getSelection().has(amber.path)).toBe(true);
    setItemSelected(amber, false);
    expect(getSelection().has(amber.path)).toBe(false);
  });

  it('leaves the selection unchanged when opting a protected Item in', () => {
    seedSelection(report([other]));
    const before = getSelection();
    setItemSelected(protectedPre, true);
    expect(getSelection()).toBe(before);
    expect(getSelection().has(protectedPre.path)).toBe(false);
  });

  it('clears a protected Item that is somehow already selected', () => {
    // Selected while unprotected, then a rescan marked the same path protected.
    setItemSelected({ ...protectedPre, protected: false }, true);
    setItemSelected(protectedPre, false);
    expect(getSelection().has(protectedPre.path)).toBe(false);
  });

  it('leaves the selection unchanged when opting an unavailable Item in', () => {
    seedSelection(report([other]));
    const before = getSelection();
    setItemSelected(unavailablePre, true);
    expect(getSelection()).toBe(before);
  });

  it('clears an unavailable Item that is somehow already selected', () => {
    // Selected while its tool was installed, then a rescan found it gone.
    setItemSelected({ ...unavailablePre, unavailable: null }, true);
    setItemSelected(unavailablePre, false);
    expect(getSelection().has(unavailablePre.path)).toBe(false);
  });
});

describe('deselectPath', () => {
  it('unticks only that path', () => {
    seedSelection(report([mixed, other]));
    deselectPath(safePre.path);
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });

  it('publishes nothing when the path is not ticked', () => {
    seedSelection(report([other]));
    const before = getSelection();
    const listener = vi.fn();
    const unsubscribe = subscribeSelection(listener);
    deselectPath(safePre.path);
    unsubscribe();
    expect(listener).not.toHaveBeenCalled();
    expect(getSelection()).toBe(before);
  });
});

describe('deselectKeys', () => {
  it('unticks only the keys given', () => {
    seedSelection(report([mixed, other]));
    setItemSelected(amber, true);
    deselectKeys([safePre.path, amber.path, '/never/ticked']);
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });

  it('publishes nothing when no key given is ticked', () => {
    seedSelection(report([other]));
    const before = getSelection();
    const listener = vi.fn();
    const unsubscribe = subscribeSelection(listener);
    deselectKeys([safePre.path]);
    unsubscribe();
    expect(listener).not.toHaveBeenCalled();
    expect(getSelection()).toBe(before);
  });

  it('remembers leaving an emerald Item out of a report, never an amber one', () => {
    const scanned = report([mixed, other]);
    seedSelection(scanned);
    setItemSelected(amber, true);
    deselectKeys([safePre.path, amber.path], scanned);
    seedSelection(scanned);
    expect(getSelection().has(safePre.path)).toBe(false);
    expect(getSelection().has(amber.path)).toBe(false);
    expect(getSelection().has(otherSafe.path)).toBe(true);
  });
});

describe('keepSelectionWithin', () => {
  it('drops a selected path no Item of the report has, and keeps the others', () => {
    seedSelection(report([mixed, other]));
    keepSelectionWithin(report([mixed]));
    expect([...getSelection()]).toEqual([safePre.path]);
  });

  it('drops a selected path whose Item is now unavailable or protected', () => {
    setItemSelected(amber, true);
    setItemSelected(safeNotPre, true);
    setItemSelected(otherSafe, true);
    keepSelectionWithin(
      report([
        result('now', [
          { ...amber, unavailable: 'Its config is on another Volume.' },
          { ...safeNotPre, protected: true },
          otherSafe,
        ]),
      ]),
    );
    expect([...getSelection()]).toEqual([otherSafe.path]);
  });

  it('keeps the selection identity when nothing is dropped', () => {
    seedSelection(report([mixed]));
    const before = getSelection();
    keepSelectionWithin(report([mixed, toolless]));
    expect(getSelection()).toBe(before);
  });
});

describe('protected paths applied after the Scan', () => {
  // Marked unprotected by the Scan; /home/u/work is protected afterwards.
  const work = item('/home/u/work/target', 'regenerates', true);
  const workAmber = item('/home/u/work/disk.qcow2', 'your-call', false);
  const bench = item('/home/u/workbench/x', 'regenerates', true);
  const later = result('later', [work, bench]);

  it('does not seed a preselected emerald Item under a path protected since', () => {
    setProtectedPaths(['/home/u/work']);
    seedSelection(report([later]));
    expect([...getSelection()]).toEqual([bench.path]);
  });

  it('does not select it from its category or as an Item', () => {
    setProtectedPaths(['/home/u/work']);
    setCategorySelected(later, true);
    expect([...getSelection()]).toEqual([bench.path]);
    setItemSelected(work, true);
    setItemSelected(workAmber, true);
    expect([...getSelection()]).toEqual([bench.path]);
  });

  it('prunes selected Items equal to, under or holding a newly protected path', () => {
    const equal = item('/home/u/work', 'your-call', false);
    const holder = item('/home/u', 'your-call', false);
    seedSelection(report([later]));
    setItemSelected(equal, true);
    setItemSelected(holder, true);
    setItemSelected(workAmber, true);

    setProtectedPaths(['/home/u/work']);

    expect([...getSelection()]).toEqual([bench.path]);
    expect(getProtectedPaths()).toEqual(['/home/u/work']);
  });

  it('publishes only when the list or the selection changes', () => {
    seedSelection(report([other]));
    const before = getSelection();
    setProtectedPaths(['/srv/data']);
    expect(getSelection()).toBe(before);
    const { result: hook } = renderHook(() => useProtectedPaths());
    let renders = 0;
    renderHook(() => {
      renders += 1;
      return useSelection();
    });
    const settled = renders;
    act(() => setProtectedPaths(['/srv/data']));
    expect(renders).toBe(settled);
    act(() => setProtectedPaths(['/srv/data', '/srv/more']));
    expect(hook.current).toEqual(['/srv/data', '/srv/more']);
  });

  it('refreshes the list from get_settings', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({
      staleAfterDays: 14,
      agentCheckoutRoots: [],
      scanStaleAfterHours: 24,
      protectedPaths: ['/home/u/work'],
      excludedPaths: [],
      ignoredVolumes: [],
      disabledDetectors: [],
    });
    seedSelection(report([later]));
    await act(() => refreshProtectedPaths());
    expect(getProtectedPaths()).toEqual(['/home/u/work']);
    expect([...getSelection()]).toEqual([bench.path]);
  });

  it('drops a get_settings result that lands after a newer list was applied', async () => {
    let answer: (value: unknown) => void = () => {};
    vi.mocked(invoke).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const refresh = refreshProtectedPaths();
    setProtectedPaths(['/a', '/x']);
    answer({
      staleAfterDays: 14,
      agentCheckoutRoots: [],
      scanStaleAfterHours: 24,
      protectedPaths: ['/a'],
      excludedPaths: [],
      ignoredVolumes: [],
      disabledDetectors: [],
    });
    await act(() => refresh);

    expect(getProtectedPaths()).toEqual(['/a', '/x']);
    const underX = item('/x/target', 'regenerates', true);
    setItemSelected(underX, true);
    expect(getSelection().has(underX.path)).toBe(false);
  });

  it('keeps the current list and logs when get_settings fails', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    setProtectedPaths(['/home/u/work']);
    vi.mocked(invoke).mockRejectedValueOnce('cannot read settings.json');
    await act(() => refreshProtectedPaths());
    expect(getProtectedPaths()).toEqual(['/home/u/work']);
    expect(error).toHaveBeenCalledWith(
      '[leteo] could not load the protected paths:',
      'cannot read settings.json',
    );
    error.mockRestore();
  });

  it('is cleared by resetSelection', () => {
    setProtectedPaths(['/home/u/work']);
    resetSelection();
    expect(getProtectedPaths()).toEqual([]);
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

describe('selection keys at a shared path', () => {
  const DOCKER = '/var/lib/docker';
  const prune = (label: string, safety: ScanItem['safety'], preselected = false): ScanItem => ({
    ...item(DOCKER, safety, preselected),
    detector: 'docker',
    label,
  });
  const cache = prune('Build cache', 'regenerates', true);
  const volumes = prune('Volumes', 'your-call');
  const shared = report([
    result('docker', [cache, volumes]),
    result('t', [item('/w/a', 'regenerates', true)]),
  ]);
  const keys = itemKeysOf(shared);
  const CACHE = `${DOCKER}\0docker\0Build cache`;
  const VOLUMES = `${DOCKER}\0docker\0Volumes`;

  afterEach(() => resetSelection());

  it('seeds a preselected emerald Item at a shared path by its own key', () => {
    seedSelection(shared);
    expect([...getSelection()].sort()).toEqual([CACHE, '/w/a']);
  });

  it('opts in and clears one Item at a shared path alone', () => {
    setItemSelected(volumes, true, keys);
    expect([...getSelection()]).toEqual([VOLUMES]);
    setItemSelected(cache, true, keys);
    setItemSelected(volumes, false, keys);
    expect([...getSelection()]).toEqual([CACHE]);
  });

  it('never opts in an Item whose key another Item also has', () => {
    const twins = report([result('docker', [volumes, volumes])]);
    setItemSelected(volumes, true, itemKeysOf(twins));
    expect(getSelection().size).toBe(0);
    seedSelection(report([result('docker', [cache, cache])]));
    expect(getSelection().size).toBe(0);
  });

  it('drops a qualified key when its path is protected', () => {
    setItemSelected(cache, true, keys);
    setItemSelected(volumes, true, keys);
    setProtectedPaths(['/var/lib']);
    expect(getSelection().size).toBe(0);
  });

  it('unticks every Item at a path a move is queued for', () => {
    setItemSelected(cache, true, keys);
    setItemSelected(volumes, true, keys);
    deselectPath(DOCKER);
    expect(getSelection().size).toBe(0);
  });

  it('keeps a qualified key within a report that still has it, and drops a bare path', () => {
    setItemSelected(volumes, true, keys);
    setItemSelected(cache, true);
    expect([...getSelection()].sort()).toEqual([DOCKER, VOLUMES]);
    keepSelectionWithin(shared);
    expect([...getSelection()]).toEqual([VOLUMES]);
    keepSelectionWithin(report([result('docker', [cache])]));
    expect(getSelection().size).toBe(0);
  });
});

describe('remembered choices', () => {
  it('keeps an emerald opt-out across a new Scan instead of the pre-selection', () => {
    seedSelection(report([mixed, other]));
    setItemSelected(safePre, false);
    seedSelection(report([mixed, other]));
    expect([...getSelection()]).toEqual([otherSafe.path]);
    expect(getKeptFromLastPlan()).toBe(1);
  });

  it('keeps an emerald opt-in across a new Scan', () => {
    seedSelection(report([mixed]));
    setItemSelected(safeNotPre, true);
    seedSelection(report([mixed]));
    expect([...getSelection()].sort()).toEqual([safePre.path, safeNotPre.path].sort());
    expect(getKeptFromLastPlan()).toBe(1);
  });

  it('never carries an amber opt-in into a new Scan', () => {
    seedSelection(report([mixed]));
    setItemSelected(amber, true);
    setItemSelected(amberPre, true);
    expect(getSelection().has(amber.path)).toBe(true);
    seedSelection(report([mixed]));
    expect([...getSelection()]).toEqual([safePre.path]);
    expect(getKeptFromLastPlan()).toBe(0);
  });

  it('remembers what the bulk toggles chose, emerald Items only', () => {
    seedSelection(report([mixed, other]));
    setCategorySelected(other, false);
    setItemsSelected([safeNotPre, amber], true);
    seedSelection(report([mixed, other]));
    expect([...getSelection()].sort()).toEqual([safePre.path, safeNotPre.path].sort());
    expect(getKeptFromLastPlan()).toBe(2);
  });

  it('counts only the choices that differ from the pre-selection', () => {
    seedSelection(report([mixed]));
    setItemSelected(safePre, false);
    setItemSelected(safePre, true);
    seedSelection(report([mixed]));
    expect([...getSelection()]).toEqual([safePre.path]);
    expect(getKeptFromLastPlan()).toBe(0);
  });

  it('never applies an opt-in to an Item now protected or unavailable', () => {
    seedSelection(report([mixed]));
    setItemSelected(safeNotPre, true);
    const nowProtected = { ...safeNotPre, protected: true };
    const nowToolless = { ...safeNotPre, unavailable: 'Install the tool.' };
    seedSelection(report([result('mixed', [nowProtected])]));
    expect(getSelection().size).toBe(0);
    seedSelection(report([result('mixed', [nowToolless])]));
    expect(getSelection().size).toBe(0);
    setProtectedPaths([safeNotPre.path]);
    seedSelection(report([mixed]));
    expect(getSelection().has(safeNotPre.path)).toBe(false);
  });

  it('follows an Item whose key becomes qualified when another Item shares its path', () => {
    seedSelection(report([mixed]));
    setItemSelected(safeNotPre, true);
    const sibling = { ...safeNotPre, detector: 'other', label: 'Other' };
    const next = report([result('mixed', [safeNotPre, sibling])]);
    seedSelection(next);
    expect([...getSelection()]).toEqual([qualifiedKey(safeNotPre)]);
  });

  it('keeps a remembered choice when the pre-selection threshold flips the Item', () => {
    const before = report([result('mixed', [safeNotPre])]);
    seedSelection(before);
    setItemSelected(safeNotPre, false);
    const after = report([result('mixed', [{ ...safeNotPre, preselected: true }])]);
    reseedSelectionDelta(before, after);
    expect(getSelection().size).toBe(0);
  });

  it('publishes the kept count to useKeptFromLastPlan', () => {
    const { result: hook } = renderHook(useKeptFromLastPlan);
    expect(hook.current).toBe(0);
    act(() => {
      seedSelection(report([mixed]));
      setItemSelected(safePre, false);
      seedSelection(report([mixed]));
    });
    expect(hook.current).toBe(1);
  });

  it('forgets everything on reset', () => {
    seedSelection(report([mixed]));
    setItemSelected(safePre, false);
    resetSelection();
    seedSelection(report([mixed]));
    expect([...getSelection()]).toEqual([safePre.path]);
  });
});

describe('removed in last Run', () => {
  const held = report([mixed, other]);
  const uuid = held.volume.uuid;

  it('deselects the removed Items and marks them by qualified key', () => {
    seedSelection(held);
    markRemovedInLastRun(held, [safePre.path]);
    expect([...getSelection()]).toEqual([otherSafe.path]);
    expect(getRemovedInLastRun()).toEqual({ volume: uuid, keys: new Set([qualifiedKey(safePre)]) });
  });

  it('refuses to select a removed Item again, by any toggle', () => {
    seedSelection(held);
    markRemovedInLastRun(held, [safePre.path]);
    setItemSelected(safePre, true);
    setItemsSelected([safePre], true);
    setCategorySelected(mixed, true);
    expect(getSelection().has(safePre.path)).toBe(false);
  });

  it('seeds no removed Item, even a remembered opt-in, until the marks end', () => {
    seedSelection(held);
    setItemSelected(safeNotPre, true);
    markRemovedInLastRun(held, [safePre.path, safeNotPre.path]);
    seedSelection(held);
    expect([...getSelection()]).toEqual([otherSafe.path]);

    clearRemovedInLastRun(uuid);
    seedSelection(held);
    expect([...getSelection()].sort()).toEqual(
      [safePre.path, safeNotPre.path, otherSafe.path].sort(),
    );
  });

  it('adds to the marks of the same Volume and replaces those of another', () => {
    markRemovedInLastRun(held, [safePre.path]);
    markRemovedInLastRun(held, [otherSafe.path]);
    expect(getRemovedInLastRun()?.keys).toEqual(
      new Set([qualifiedKey(safePre), qualifiedKey(otherSafe)]),
    );
    const elsewhere = { ...held, volume: { ...held.volume, uuid: 'other' } };
    markRemovedInLastRun(elsewhere, [safeNotPre.path]);
    expect(getRemovedInLastRun()).toEqual({
      volume: 'other',
      keys: new Set([qualifiedKey(safeNotPre)]),
    });
  });

  it('ends the marks only for their own Volume', () => {
    markRemovedInLastRun(held, [safePre.path]);
    clearRemovedInLastRun('other');
    expect(getRemovedInLastRun()).not.toBeNull();
    clearRemovedInLastRun(uuid);
    expect(getRemovedInLastRun()).toBeNull();
  });
});

describe('remembered choices across a restart', () => {
  const NOW_MS = 1_800_000_000_000;
  const defaultInvoke = vi.mocked(invoke).getMockImplementation();

  /** Answers load_remembered_choices with `choices`, or with `load` when given. */
  function onDisk(choices: unknown, load?: () => Promise<unknown>): void {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'load_remembered_choices') return load ? load() : choices;
      return defaultInvoke?.(cmd, args);
    });
  }

  function calls(cmd: string): unknown[] {
    return vi
      .mocked(invoke)
      .mock.calls.filter(([name]) => name === cmd)
      .map(([, args]) => args);
  }

  function saved(): { key: string; chosen: boolean; seenAt: number }[] {
    const all = calls('save_remembered_choices') as {
      choices: { key: string; chosen: boolean; seenAt: number }[];
    }[];
    return all[all.length - 1]?.choices ?? [];
  }

  afterEach(() => {
    vi.useRealTimers();
    vi.mocked(invoke).mockImplementation(defaultInvoke ?? (async () => undefined));
    vi.mocked(invoke).mockClear();
  });

  it('loads once and seeds an emerald choice from the file', async () => {
    onDisk([{ key: qualifiedKey(safeNotPre), chosen: true, seenAt: 1_600_000_000 }]);
    await Promise.all([rememberedChoicesReady(), rememberedChoicesReady()]);
    expect(calls('load_remembered_choices')).toHaveLength(1);
    expect(getRememberedCount()).toBe(1);
    seedSelection(report([mixed]));
    expect([...getSelection()].sort()).toEqual([safePre.path, safeNotPre.path].sort());
    expect(getKeptFromLastPlan()).toBe(1);
  });

  it('never re-ticks an amber Item, whatever the file says, and drops its choice', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    onDisk([
      { key: qualifiedKey(amber), chosen: true, seenAt: 1_600_000_000 },
      { key: qualifiedKey(amberPre), chosen: true, seenAt: 1_600_000_000 },
    ]);
    await rememberedChoicesReady();
    seedSelection(report([mixed]));
    expect([...getSelection()]).toEqual([safePre.path]);
    expect(getKeptFromLastPlan()).toBe(0);
    expect(getRememberedCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(calls('save_remembered_choices')).toEqual([{ choices: [] }]);
  });

  it('marks a remembered Item seen as of the Scan that has it', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    onDisk([{ key: qualifiedKey(safePre), chosen: false, seenAt: 1_600_000_000 }]);
    await rememberedChoicesReady();
    seedSelection(report([mixed]));
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(saved()).toEqual([{ key: qualifiedKey(safePre), chosen: false, seenAt: 1_700_000_000 }]);
  });

  it('writes nothing when a seed changes no remembered choice', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    onDisk([{ key: qualifiedKey(safePre), chosen: false, seenAt: 1_750_000_000 }]);
    await rememberedChoicesReady();
    seedSelection(report([mixed]));
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS * 2);
    expect(calls('save_remembered_choices')).toHaveLength(0);
  });

  it('writes the choices once, after the changes go quiet', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    onDisk([]);
    await rememberedChoicesReady();
    seedSelection(report([mixed]));
    setItemSelected(safePre, false);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS - 1);
    setItemSelected(safeNotPre, true);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS - 1);
    expect(calls('save_remembered_choices')).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls('save_remembered_choices')).toHaveLength(1);
    expect(saved()).toEqual(
      expect.arrayContaining([
        { key: qualifiedKey(safePre), chosen: false, seenAt: NOW_MS / 1000 },
        { key: qualifiedKey(safeNotPre), chosen: true, seenAt: NOW_MS / 1000 },
      ]),
    );
    expect(saved()).toHaveLength(2);
  });

  it('writes nothing before the load lands, and a choice made meanwhile wins', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    let land: (value: unknown) => void = () => {};
    onDisk(null, () => new Promise((resolve) => (land = resolve)));
    const ready = rememberedChoicesReady();
    setItemSelected(safePre, false);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS * 2);
    expect(calls('save_remembered_choices')).toHaveLength(0);
    land([
      { key: qualifiedKey(safePre), chosen: true, seenAt: 1_600_000_000 },
      { key: qualifiedKey(otherSafe), chosen: false, seenAt: 1_600_000_000 },
    ]);
    await ready;
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(saved()).toEqual(
      expect.arrayContaining([
        { key: qualifiedKey(safePre), chosen: false, seenAt: NOW_MS / 1000 },
        { key: qualifiedKey(otherSafe), chosen: false, seenAt: 1_600_000_000 },
      ]),
    );
  });

  it('leaves the file as it is for the session when the load fails', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    onDisk(null, async () => {
      throw new Error('no data dir');
    });
    await rememberedChoicesReady();
    expect(error).toHaveBeenCalled();
    seedSelection(report([mixed]));
    setItemSelected(safePre, false);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    await flushRememberedChoices();
    expect(calls('save_remembered_choices')).toHaveLength(0);
    // The choice still holds for this session.
    seedSelection(report([mixed]));
    expect(getSelection().size).toBe(0);
    error.mockRestore();
  });

  it('keeps the choices in memory when a write fails, and writes them on the next change', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    onDisk([]);
    await rememberedChoicesReady();
    vi.mocked(invoke).mockRejectedValueOnce('disk full');
    setItemSelected(safePre, false);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(error).toHaveBeenCalled();
    expect(getRememberedCount()).toBe(1);
    setItemSelected(safeNotPre, true);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(saved()).toHaveLength(2);
    error.mockRestore();
  });

  it('forgets every choice, cancels a pending write and writes an empty file', async () => {
    vi.useFakeTimers({ now: NOW_MS });
    onDisk([{ key: qualifiedKey(safePre), chosen: false, seenAt: 1_600_000_000 }]);
    await rememberedChoicesReady();
    setItemSelected(safeNotPre, true);
    const { result: count } = renderHook(useRememberedCount);
    expect(count.current).toBe(2);
    await act(() => forgetChoices());
    expect(count.current).toBe(0);
    expect(calls('forget_remembered_choices')).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS * 2);
    expect(calls('save_remembered_choices')).toHaveLength(0);
    seedSelection(report([mixed]));
    expect([...getSelection()]).toEqual([safePre.path]);
    expect(getKeptFromLastPlan()).toBe(0);
  });

  it('drops a load that lands after the choices were forgotten', async () => {
    let land: (value: unknown) => void = () => {};
    onDisk(null, () => new Promise((resolve) => (land = resolve)));
    const ready = rememberedChoicesReady();
    await forgetChoices();
    land([{ key: qualifiedKey(safePre), chosen: false, seenAt: 1_600_000_000 }]);
    await ready;
    expect(getRememberedCount()).toBe(0);
  });

  it('rejects forgetting when the file cannot be written, with memory cleared', async () => {
    onDisk([]);
    await rememberedChoicesReady();
    setItemSelected(safePre, false);
    vi.mocked(invoke).mockRejectedValueOnce('read-only file system');
    await expect(forgetChoices()).rejects.toBe('read-only file system');
    expect(getRememberedCount()).toBe(0);
  });
});

describe('agent worktrees', () => {
  afterEach(() => {
    resetMoves();
    resetSelection();
  });

  const root = '/home/u/a/.claude/worktrees/fix';
  const worktree: ScanItem = {
    ...item(root, 'your-call', false),
    detector: 'agent-worktree',
    agentWorktree: { main: '/home/u/a', branch: 'fix', unpushed: 0, ignored: [] },
  };
  const inside = item(`${root}/target`, 'regenerates', true);
  const sibling = item(`${root}-2/target`, 'regenerates', true);
  const scan = report([result('cargo', [inside, sibling]), result('agent', [worktree])]);

  it('never seeds a worktree, and ticking one replaces what is inside it', () => {
    seedSelection(scan);
    expect([...getSelection()]).toEqual([inside.path, sibling.path]);
    queueMove(`${root}/disk.img`, '/mnt/big');
    setItemSelected(worktree, true);
    expect([...getSelection()]).toEqual([sibling.path, root]);
    expect(getSelectedWorktrees()).toEqual([root]);
    expect(getMoves()).toEqual([]);
  });

  it('is replaced by an explicit tick or a move inside it, never by a bulk one', () => {
    setItemSelected(worktree, true);
    setItemsSelected([inside, sibling], true);
    expect([...getSelection()]).toEqual([root, sibling.path]);
    setItemSelected(inside, true);
    expect([...getSelection()]).toEqual([sibling.path, inside.path]);
    expect(getSelectedWorktrees()).toEqual([]);

    setItemSelected(worktree, true);
    queueMove(`${root}/disk.img`, '/mnt/big');
    expect(getSelection().has(root)).toBe(false);
    expect(getMoves()).toHaveLength(1);
  });

  it('marks everything inside a removed worktree as removed', () => {
    seedSelection(scan);
    setItemSelected(worktree, true);
    markRemovedInLastRun(scan, [root]);
    expect(getRemovedInLastRun()?.keys).toEqual(
      new Set([qualifiedKey(inside), qualifiedKey(worktree)]),
    );
    expect([...getSelection()]).toEqual([sibling.path]);
  });
});
