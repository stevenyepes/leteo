import { formatBytes } from '../lib/format';
import type { Category, CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { protectingEntry } from '../lib/settings';
import type { Volume } from '../lib/volumes';
import { type ItemKeys, itemKey, itemKeysOf, qualifiedKey } from './itemKey';
import { bytesOnce, isCovered, isWithin } from './worktrees';

export interface OverviewCard {
  id: string;
  category: Category;
  label: string;
  result: CategoryResult;
  tone: 'safe' | 'decision';
  /**
   * The selection keys of the emerald Items the card's toggle selects; protected ones, ones
   * removed in last Run, ones no key names alone (see ./itemKey), and ones that go with a
   * selected worktree, are never among them.
   */
  emeraldKeys: readonly string[];
  pressed: 'true' | 'false' | 'mixed';
  sizeBytes: number;
  size: string;
  command: string;
  moreCommands: number;
  /** Any Item's clean is a privileged op, so its Step is a Gate through polkit. */
  gated: boolean;
  /** How many of the card's Items, of either colour, are protected. */
  protectedCount: number;
  detail: string;
}

export interface Capacity {
  keptBytes: number;
  reclaimBytes: number;
  freeBytes: number;
  keptShare: number;
  reclaimShare: number;
  freeShare: number;
  /**
   * Why the reclaim segment is a most, not a promise: snapshots may hold some of it, or the
   * Volume compresses. Null when nothing is to be reclaimed or nothing makes it uncertain.
   */
  reclaimCaveat: string | null;
  /**
   * How to read `reclaimBytes`: `up to` when a caveat makes it a most, `≥` when a size in
   * it is a lower bound, null when it is the scanned sizes as they are. With both a caveat
   * and a lower bound it is neither, so null, and the notes say why.
   */
  reclaimQualifier: 'up to' | '≥' | null;
}

export interface OverviewStat {
  label: string;
  value: string;
  /** Read before the value, smaller: `up to` when the value is a most (see Capacity). */
  qualifier?: string;
  hint: string;
}

/**
 * One line under the Capacity bar that says how to read its figures. Amber when a figure
 * may be wrong (snapshots, sizes not known); cyan for a hint (compression, a Move that
 * stays on this Volume).
 */
export interface CapacityNote {
  id: 'snapshots-hold' | 'compressed' | 'unsized-snapshots' | 'same-volume-moves';
  tone: 'decision' | 'hint';
  text: string;
}

/** What the Overview needs beyond the selection to count a Plan's Moves. */
export interface PlanMoves {
  /** The queued moves, `itemPath → targetDir`, as ./moves holds them. */
  moves: ReadonlyMap<string, string>;
  /**
   * Every detected Volume, to tell which one a Move's folder is on. Without them only the
   * scanned Volume's mounts are known, so a folder under one of them counts as staying.
   */
  volumes: readonly Volume[];
}

export interface OverviewData {
  cards: OverviewCard[];
  /** The report's selection keys (see ./itemKey). */
  keys: ItemKeys;
  errors: { id: string; label: string; error: string }[];
  /** The scanned size of the selected Items and of the Moves to another Volume. */
  selectedBytes: number;
  capacity: Capacity;
  notes: CapacityNote[];
  stats: {
    freeNow: OverviewStat;
    selectedToReclaim: OverviewStat;
    freeAfterPlan: OverviewStat;
    needsYourCall: OverviewStat;
  };
  deniedHeading: string;
}

function itemCount(count: number): string {
  return `${count} ${count === 1 ? 'item' : 'items'}`;
}

function plural(count: number, one: string, many: string): string {
  return count === 1 ? one : many;
}

/**
 * Whether btrfs mount `options` compress what is written, read as core's
 * `reconciliation::compresses` reads them (D219): the last `compress` or `compress-force`
 * option decides, bare or with a value, and a value starting `no` turns it off. The raw
 * options cross IPC with the Volume; the Scan carries no flag for it.
 */
export function compresses(options: readonly string[]): boolean {
  let on = false;
  for (const option of options) {
    const at = option.indexOf('=');
    const key = at === -1 ? option : option.slice(0, at);
    if (key === 'compress' || key === 'compress-force') {
      on = at === -1 || !option.slice(at + 1).startsWith('no');
    }
  }
  return on;
}

function holds(target: string, dir: string): boolean {
  return target === '/' || dir === target || dir.startsWith(`${target}/`);
}

/**
 * Which Volume a Move's folder `targetDir` is on, by the deepest mount target that holds
 * it among `scanned`'s mounts and every one of `volumes`. A tie goes to `scanned`, and a
 * folder no known mount holds is not on `scanned`. Display only: the path is not
 * resolved, and the Run's preflight refuses a Move within one filesystem (D271).
 */
export function moveLeavesVolume(
  targetDir: string,
  scanned: Volume,
  volumes: readonly Volume[],
): boolean {
  let best: { length: number; uuid: string } | null = null;
  for (const volume of [scanned, ...volumes]) {
    for (const mount of volume.mounts) {
      if (!holds(mount.target, targetDir)) continue;
      if (best === null || mount.target.length > best.length) {
        best = { length: mount.target.length, uuid: volume.uuid };
      }
    }
  }
  return best === null || best.uuid !== scanned.uuid;
}

/** What `worktree` holds beyond the Items listed inside it, which are counted on their own. */
function ownBytes(worktree: ScanItem, items: readonly ScanItem[]): number {
  const inside = items.filter((i) => i !== worktree && isWithin(i.path, worktree.path));
  return Math.max(0, worktree.sizeBytes - bytesOnce(inside));
}

function percent(bytes: number, sizeBytes: number): number {
  return sizeBytes === 0 ? 0 : Math.round((bytes / sizeBytes) * 100);
}

/**
 * The quiet note shown when the last seed took `kept` Items from the user's remembered
 * choices rather than the pre-selection; null when it took none.
 */
export function keptNote(kept: number): string | null {
  if (kept <= 0) return null;
  return `Kept ${kept} ${kept === 1 ? 'choice' : 'choices'} from your last Plan`;
}

/**
 * Derives every Overview display value from one completed Scan and its Item selection. An
 * Item is protected when the Scan marked it or one of the current `protectedPaths` covers it.
 * An Item no key names alone is never toggled from a card, as on the Category screens. An
 * Item whose qualified key (./itemKey) is in `removed`, the last Run's removals on this
 * report's Volume, is gone already: it is neither counted as selected nor as the user's call.
 *
 * A queued Move counts toward Selected to reclaim and Free after plan when its folder is on
 * another Volume, never when it stays on this one. On btrfs, Free after plan is shown as a
 * most when snapper is configured or a mount compresses; a selected size that is a lower
 * bound makes it a least, and a selected snapshot of unknown size is named in the notes.
 */
export function deriveOverview(
  report: ScanReport,
  selection: ReadonlySet<string>,
  protectedPaths: readonly string[] = [],
  removed: ReadonlySet<string> = new Set(),
  planMoves: PlanMoves = { moves: new Map(), volumes: [] },
): OverviewData {
  const cards: OverviewCard[] = [];
  const errors: OverviewData['errors'] = [];
  let selectedBytes = 0;
  // A selected Item or Move whose size is a lower bound, snapshots of unknown size aside.
  let lowerBound = false;
  let unsizedSnapshots = 0;
  let amberBytes = 0;
  let amberCount = 0;
  let selectedCategories = 0;
  const keys = itemKeysOf(report);
  const allItems = report.categories.flatMap((result) => result.items);
  const selectedWorktrees = allItems
    .filter((item) => item.agentWorktree && selection.has(itemKey(item, keys)))
    .map((item) => item.path);

  for (const result of report.categories) {
    const first = result.items[0];
    if (!first) {
      if (result.error !== null) {
        errors.push({ id: result.id, label: result.label, error: result.error });
      }
      continue;
    }

    const emeraldKeys: string[] = [];
    const commands = new Set<string>();
    let emeraldInCard = false;
    let amberInCard = 0;
    let protectedCount = 0;
    let incomplete = false;
    let gated = false;
    let categorySelected = false;

    for (const item of result.items) {
      const key = itemKey(item, keys);
      commands.add(item.command);
      if (removed.size > 0 && removed.has(qualifiedKey(item))) {
        // Removal does not change what an Item is: a card of removed emerald Items stays safe.
        if (item.safety === 'regenerates') emeraldInCard = true;
        continue;
      }
      const isProtected = item.protected || protectingEntry(item.path, protectedPaths) !== null;
      if (isProtected) protectedCount += 1;
      if (item.safety === 'regenerates') {
        emeraldInCard = true;
        const covered = isCovered(item.path, selectedWorktrees);
        if (!isProtected && !covered && !keys.duplicates.has(key)) emeraldKeys.push(key);
      } else if (!isProtected && item.unavailable === null) {
        // Not the user's call when protected or unavailable: nothing they decide here removes it.
        amberInCard += 1;
        amberCount += 1;
        amberBytes += item.agentWorktree ? ownBytes(item, allItems) : item.sizeBytes;
      }
      if (selection.has(key)) {
        selectedBytes += item.sizeBytes;
        categorySelected = true;
        if (!item.sizeComplete) {
          if (item.snapshot) unsizedSnapshots += 1;
          else lowerBound = true;
        }
      }
      if (!item.sizeComplete) incomplete = true;
      if (item.clean.kind === 'privileged') gated = true;
    }

    if (categorySelected) selectedCategories += 1;
    // Protection does not change what an Item is: an all-protected emerald card stays safe.
    const tone = emeraldInCard ? 'safe' : 'decision';
    const selectedEmeraldCount = emeraldKeys.filter((key) => selection.has(key)).length;
    const pressed =
      selectedEmeraldCount === 0
        ? 'false'
        : selectedEmeraldCount === emeraldKeys.length
          ? 'true'
          : 'mixed';
    const size = formatBytes(result.totalBytes);

    cards.push({
      id: result.id,
      category: result.category,
      label: result.label,
      result,
      tone,
      emeraldKeys,
      pressed,
      sizeBytes: result.totalBytes,
      size: incomplete ? `≥ ${size}` : size,
      command: first.command,
      moreCommands: commands.size - 1,
      gated,
      protectedCount,
      detail: `${itemCount(result.items.length)}${tone === 'safe' && amberInCard > 0 ? ` · ${amberInCard} need your call` : ''}`,
    });
  }

  const volume = report.volume;

  // A Move frees its Item on this Volume only when its folder is on another one; the Plan
  // tray counts every Move, so one that stays is named below. Sized by path, as the Plan is.
  let movedCount = 0;
  let stayingCount = 0;
  let stayingBytes = 0;
  if (planMoves.moves.size > 0) {
    const byPath = new Map<string, ScanItem>();
    for (const result of report.categories) {
      for (const item of result.items) if (!byPath.has(item.path)) byPath.set(item.path, item);
    }
    for (const [path, targetDir] of planMoves.moves) {
      const item = byPath.get(path);
      if (!item) continue;
      if (moveLeavesVolume(targetDir, volume, planMoves.volumes)) {
        movedCount += 1;
        selectedBytes += item.sizeBytes;
        if (!item.sizeComplete) lowerBound = true;
      } else {
        stayingCount += 1;
        stayingBytes += item.sizeBytes;
      }
    }
  }

  const reclaimBytes = Math.min(selectedBytes, volume.usedBytes);
  const keptBytes = volume.usedBytes - reclaimBytes;
  const freeBytes = volume.availBytes;
  const barTotal = volume.usedBytes + volume.availBytes;
  const btrfs = volume.fsType === 'btrfs';
  const snapshotsHold = btrfs && report.snapperConfigured && reclaimBytes > 0;
  const compressed =
    btrfs && reclaimBytes > 0 && volume.mounts.some((mount) => compresses(mount.options));
  const caveats = [
    snapshotsHold ? 'snapshots may hold some of it until they are deleted' : null,
    compressed ? 'compression may make it smaller' : null,
  ].filter((caveat) => caveat !== null);
  // Unknown sizes make the figure a least, snapshots and compression a most; with both it is
  // neither, and the notes say why rather than a sign.
  const atLeast = lowerBound || unsizedSnapshots > 0;
  const upTo = caveats.length > 0;
  const capacity: Capacity = {
    keptBytes,
    reclaimBytes,
    freeBytes,
    keptShare: barTotal === 0 ? 0 : keptBytes / barTotal,
    reclaimShare: barTotal === 0 ? 0 : reclaimBytes / barTotal,
    freeShare: barTotal === 0 ? 0 : freeBytes / barTotal,
    reclaimCaveat: caveats.length ? caveats.join('; ') : null,
    reclaimQualifier: upTo && !atLeast ? 'up to' : atLeast && !upTo ? '≥' : null,
  };
  const volumeSize = formatBytes(volume.sizeBytes);
  const freeAfterPlan = freeBytes + reclaimBytes;
  const selectedValue = formatBytes(selectedBytes);

  const notes: CapacityNote[] = [];
  if (snapshotsHold) {
    notes.push({
      id: 'snapshots-hold',
      tone: 'decision',
      text:
        capacity.reclaimQualifier === 'up to'
          ? `Up to ${formatBytes(reclaimBytes)} comes back: snapshots may hold some of it until they are deleted.`
          : 'Snapshots may hold some of the space this Plan frees until they are deleted.',
    });
  }
  if (compressed) {
    notes.push({
      id: 'compressed',
      tone: 'hint',
      text: 'This btrfs Volume compresses what it writes, so the space freed may be smaller than the sizes shown.',
    });
  }
  if (unsizedSnapshots > 0) {
    notes.push({
      id: 'unsized-snapshots',
      tone: 'decision',
      text: `${unsizedSnapshots} selected ${plural(unsizedSnapshots, 'snapshot has', 'snapshots have')} no known size, so ${plural(unsizedSnapshots, 'it counts', 'they count')} as 0 B here; deleting ${plural(unsizedSnapshots, 'it', 'them')} may free more.`,
    });
  }
  if (stayingCount > 0) {
    notes.push({
      id: 'same-volume-moves',
      tone: 'hint',
      text: `${stayingCount} queued ${plural(stayingCount, 'move stays', 'moves stay')} on this Volume, so ${formatBytes(stayingBytes)} frees nothing here; the Plan tray still counts ${plural(stayingCount, 'it', 'them')}.`,
    });
  }

  return {
    cards,
    keys,
    errors,
    selectedBytes,
    capacity,
    notes,
    stats: {
      freeNow: {
        label: 'Free now',
        value: formatBytes(freeBytes),
        hint: `${percent(freeBytes, volume.sizeBytes)}% of ${volumeSize}`,
      },
      selectedToReclaim: {
        label: 'Selected to reclaim',
        value: atLeast ? `≥ ${selectedValue}` : selectedValue,
        hint: `${selectedCategories} of ${cards.length} categories${movedCount ? ` · ${movedCount} ${plural(movedCount, 'move', 'moves')}` : ''}`,
      },
      freeAfterPlan: {
        label: 'Free after plan',
        value:
          capacity.reclaimQualifier === '≥'
            ? `≥ ${formatBytes(freeAfterPlan)}`
            : formatBytes(freeAfterPlan),
        ...(capacity.reclaimQualifier === 'up to' ? { qualifier: 'up to' } : {}),
        hint: `${percent(freeAfterPlan, volume.sizeBytes)}% of ${volumeSize}`,
      },
      needsYourCall: {
        label: 'Needs your call',
        value: formatBytes(amberBytes),
        hint: itemCount(amberCount),
      },
    },
    deniedHeading: `${report.denied.length} ${report.denied.length === 1 ? 'path' : 'paths'} couldn't be read`,
  };
}
