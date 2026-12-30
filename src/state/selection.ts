import { useSyncExternalStore } from 'react';
import {
  forgetRememberedChoices,
  loadRememberedChoices,
  type RememberedChoice,
  saveRememberedChoices,
} from '../lib/remembered';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { getSettings, protectingEntry } from '../lib/settings';
import { type ItemKeys, itemKey, itemKeysOf, NO_KEYS, pathOfKey, qualifiedKey } from './itemKey';
import { dropMoves, keepMovesWhere } from './moveQueue';
import { isCovered, isWithin } from './worktrees';

// The selected Items, by selection key (./itemKey): the Item's path, or a qualified key
// when several Items share it. Every change publishes a new Set, so
// `useSyncExternalStore` sees it by identity; a published Set is never mutated.
//
// The store also holds the current protected paths. `ScanItem.protected` was marked when
// the Scan ran (D138); the current list applies on top of it, so a path protected since
// is neither selected nor counted as reclaimable. Display and selection only: the Run's
// preflight is the guard.
//
// Every list applied bumps a generation, and a fetch applies its answer only if the
// generation is still the one it started under, so it never overwrites a newer list.
//
// Ticking an Item's removal cancels any move queued for it in ./moves, which in turn
// unticks removal when a move is queued: an Item is moved or removed, never both.
//
// The store remembers the user's explicit choices about emerald Items, by qualified key
// (./itemKey), so a Rescan or a cached load seeds them back instead of the pre-selection.
// Only emerald choices are remembered, opt-ins and opt-outs alike: an amber Item is never
// pre-selected, so an amber opt-in is never carried into a new Scan (AGENTS.md §2).
//
// The remembered choices outlast a restart: Rust keeps them in the app data dir
// (../lib/remembered). `rememberedChoicesReady` loads them once; a Scan or cached load waits
// for it before seeding (./scan). Every change is written after `SAVE_DELAY_MS` of quiet,
// one write at a time, and never before the load has landed, so a write cannot replace the
// file with less than it held. A failed load turns writing off for the session and leaves the
// file as it is. The file holds no Safety: a choice applies only to an Item that is emerald
// in the Scan being seeded, and a seed drops the choice of an Item that is no longer
// emerald. Each choice carries when its Item was last chosen or seen in a seeded Scan; Rust
// drops those not seen for 90 days and keeps at most 5000.
//
// After a Run, the Items whose Steps ended `done` are marked removed in last Run until a
// Scan of their Volume completes: they are deselected, refused by the selection, and not
// counted by the Overview.

// An agent worktree is listed beside the Items inside it, and removing it removes them, so
// the two are never selected together (D315): the last one ticked wins. Only
// `setItemSelected` ticks a worktree, an amber Item, so it is where they are noted.

/** The Items a Run removed, by qualified key, and the Volume they were on. */
export interface RemovedInLastRun {
  volume: string;
  keys: ReadonlySet<string>;
}

let selection: ReadonlySet<string> = new Set();
// Selection key → path of each worktree ticked; `publish` drops those no longer selected.
const worktreeKeys = new Map<string, string>();
let selectedWorktrees: readonly string[] = [];
let protectedPaths: readonly string[] = [];
let protectedGeneration = 0;
/** A remembered choice: true to remove the Item, and when it was last chosen or seen. */
interface Choice {
  chosen: boolean;
  seenAt: number;
}

/** How long the remembered choices stay unchanged before they are written. */
export const SAVE_DELAY_MS = 1000;

// Qualified key → the user's last explicit choice for that emerald Item.
let remembered = new Map<string, Choice>();
// The load of the remembered choices from disk, started once; settles, never rejects.
let choicesLoad: Promise<void> | null = null;
// Bumped by resetSelection and forgetChoices; a load that lands under another drops its answer.
let choicesGeneration = 0;
// Whether the choices on disk are known, so a write cannot drop what the file held.
let choicesLoaded = false;
// False once a load failed: the file is then left as it is for the session.
let choicesWritable = true;
// Whether `remembered` changed since the last write was queued.
let choicesDirty = false;
let saveTimer: ReturnType<typeof setTimeout> | null = null;
// The writes queued, in order; settles, never rejects.
let choiceWrites: Promise<void> = Promise.resolve();
// How many Items the last seed set from a remembered choice rather than the pre-selection.
let keptFromLastPlan = 0;
let removedInLastRun: RemovedInLastRun | null = null;
const listeners = new Set<() => void>();

function notify(): void {
  for (const listener of listeners) listener();
}

function publish(next: ReadonlySet<string>): void {
  selection = next;
  for (const key of worktreeKeys.keys()) if (!next.has(key)) worktreeKeys.delete(key);
  selectedWorktrees = [...worktreeKeys.values()];
  notify();
}

function nowSecs(): number {
  return Math.floor(Date.now() / 1000);
}

function cancelSave(): void {
  if (saveTimer === null) return;
  clearTimeout(saveTimer);
  saveTimer = null;
}

/** Notes a change to `remembered` and, once the load landed, (re)starts the save delay. */
function choicesChanged(): void {
  choicesDirty = true;
  if (!(choicesLoaded && choicesWritable)) return;
  cancelSave();
  saveTimer = setTimeout(() => {
    saveTimer = null;
    flushRememberedChoices();
  }, SAVE_DELAY_MS);
}

/**
 * Queues a write of the remembered choices now, if any changed and the load has landed;
 * resolves once every write queued so far has settled. A failed write is logged and the
 * choices stay in memory; the next change writes them again.
 */
export function flushRememberedChoices(): Promise<void> {
  cancelSave();
  if (!(choicesDirty && choicesLoaded && choicesWritable)) return choiceWrites;
  choicesDirty = false;
  const choices: RememberedChoice[] = [...remembered].map(([key, choice]) => ({
    key,
    ...choice,
  }));
  choiceWrites = choiceWrites
    .then(() => saveRememberedChoices(choices))
    .catch((reason: unknown) => {
      console.error('[leteo] could not save the remembered choices:', reason);
    });
  return choiceWrites;
}

/**
 * Loads the remembered choices from disk the first time it is called; every call returns
 * the same promise, which never rejects. A choice made before the load lands wins over the
 * file's.
 */
export function rememberedChoicesReady(): Promise<void> {
  if (choicesLoad !== null) return choicesLoad;
  const mine = choicesGeneration;
  choicesLoad = loadRememberedChoices().then(
    (choices) => {
      if (mine !== choicesGeneration) return;
      for (const { key, chosen, seenAt } of choices) {
        if (!remembered.has(key)) remembered.set(key, { chosen, seenAt });
      }
      choicesLoaded = true;
      if (choicesDirty) choicesChanged();
      notify();
    },
    (reason: unknown) => {
      if (mine !== choicesGeneration) return;
      console.error('[leteo] could not load the remembered choices:', reason);
      choicesWritable = false;
      choicesLoaded = true;
      notify();
    },
  );
  return choicesLoad;
}

/** How many choices are remembered. */
export function getRememberedCount(): number {
  return remembered.size;
}

export function useRememberedCount(): number {
  return useSyncExternalStore(subscribeSelection, getRememberedCount, getRememberedCount);
}

/**
 * Forgets every remembered choice, in memory and on disk, where an empty list replaces the
 * file. The selection on screen is left as it is; the next seed uses the pre-selection.
 * Rejects when the file could not be written; memory is cleared either way.
 */
export function forgetChoices(): Promise<void> {
  choicesGeneration += 1;
  cancelSave();
  remembered = new Map();
  choicesDirty = false;
  choicesLoaded = true;
  choicesWritable = true;
  const forgotten = choiceWrites.then(() => forgetRememberedChoices());
  choiceWrites = forgotten.catch(() => {});
  notify();
  return forgotten;
}

/** Records the user's explicit choice for the emerald `item`. */
function remember(item: ScanItem, on: boolean): void {
  remembered.set(qualifiedKey(item), { chosen: on, seenAt: nowSecs() });
  choicesChanged();
}

/** Whether `item` is among the Items marked removed in last Run. */
function isRemoved(item: ScanItem): boolean {
  return removedInLastRun?.keys.has(qualifiedKey(item)) ?? false;
}

/** Calls `listener` after every publish; returns the unsubscribe. */
export function subscribeSelection(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function isEmerald(item: ScanItem): boolean {
  return item.safety === 'regenerates';
}

/**
 * Whether `item` may be selected at all: a protected Item never is, whatever its colour,
 * whether the Scan marked it or a path protected since covers it; nor is an unavailable
 * one, such as an Item whose cleaning tool is not installed, nor one removed in last Run.
 */
function isSelectable(item: ScanItem): boolean {
  return (
    !item.protected &&
    item.unavailable === null &&
    protectingEntry(item.path, protectedPaths) === null &&
    !isRemoved(item)
  );
}

/**
 * Removes `item` from `next` by its `key`, and by its bare path too: a path selected before
 * another Item came to share it names no Item now, so clearing the Item clears it as well.
 */
function clear(next: Set<string>, item: ScanItem, key: string): void {
  next.delete(key);
  next.delete(item.path);
}

/** Whether `item` has a key that names it alone; see `ItemKeys.duplicates`. */
function isNamed(item: ScanItem, keys: ItemKeys): boolean {
  return !keys.duplicates.has(itemKey(item, keys));
}

export function getSelection(): ReadonlySet<string> {
  return selection;
}

export function useSelection(): ReadonlySet<string> {
  return useSyncExternalStore(subscribeSelection, getSelection, getSelection);
}

/** The paths of the selected agent worktrees; every Item inside one goes with it. */
export function getSelectedWorktrees(): readonly string[] {
  return selectedWorktrees;
}

export function useSelectedWorktrees(): readonly string[] {
  return useSyncExternalStore(subscribeSelection, getSelectedWorktrees, getSelectedWorktrees);
}

/**
 * How many Items the last Scan or cached load took from the user's remembered choices
 * rather than from the pre-selection; 0 when none differed.
 */
export function getKeptFromLastPlan(): number {
  return keptFromLastPlan;
}

export function useKeptFromLastPlan(): number {
  return useSyncExternalStore(subscribeSelection, getKeptFromLastPlan, getKeptFromLastPlan);
}

/** The Items the last Run removed, until a Scan of their Volume completes; null when none. */
export function getRemovedInLastRun(): RemovedInLastRun | null {
  return removedInLastRun;
}

export function useRemovedInLastRun(): RemovedInLastRun | null {
  return useSyncExternalStore(subscribeSelection, getRemovedInLastRun, getRemovedInLastRun);
}

export function getProtectedPaths(): readonly string[] {
  return protectedPaths;
}

export function useProtectedPaths(): readonly string[] {
  return useSyncExternalStore(subscribeSelection, getProtectedPaths, getProtectedPaths);
}

/**
 * Counts the protected lists applied. A fetch reads it before it starts and drops its
 * answer if it has moved by the time the answer lands.
 */
export function protectedPathsGeneration(): number {
  return protectedGeneration;
}

/**
 * Replaces the protected paths and drops every selected Item, and every queued move, one of
 * them covers.
 */
export function setProtectedPaths(paths: readonly string[]): void {
  protectedGeneration += 1;
  const listChanged =
    paths.length !== protectedPaths.length || paths.some((path, i) => path !== protectedPaths[i]);
  protectedPaths = paths;
  keepMovesWhere((path) => protectingEntry(path, paths) === null);
  const next = new Set(
    [...selection].filter((key) => protectingEntry(pathOfKey(key), paths) === null),
  );
  if (next.size !== selection.size) publish(next);
  else if (listChanged) publish(selection);
}

/**
 * Fetches the protected paths from the settings. On failure, or when a newer list was
 * applied while the fetch was in flight, keeps the current list.
 */
export async function refreshProtectedPaths(): Promise<void> {
  const started = protectedGeneration;
  try {
    const settings = await getSettings();
    if (protectedGeneration === started) setProtectedPaths(settings.protectedPaths);
  } catch (reason: unknown) {
    console.error('[leteo] could not load the protected paths:', reason);
  }
}

/**
 * Replaces the selection with the emerald Items that are not protected, unavailable or
 * removed in last Run, and that a key names alone, and that are either remembered as
 * chosen or, with no remembered choice, preselected. A remembered opt-out keeps a
 * preselected Item out. Amber Items are never selected, whatever was chosen before, and
 * the remembered choice of an Item that is no longer emerald is dropped. Every remembered
 * Item of `report` is marked seen as of its `scannedAt`. Every queued move is cancelled and
 * none is queued: moves are never pre-queued. Callers wait for `rememberedChoicesReady`.
 */
export function seedSelection(report: ScanReport): void {
  keepMovesWhere(() => false);
  const keys = itemKeysOf(report);
  const next = new Set<string>();
  let kept = 0;
  let changed = false;
  for (const result of report.categories) {
    for (const item of result.items) {
      const qualified = qualifiedKey(item);
      const memory = remembered.get(qualified);
      if (memory !== undefined && !isEmerald(item)) {
        remembered.delete(qualified);
        changed = true;
      } else if (memory !== undefined && memory.seenAt < report.scannedAt) {
        remembered.set(qualified, { ...memory, seenAt: report.scannedAt });
        changed = true;
      }
      if (!(isEmerald(item) && isSelectable(item) && isNamed(item, keys))) continue;
      const choice = memory?.chosen;
      if (choice !== undefined && choice !== item.preselected) kept += 1;
      if (choice ?? item.preselected) next.add(itemKey(item, keys));
    }
  }
  keptFromLastPlan = kept;
  worktreeKeys.clear();
  if (changed) choicesChanged();
  publish(next);
}

/**
 * Applies a re-computed `preselected` to the selection, touching only the Items whose flag
 * flipped from `before` to `after` (matched by result id and key): one flipped on is added
 * under the same filters as `seedSelection`, so never amber, protected, unavailable or
 * unnamed; one flipped off is removed. Every other Item keeps the user's choice, and so does
 * a flipped Item with a remembered choice. A fresh Scan or a cached load uses
 * `seedSelection` instead.
 */
export function reseedSelectionDelta(before: ScanReport, after: ScanReport): void {
  const was = new Map<string, boolean>();
  const beforeKeys = itemKeysOf(before);
  for (const result of before.categories) {
    for (const item of result.items) {
      was.set(`${result.id}\0${itemKey(item, beforeKeys)}`, item.preselected);
    }
  }
  const keys = itemKeysOf(after);
  const next = new Set(selection);
  for (const result of after.categories) {
    for (const item of result.items) {
      const key = itemKey(item, keys);
      const prior = was.get(`${result.id}\0${key}`);
      if (prior === undefined || prior === item.preselected) continue;
      if (isEmerald(item) && remembered.has(qualifiedKey(item))) continue;
      if (!item.preselected) next.delete(key);
      else if (
        isEmerald(item) &&
        isSelectable(item) &&
        isNamed(item, keys) &&
        !isCovered(item.path, selectedWorktrees)
      ) {
        next.add(key);
      }
    }
  }
  if (next.size !== selection.size || [...next].some((key) => !selection.has(key))) {
    publish(next);
  }
}

/**
 * Drops every selected key that no Item of `report` has, or whose Item is now protected,
 * unavailable or no longer named alone, and every queued move whose path no Item has or
 * whose Item is now protected or unavailable; nothing is added. Publishes only when a key
 * was dropped.
 */
export function keepSelectionWithin(report: ScanReport): void {
  const keys = itemKeysOf(report);
  const presentKeys = new Set<string>();
  const unselectableKeys = new Set<string>();
  const presentPaths = new Set<string>();
  const unselectablePaths = new Set<string>();
  for (const result of report.categories) {
    for (const item of result.items) {
      const key = itemKey(item, keys);
      presentKeys.add(key);
      presentPaths.add(item.path);
      if (!isSelectable(item) || !isNamed(item, keys)) unselectableKeys.add(key);
      if (!isSelectable(item)) unselectablePaths.add(item.path);
    }
  }
  keepMovesWhere((path) => presentPaths.has(path) && !unselectablePaths.has(path));
  const next = new Set(
    [...selection].filter((key) => presentKeys.has(key) && !unselectableKeys.has(key)),
  );
  if (next.size !== selection.size) publish(next);
}

/**
 * Selects (on) or clears (off) every emerald Item of `result`; amber Items are untouched,
 * and protected, unavailable or unnamed ones are cleared but never selected. `keys` are
 * the report's (see ./itemKey). Selecting an Item cancels its queued move.
 */
export function setCategorySelected(
  result: CategoryResult,
  on: boolean,
  keys: ItemKeys = NO_KEYS,
): void {
  setItemsSelected(result.items, on, keys);
}

/**
 * Selects (on) or clears (off) the emerald Items among `items`, which may span several
 * results; amber Items are untouched, and protected, unavailable or unnamed ones are
 * cleared but never selected. `keys` are the report's (see ./itemKey). Selecting an Item
 * cancels its queued move. Each emerald Item selected or cleared is remembered for the
 * next seed. An Item inside a selected worktree is left as it is: it goes with the worktree,
 * which only an explicit tick replaces.
 */
export function setItemsSelected(
  items: readonly ScanItem[],
  on: boolean,
  keys: ItemKeys = NO_KEYS,
): void {
  const next = new Set(selection);
  const selected: string[] = [];
  for (const item of items) {
    if (!isEmerald(item)) continue;
    const key = itemKey(item, keys);
    if (!on) {
      clear(next, item, key);
      remember(item, false);
    } else if (
      isSelectable(item) &&
      isNamed(item, keys) &&
      !isCovered(item.path, selectedWorktrees)
    ) {
      next.add(key);
      selected.push(item.path);
      remember(item, true);
    }
  }
  dropMoves(selected);
  publish(next);
}

/**
 * The per-Item opt-in later screens use; the only way an amber Item is selected. Opting a
 * protected, unavailable or unnamed Item in leaves the selection as it is; clearing one
 * still removes it. `keys` are the report's (see ./itemKey). Opting an Item in cancels its
 * queued move. The choice is remembered for the next seed only for an emerald Item: an
 * amber opt-in is never carried into a new Scan. Opting an agent worktree in clears every
 * Item and queued move inside it, and opting an Item in clears the worktree it is inside.
 */
export function setItemSelected(item: ScanItem, on: boolean, keys: ItemKeys = NO_KEYS): void {
  if (on && !(isSelectable(item) && isNamed(item, keys))) return;
  const key = itemKey(item, keys);
  const next = new Set(selection);
  if (on) {
    dropCovering(next, item.path);
    if (item.agentWorktree) {
      for (const other of next) if (isWithin(pathOfKey(other), item.path)) next.delete(other);
      keepMovesWhere((path) => !isWithin(path, item.path));
      worktreeKeys.set(key, item.path);
    }
    next.add(key);
    dropMoves([item.path]);
  } else clear(next, item, key);
  if (isEmerald(item)) remember(item, on);
  publish(next);
}

/** Removes from `next` every selected worktree that `path` is, or is inside. */
function dropCovering(next: Set<string>, path: string): void {
  for (const [key, root] of worktreeKeys) if (isWithin(path, root)) next.delete(key);
}

/**
 * Unticks the removal of every Item at `path`, and of a worktree it is inside, as queueing a
 * move does; publishes only if one was ticked.
 */
export function deselectPath(path: string): void {
  const next = new Set([...selection].filter((key) => pathOfKey(key) !== path));
  dropCovering(next, path);
  if (next.size !== selection.size) publish(next);
}

/**
 * Closes a Run: deselects every Item of `report` whose selection key is in `keys`, the
 * Items whose Steps ended `done`, and marks them removed in last Run until a Scan of the
 * report's Volume completes. Marks from an earlier Run on the same Volume are kept; marks
 * on another Volume are replaced. Remembered choices are left as they are. Every Item inside
 * a removed worktree went with it, so it is marked too.
 */
export function markRemovedInLastRun(report: ScanReport, keys: readonly string[]): void {
  const volume = report.volume.uuid;
  const reportKeys = itemKeysOf(report);
  const wanted = new Set(keys);
  const marked = new Set(removedInLastRun?.volume === volume ? removedInLastRun.keys : []);
  const next = new Set(selection);
  const worktrees = report.categories
    .flatMap((result) => result.items)
    .filter((item) => item.agentWorktree && wanted.has(itemKey(item, reportKeys)))
    .map((item) => item.path);
  for (const result of report.categories) {
    for (const item of result.items) {
      const key = itemKey(item, reportKeys);
      if (!wanted.has(key) && !isCovered(item.path, worktrees)) continue;
      marked.add(qualifiedKey(item));
      clear(next, item, key);
    }
  }
  removedInLastRun = { volume, keys: marked };
  publish(next);
}

/** Drops the removed-in-last-Run marks once a Scan of `volume`, their Volume, completes. */
export function clearRemovedInLastRun(volume: string): void {
  if (removedInLastRun?.volume !== volume) return;
  removedInLastRun = null;
  notify();
}

/**
 * Unticks every key of `keys`, as leaving Steps out at review does; publishes only if one
 * was ticked. Nothing is ever ticked here. Leaving an emerald Item of `report` out is the
 * user's explicit opt-out, so it is remembered for the next seed as a toggle would be.
 */
export function deselectKeys(keys: Iterable<string>, report: ScanReport | null = null): void {
  const drop = new Set(keys);
  if (report) {
    const reportKeys = itemKeysOf(report);
    for (const result of report.categories) {
      for (const item of result.items) {
        if (isEmerald(item) && drop.has(itemKey(item, reportKeys))) remember(item, false);
      }
    }
  }
  const next = new Set([...selection].filter((key) => !drop.has(key)));
  if (next.size !== selection.size) publish(next);
}

/**
 * Test helper: empties the store, the protected paths, remembered choices and removal
 * marks included, and forgets that the choices were loaded, without writing anything. It
 * bumps the generations rather than zeroing them, so a fetch or load still in flight from
 * before is dropped.
 */
export function resetSelection(): void {
  protectedGeneration += 1;
  protectedPaths = [];
  choicesGeneration += 1;
  cancelSave();
  remembered = new Map();
  choicesLoad = null;
  choicesLoaded = false;
  choicesWritable = true;
  choicesDirty = false;
  choiceWrites = Promise.resolve();
  keptFromLastPlan = 0;
  removedInLastRun = null;
  worktreeKeys.clear();
  publish(new Set());
}
