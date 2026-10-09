import { daysSince, SECS_PER_DAY } from '../lib/format';
import type { ScanItem } from '../lib/scan';
import { protectingEntry } from '../lib/settings';

export type SortKey = 'size' | 'path' | 'age';
export type GroupKey = 'none' | 'project' | 'age';
export type AgeBucket = 'under-week' | 'weeks' | 'months' | 'over-months' | 'unknown';

export interface TableRow {
  item: ScanItem;
  /** Its size over the size of every Item on the screen, search or not; 0..1. */
  share: number;
  /** Whole days since it was last put to use; `null` when that is unknown. */
  ageDays: number | null;
  /** Whether the Scan marked it or one of the current protected paths covers it. */
  protected: boolean;
  selected: boolean;
}

export interface TableGroup {
  key: string;
  label: string;
  totalBytes: number;
  rows: TableRow[];
}

export interface TableInput {
  items: readonly ScanItem[];
  selection: ReadonlySet<string>;
  protectedPaths: readonly string[];
  nowSecs: number;
  sort: SortKey;
  group: GroupKey;
  /** A path substring, matched case-insensitively; blank lists every Item. */
  query: string;
  /** The project an Item is grouped under; `null` puts it under No project. */
  groupKeyOf: (item: ScanItem) => string | null;
}

export interface TableData {
  /** Never empty groups; none at all when no row is listed. */
  groups: TableGroup[];
  /** The rows the search lets through, in sort order. */
  listed: TableRow[];
  /** How many listed Items are not emerald. */
  ambersListed: number;
  /** The command of every selected Item, the search notwithstanding, in sort order. */
  willRun: string[];
}

const WEEK_DAYS = 7;
const MONTH_DAYS = 30;
const QUARTER_DAYS = 90;

const AGE_BUCKETS: readonly { key: AgeBucket; label: string }[] = [
  { key: 'under-week', label: 'Under a week' },
  { key: 'weeks', label: '1–4 weeks' },
  { key: 'months', label: '1–3 months' },
  { key: 'over-months', label: 'Over 3 months' },
  { key: 'unknown', label: 'Unknown age' },
];

const NO_PROJECT_KEY = 'no-project';
const NO_PROJECT_LABEL = 'No project';

/** The age bucket an Item of `ageDays` falls in when grouping by age. */
export function ageBucket(ageDays: number | null): AgeBucket {
  if (ageDays === null) return 'unknown';
  if (ageDays < WEEK_DAYS) return 'under-week';
  if (ageDays < MONTH_DAYS) return 'weeks';
  if (ageDays < QUARTER_DAYS) return 'months';
  return 'over-months';
}

/** The project an Item is grouped under: its Owner's group, else its repository root. */
export function projectKeyOf(item: ScanItem): string | null {
  return item.owner?.group ?? item.project?.repoRoot ?? null;
}

/** When the Item was last put to use, in Unix seconds; `null` when unknown. */
function usedAt(item: ScanItem): number | null {
  return item.staleness.kind === 'unknown' ? null : item.staleness.at;
}

function byPath(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function compareRows(sort: SortKey): (a: TableRow, b: TableRow) => number {
  return (a, b) => {
    let order = 0;
    if (sort === 'size') {
      order = b.item.sizeBytes - a.item.sizeBytes;
    } else if (sort === 'age') {
      const at = usedAt(a.item);
      const bt = usedAt(b.item);
      if (at === null || bt === null) order = (at === null ? 1 : 0) - (bt === null ? 1 : 0);
      else order = at - bt;
    }
    return order !== 0 ? order : byPath(a.item.path, b.item.path);
  };
}

function groupRows(
  rows: readonly TableRow[],
  group: GroupKey,
  groupKeyOf: (item: ScanItem) => string | null,
): TableGroup[] {
  if (rows.length === 0) return [];
  const total = (members: readonly TableRow[]) =>
    members.reduce((sum, row) => sum + row.item.sizeBytes, 0);

  if (group === 'none') {
    return [{ key: 'all', label: 'All Items', totalBytes: total(rows), rows: [...rows] }];
  }

  if (group === 'age') {
    return AGE_BUCKETS.flatMap(({ key, label }) => {
      const members = rows.filter((row) => ageBucket(row.ageDays) === key);
      return members.length === 0
        ? []
        : [{ key, label, totalBytes: total(members), rows: members }];
    });
  }

  const byProject = new Map<string, TableRow[]>();
  const noProject: TableRow[] = [];
  for (const row of rows) {
    const key = groupKeyOf(row.item);
    if (key === null) {
      noProject.push(row);
      continue;
    }
    const members = byProject.get(key);
    if (members) members.push(row);
    else byProject.set(key, [row]);
  }
  const groups = [...byProject].map(([key, members]) => ({
    key,
    label: key,
    totalBytes: total(members),
    rows: members,
  }));
  groups.sort((a, b) => b.totalBytes - a.totalBytes || byPath(a.key, b.key));
  if (noProject.length > 0) {
    groups.push({
      key: NO_PROJECT_KEY,
      label: NO_PROJECT_LABEL,
      totalBytes: total(noProject),
      rows: noProject,
    });
  }
  return groups;
}

/**
 * Derives a Category table's rows, groups and Will run lines from its Items. Commands are
 * the Scan's own, shown verbatim; nothing here rebuilds one from an Item's clean method.
 */
export function deriveTable(input: TableInput): TableData {
  const { items, selection, protectedPaths, nowSecs, sort, group, query, groupKeyOf } = input;
  const allBytes = items.reduce((sum, item) => sum + item.sizeBytes, 0);

  const rows: TableRow[] = items.map((item) => {
    const at = usedAt(item);
    return {
      item,
      share: allBytes === 0 ? 0 : item.sizeBytes / allBytes,
      ageDays: at === null ? null : daysSince(at, nowSecs),
      protected: item.protected || protectingEntry(item.path, protectedPaths) !== null,
      selected: selection.has(item.path),
    };
  });
  rows.sort(compareRows(sort));

  const needle = query.trim().toLowerCase();
  const listed =
    needle === '' ? rows : rows.filter((row) => row.item.path.toLowerCase().includes(needle));

  return {
    groups: groupRows(listed, group, groupKeyOf),
    listed,
    ambersListed: listed.filter((row) => row.item.safety !== 'regenerates').length,
    willRun: rows.filter((row) => row.selected).map((row) => row.item.command),
  };
}

/**
 * Whether `item` lies in a stale linked worktree as of `nowSecs`, mirroring leteo-core's
 * `stale_worktree`: a missing gitdir is always stale; otherwise the later of its last commit
 * and its own staleness time must be strictly more than `staleAfterDays` old. It only labels
 * the Item; it never selects one.
 */
export function isStaleWorktree(item: ScanItem, nowSecs: number, staleAfterDays: number): boolean {
  const activity = item.owner?.worktree;
  if (!activity) return false;
  if (activity.gitdirMissing) return true;
  const known = [activity.lastCommitAt, usedAt(item)].filter((at): at is number => at !== null);
  if (known.length === 0) return false;
  const last = Math.max(...known);
  return Math.max(0, nowSecs - last) > staleAfterDays * SECS_PER_DAY;
}
