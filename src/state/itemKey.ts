import type { ScanItem } from '../lib/scan';

// An Item's selection key: what the selection holds and what a Plan request sends for it.
//
// It is the Item's path, unless another Item of the report has the same path, such as the
// Docker and Podman Items, which all sit at the engine's data root. Then it is qualified:
// `path\0detector\0label`. NUL never occurs in a Unix path, so the two forms never collide,
// and leteo-core's `ScanResult::ids_of` resolves both (D284). Keeping the plain path for
// every other Item leaves moves, retries and pins, which are keyed by path, unchanged.

/** The separator of a qualified key; mirrors leteo-core's `ScanResult::ids_of`. */
const SEPARATOR = '\0';

/** What a report's keys depend on: its shared paths, and the keys still held twice. */
export interface ItemKeys {
  /** Paths more than one Item of the report has; their Items get qualified keys. */
  readonly shared: ReadonlySet<string>;
  /**
   * Keys more than one Item has even when qualified: same path, detector and label. Such an
   * Item names no single Item, so it cannot be selected.
   */
  readonly duplicates: ReadonlySet<string>;
}

/** The keys of a report with no shared path: every Item's key is its path. */
export const NO_KEYS: ItemKeys = { shared: new Set(), duplicates: new Set() };

type Keyed = Pick<ScanItem, 'path' | 'detector' | 'label'>;

interface ItemsByCategory {
  readonly categories: readonly { readonly items: readonly Keyed[] }[];
}

/** The key of `item` within the report `keys` came from. */
export function itemKey(item: Keyed, keys: ItemKeys): string {
  return keys.shared.has(item.path) ? qualifiedKey(item) : item.path;
}

/**
 * The qualified key of `item`, `path\0detector\0label`, whatever report it is in. Unlike
 * `itemKey` it does not change when another Item comes to share the path, so it names the
 * same Item across Scans: what remembered choices and the "removed in last Run" marks are
 * keyed by. Never sent in a Plan request; `itemKey` is.
 */
export function qualifiedKey(item: Keyed): string {
  return [item.path, item.detector, item.label].join(SEPARATOR);
}

/** The path a key names: the key itself, or a qualified key's first part. */
export function pathOfKey(key: string): string {
  const end = key.indexOf(SEPARATOR);
  return end === -1 ? key : key.slice(0, end);
}

/**
 * The shared paths and duplicate keys across every Category of `report`. Selection is
 * report-wide, as leteo-core's `ScanResult::ids_of` is, so a path another Category also
 * has is shared here too.
 */
export function itemKeysOf(report: ItemsByCategory): ItemKeys {
  const items = report.categories.flatMap((result) => result.items);
  const shared = repeated(items.map((item) => item.path));
  if (shared.size === 0) return NO_KEYS;
  const keys = { shared, duplicates: new Set<string>() };
  return { shared, duplicates: repeated(items.map((item) => itemKey(item, keys))) };
}

/** The values that occur more than once in `values`. */
function repeated(values: readonly string[]): ReadonlySet<string> {
  const seen = new Set<string>();
  const twice = new Set<string>();
  for (const value of values) {
    if (seen.has(value)) twice.add(value);
    else seen.add(value);
  }
  return twice;
}
