import { daysSince, SECS_PER_DAY } from '../lib/format';
import type { ScanItem } from '../lib/scan';
import { protectingEntry } from '../lib/settings';
import { type ItemKeys, itemKey, NO_KEYS } from './itemKey';
import { bytesOnce, isCovered } from './worktrees';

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
  /** Its selection key (see ./itemKey). */
  key: string;
  selected: boolean;
  /** Whether it goes with a selected agent worktree it is inside; it is then not selected. */
  covered: boolean;
  /** Why it cannot be selected, other than protection; `null` when it can. */
  unavailableReason: string | null;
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
  /** The project an Item is grouped under; `null` puts it under the fallback group. */
  groupKeyOf: (item: ScanItem) => string | null;
  /** The label of the fallback group for `groupKeyOf → null`; No project by default. */
  ungroupedLabel?: string;
  /** Why an Item cannot be selected; `null` when it can. Always `null` by default. */
  unavailableReasonFor?: (item: ScanItem) => string | null;
  /** The report's item keys (see ./itemKey `itemKeysOf`); every key a path by default. */
  keys?: ItemKeys;
  /** The paths of the selected agent worktrees; none by default. */
  selectedWorktrees?: readonly string[];
  /** The queued moves, `itemPath → targetDir` (see ./moves `useMoves`); none by default. */
  moves?: ReadonlyMap<string, string>;
}

/** One Will run line: the Scan's own command or a Move's, and whether it is a gated Step. */
export interface WillRunLine {
  command: string;
  /** Whether the Item is removed by a privileged operation, through polkit. */
  gated: boolean;
}

export interface TableData {
  /** Never empty groups; none at all when no row is listed. */
  groups: TableGroup[];
  /** The rows the search lets through, in sort order. */
  listed: TableRow[];
  /** How many listed Items are not emerald. */
  ambersListed: number;
  /**
   * The command of every selected Item, the search notwithstanding, in sort order; an Item
   * with a queued move shows that Move's four command lines instead.
   */
  willRun: WillRunLine[];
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

/**
 * Why an Item cannot be selected when another Item of the report has its path, detector
 * and label all three, so no key names it alone.
 */
export const AMBIGUOUS_PATH_REASON =
  'Another Item at this path is of the same kind, so Leteo cannot select this one alone.';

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

function isDigit(text: string, at: number): boolean {
  const code = text.charCodeAt(at);
  return code >= 48 && code <= 57;
}

function digitsEnd(text: string, from: number): number {
  let end = from;
  while (end < text.length && isDigit(text, end)) end += 1;
  return end;
}

// Two runs of digits by their value: leading zeros dropped, then length, then digit by digit.
function byValue(a: string, b: string): number {
  const x = a.replace(/^0+/, '');
  const y = b.replace(/^0+/, '');
  if (x.length !== y.length) return x.length - y.length;
  return x < y ? -1 : x > y ? 1 : 0;
}

/*
 * Runs of digits by their value and everything else by code unit, so snapper:root/2 comes
 * before snapper:root/10; never by locale. Paths equal so far fall back to a plain compare,
 * which tells 02 from 2.
 */
function byPath(a: string, b: string): number {
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (isDigit(a, i) && isDigit(b, j)) {
      const iEnd = digitsEnd(a, i);
      const jEnd = digitsEnd(b, j);
      const order = byValue(a.slice(i, iEnd), b.slice(j, jEnd));
      if (order !== 0) return order;
      i = iEnd;
      j = jEnd;
    } else {
      const order = a.charCodeAt(i) - b.charCodeAt(j);
      if (order !== 0) return order;
      i += 1;
      j += 1;
    }
  }
  const rest = a.length - i - (b.length - j);
  if (rest !== 0) return rest;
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
  ungroupedLabel: string,
): TableGroup[] {
  if (rows.length === 0) return [];
  const total = (members: readonly TableRow[]) => bytesOnce(members.map((row) => row.item));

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
      label: ungroupedLabel,
      totalBytes: total(noProject),
      rows: noProject,
    });
  }
  return groups;
}

// The leading arguments of a Move Step's four argvs, as plan.rs pins them (D264).
const MOVE_COPY = [
  'cp',
  '--no-dereference',
  '--no-target-directory',
  '--no-clobber',
  '--sparse=auto',
  '--preserve=timestamps',
  '--',
];
const MOVE_SYNC = ['sync', '--data', '--'];
const MOVE_VERIFY = ['cmp', '--silent', '--'];
const MOVE_REMOVE = ['rm', '--'];

const BARE_ARG = /^[A-Za-z0-9@%_+=:,./-]+$/;

// Mirrors leteo-core's `is_unsafe_display_char`: a control character (Cc), or an invisible
// or bidi formatting character.
function isUnsafeDisplayChar(code: number): boolean {
  return (
    code <= 0x1f ||
    (code >= 0x7f && code <= 0x9f) ||
    code === 0x061c ||
    (code >= 0x200b && code <= 0x200f) ||
    (code >= 0x202a && code <= 0x202e) ||
    (code >= 0x2066 && code <= 0x2069) ||
    code === 0xfeff
  );
}

const C_ESCAPES: Readonly<Record<string, string>> = {
  '\\': '\\\\',
  "'": "\\'",
  '\n': '\\n',
  '\r': '\\r',
  '\t': '\\t',
};

// Mirrors leteo-core's `ansi_c_quote`.
function ansiCQuote(arg: string): string {
  let out = "$'";
  for (const c of arg) {
    const code = c.codePointAt(0) ?? 0;
    const named = C_ESCAPES[c];
    if (named !== undefined) out += named;
    else if (code <= 0x1f || code === 0x7f) out += `\\x${code.toString(16).padStart(2, '0')}`;
    else if (isUnsafeDisplayChar(code)) out += `\\u${code.toString(16).padStart(4, '0')}`;
    else out += c;
  }
  return `${out}'`;
}

// Mirrors leteo-core's `quote`, so a Move's lines read exactly as its Step's display will.
function quoteArg(arg: string): string {
  if ([...arg].some((c) => isUnsafeDisplayChar(c.codePointAt(0) ?? 0))) return ansiCQuote(arg);
  return BARE_ARG.test(arg) ? arg : `'${arg.split("'").join("'\\''")}'`;
}

/**
 * The four command lines of the Move of `source` into `targetDir`, exactly as leteo-core's
 * Move Step displays them (D264): `cp`, `sync`, `cmp`, then `rm`. The destination is
 * `targetDir` joined with the source's file name, as `Path::join` makes it.
 */
export function moveCommandLines(source: string, targetDir: string): string[] {
  const name = source.replace(/\/+$/, '').split('/').pop() ?? '';
  const destination = targetDir.endsWith('/') ? `${targetDir}${name}` : `${targetDir}/${name}`;
  return [
    [...MOVE_COPY, source, destination],
    [...MOVE_SYNC, destination],
    [...MOVE_VERIFY, source, destination],
    [...MOVE_REMOVE, source],
  ].map((argv) => argv.map(quoteArg).join(' '));
}

/**
 * Derives a Category table's rows, groups and Will run lines from its Items. Commands are
 * the Scan's own, shown verbatim; nothing here rebuilds one from an Item's clean method.
 * A queued move's lines are the one exception: no Scan command exists for them, so they
 * are built as the Plan builds its Move Step.
 */
export function deriveTable(input: TableInput): TableData {
  const { items, selection, protectedPaths, nowSecs, sort, group, query, groupKeyOf } = input;
  const keys = input.keys ?? NO_KEYS;
  const moves = input.moves ?? new Map<string, string>();
  const worktrees = input.selectedWorktrees ?? [];
  const allBytes = bytesOnce(items);

  const rows: TableRow[] = items.map((item) => {
    const at = usedAt(item);
    const key = itemKey(item, keys);
    return {
      item,
      share: allBytes === 0 ? 0 : item.sizeBytes / allBytes,
      ageDays: at === null ? null : daysSince(at, nowSecs),
      protected: item.protected || protectingEntry(item.path, protectedPaths) !== null,
      key,
      selected: selection.has(key),
      covered: !selection.has(key) && isCovered(item.path, worktrees),
      unavailableReason: keys.duplicates.has(key)
        ? AMBIGUOUS_PATH_REASON
        : (input.unavailableReasonFor?.(item) ?? null),
    };
  });
  rows.sort(compareRows(sort));

  const needle = query.trim().toLowerCase();
  // A grouped Item sits at its parent folder, so its label and its command, which lists every
  // folder it removes, are searched too.
  const listed =
    needle === ''
      ? rows
      : rows.filter(({ item }) =>
          [item.path, item.label, item.command].some((text) => text.toLowerCase().includes(needle)),
        );

  return {
    groups: groupRows(listed, group, groupKeyOf, input.ungroupedLabel ?? NO_PROJECT_LABEL),
    listed,
    ambersListed: listed.filter((row) => row.item.safety !== 'regenerates').length,
    willRun: rows.flatMap((row): WillRunLine[] => {
      const targetDir = moves.get(row.item.path);
      // A move runs as the user, never gated (D262), and replaces the Item's own command.
      if (targetDir !== undefined) {
        return moveCommandLines(row.item.path, targetDir).map((command) => ({
          command,
          gated: false,
        }));
      }
      if (!row.selected) return [];
      return [{ command: row.item.command, gated: row.item.clean.kind === 'privileged' }];
    }),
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
