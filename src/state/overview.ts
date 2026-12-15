import { formatBytes } from '../lib/format';
import type { Category, CategoryResult, ScanReport } from '../lib/scan';
import { protectingEntry } from '../lib/settings';
import { type ItemKeys, itemKey, itemKeysOf, qualifiedKey } from './itemKey';

export interface OverviewCard {
  id: string;
  category: Category;
  label: string;
  result: CategoryResult;
  tone: 'safe' | 'decision';
  /**
   * The selection keys of the emerald Items the card's toggle selects; protected ones, ones
   * removed in last Run, and ones no key names alone (see ./itemKey), are never among them.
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
}

export interface OverviewStat {
  label: string;
  value: string;
  hint: string;
}

export interface OverviewData {
  cards: OverviewCard[];
  /** The report's selection keys (see ./itemKey). */
  keys: ItemKeys;
  errors: { id: string; label: string; error: string }[];
  selectedBytes: number;
  capacity: Capacity;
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
 */
export function deriveOverview(
  report: ScanReport,
  selection: ReadonlySet<string>,
  protectedPaths: readonly string[] = [],
  removed: ReadonlySet<string> = new Set(),
): OverviewData {
  const cards: OverviewCard[] = [];
  const errors: OverviewData['errors'] = [];
  let selectedBytes = 0;
  let amberBytes = 0;
  let amberCount = 0;
  let selectedCategories = 0;
  const keys = itemKeysOf(report);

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
        if (!isProtected && !keys.duplicates.has(key)) emeraldKeys.push(key);
      } else if (!isProtected) {
        // A protected amber Item is not the user's call: nothing they decide removes it.
        amberInCard += 1;
        amberCount += 1;
        amberBytes += item.sizeBytes;
      }
      if (selection.has(key)) {
        selectedBytes += item.sizeBytes;
        categorySelected = true;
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
  const reclaimBytes = Math.min(selectedBytes, volume.usedBytes);
  const keptBytes = volume.usedBytes - reclaimBytes;
  const freeBytes = volume.availBytes;
  const barTotal = volume.usedBytes + volume.availBytes;
  const capacity: Capacity = {
    keptBytes,
    reclaimBytes,
    freeBytes,
    keptShare: barTotal === 0 ? 0 : keptBytes / barTotal,
    reclaimShare: barTotal === 0 ? 0 : reclaimBytes / barTotal,
    freeShare: barTotal === 0 ? 0 : freeBytes / barTotal,
  };
  const volumeSize = formatBytes(volume.sizeBytes);
  const freeAfterPlan = freeBytes + reclaimBytes;

  return {
    cards,
    keys,
    errors,
    selectedBytes,
    capacity,
    stats: {
      freeNow: {
        label: 'Free now',
        value: formatBytes(freeBytes),
        hint: `${percent(freeBytes, volume.sizeBytes)}% of ${volumeSize}`,
      },
      selectedToReclaim: {
        label: 'Selected to reclaim',
        value: formatBytes(selectedBytes),
        hint: `${selectedCategories} of ${cards.length} categories`,
      },
      freeAfterPlan: {
        label: 'Free after plan',
        value: formatBytes(freeAfterPlan),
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
