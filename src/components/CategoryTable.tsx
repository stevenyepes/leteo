import {
  type KeyboardEvent,
  type ReactNode,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { copyText } from '../lib/clipboard';
import { formatBytes, formatDaysAgo } from '../lib/format';
import type { RecurrenceTip, ScanItem } from '../lib/scan';
import { deriveTable, type GroupKey, type SortKey, type TableRow } from '../state/categoryTable';
import { type ItemKeys, itemKey, NO_KEYS } from '../state/itemKey';
import { itemCountLabel, READ_ONLY_HINT } from '../state/review';
import {
  setItemSelected,
  setItemsSelected,
  useSelectedWorktrees,
  useSelection,
} from '../state/selection';
import { ReviewPlanButton } from './Header';
import { CheckIcon, LockIcon } from './icons';
import { WorktreeDetails } from './WorktreeDetails';

export type BadgeTone = 'emerald' | 'amber' | 'violet' | 'cyan' | 'ruby' | 'slate';

/** The one badge a row shows: what kind of Item it is, in the instance's words. */
export interface CategoryBadge {
  label: string;
  tone: BadgeTone;
}

/** A secondary flag whose `hint` says what it does and does not mean. */
export interface HintedFlag {
  label: string;
  /** Shown on hover and keyboard focus, and read out with the label. */
  hint: string;
}

/** A column an instance adds after the path: its heading, and each row's cell. */
export interface TableColumn {
  heading: string;
  /** Machine values go in a `mono` element, as the path and size do. */
  cell: (item: ScanItem) => ReactNode;
}

/**
 * Whether Items' ages are shown: the age line, and the Age sort and grouping; on by default.
 * The age line's verb is needed only while they are.
 */
export type AgeProps =
  | {
      showAge?: true;
      /** The verb of the age text: `built` gives "built 3 days ago". */
      ageVerb: string;
    }
  | { showAge: false; ageVerb?: undefined };

type CategoryTableProps = AgeProps & {
  /** The table's accessible name. */
  label: string;
  items: readonly ScanItem[];
  badgeFor: (item: ScanItem) => CategoryBadge;
  /** The badge column's heading. */
  badgeHeading: string;
  /**
   * A secondary flag beside the age, or `null` for none. A plain one is amber; a hinted one
   * is slate, as it states a fact and says nothing about safety, and is its own tab stop.
   */
  flagFor?: (item: ScanItem) => string | HintedFlag | null;
  /** The project an Item is grouped under; keep it stable, as the derivation memoises on it. */
  groupKeyOf: (item: ScanItem) => string | null;
  /** The Group by option that groups on `groupKeyOf`; Project by default. */
  groupLabel?: string;
  /** The heading of the group for Items `groupKeyOf` maps to `null`; No project by default. */
  ungroupedLabel?: string;
  nowSecs: number;
  protectedPaths: readonly string[];
  /** Why an Item cannot be selected yet, or `null` when it can; keep it stable, as the derivation memoises on it. The Scan's `unavailable` comes first. */
  unavailableReasonFor?: (item: ScanItem) => string | null;
  /**
   * Whether an unavailable Item's command is one for the user to run themselves. It is then
   * shown whole, with Copy; Leteo never runs it.
   */
  runYourself?: (item: ScanItem) => boolean;
  /** The report's selection keys (see ../state/itemKey); every key a path by default. */
  itemKeys?: ItemKeys;
  /** Review plan: opens the review sheet; leave it out while the sheet cannot open. */
  onReviewPlan?: () => void;
  /** Why Review plan cannot open; the shared Nothing-selected reason by default. */
  reviewPlanDisabledReason?: string;
  /** Whether the review sheet is open. */
  reviewPlanExpanded?: boolean;
  /**
   * The whole Plan on this Volume, every Category and queued move included, shown beside
   * this screen's subtotal; not shown when left out.
   */
  planTotals?: { itemCount: number; bytes: number } | null;
  /** Whether the Size and Share columns and the size sort are shown; on by default. */
  showSize?: boolean;
  /** The size column's heading, and its sort option's label; Size by default. */
  sizeHeading?: string;
  /** Columns shown after the path, in order; none by default. */
  columns?: readonly TableColumn[];
  /**
   * A control at the end of a row, or `null` for none on that row. It is its own tab stop,
   * outside the toggles' roving tabindex. No action column without it.
   */
  rowActionFor?: (item: ScanItem) => ReactNode | null;
  /** Shown in the side panel after Selected, where the canvas puts the Move panel. */
  aside?: ReactNode;
};

function sortOptions(
  showSize: boolean,
  sizeHeading: string,
  showAge: boolean,
): readonly { key: SortKey; label: string }[] {
  return [
    ...(showSize ? [{ key: 'size' as const, label: sizeHeading }] : []),
    { key: 'path', label: 'Path' },
    ...(showAge ? [{ key: 'age' as const, label: 'Age' }] : []),
  ];
}

function groupOptions(
  groupLabel: string,
  showAge: boolean,
): readonly { key: GroupKey; label: string }[] {
  return [
    { key: 'none', label: 'None' },
    { key: 'project', label: groupLabel },
    ...(showAge ? [{ key: 'age' as const, label: 'Age' }] : []),
  ];
}

const PROTECTED_REASON = 'This path is protected, so it cannot be selected.';

/** The line on an Item that a selected agent worktree already takes with it. */
const COVERED_NOTE = 'Goes with its worktree, which is selected.';

const NO_COLUMNS: readonly TableColumn[] = [];

function isSelectable(row: TableRow): boolean {
  return !row.protected && row.unavailableReason === null;
}

// A row that cannot be selected may still be cleared while it is selected.
function isToggleable(row: TableRow): boolean {
  return isSelectable(row) || row.selected;
}

/*
 * A row's identity, unique even when two Items share a path: the detector, label and path,
 * with an occurrence count for the rest. Taken in the Items' own order, so it holds across
 * sorting, grouping and search.
 */
function rowIds(items: readonly ScanItem[]): ReadonlyMap<ScanItem, string> {
  const seen = new Map<string, number>();
  const ids = new Map<ScanItem, string>();
  for (const item of items) {
    const base = `${item.detector}\u0000${item.label}\u0000${item.path}`;
    const n = (seen.get(base) ?? 0) + 1;
    seen.set(base, n);
    ids.set(item, `${base}#${n}`);
  }
  return ids;
}

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? '' : 's'}`;
}

function PressedGroup<K extends string>({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: readonly { key: K; label: string }[];
  value: K;
  onChange: (key: K) => void;
}) {
  return (
    <fieldset className="category-table__control">
      <legend className="label">{label}</legend>
      <div className="pressed-group">
        {options.map((option) => (
          <button
            key={option.key}
            type="button"
            className="pressed-group__option"
            aria-pressed={option.key === value}
            onClick={() => onChange(option.key)}
          >
            {option.label}
          </button>
        ))}
      </div>
    </fieldset>
  );
}

function ShareBar({ share, selected }: { share: number; selected: boolean }) {
  const fillRef = useRef<HTMLSpanElement>(null);

  useLayoutEffect(() => {
    fillRef.current?.style.setProperty('--share', String(share));
  }, [share]);

  return (
    <span className="category-table__share" aria-hidden="true">
      <span
        ref={fillRef}
        className={`category-table__share-fill${selected ? ' category-table__share-fill--selected' : ''}`}
      />
    </span>
  );
}

type CopyStatus = 'idle' | 'copied' | 'unavailable';

const COPY_STATUS_TEXT: Record<CopyStatus, string> = {
  idle: '',
  copied: 'Copied',
  unavailable: 'Copying is unavailable here — select the snippet and copy it by hand.',
};

/*
 * A line for the user to use outside Leteo, with Copy. It stays selectable, since the
 * clipboard may be unavailable in the app.
 */
function CopySnippet({ text, copyLabel }: { text: string; copyLabel?: string }) {
  const [status, setStatus] = useState<CopyStatus>('idle');

  async function copy() {
    setStatus((await copyText(text)) ? 'copied' : 'unavailable');
  }

  return (
    <>
      <code className="category-view__snippet mono">{text}</code>
      <div className="category-view__tip-actions">
        <button
          type="button"
          className="button category-view__copy"
          aria-label={copyLabel}
          onClick={copy}
        >
          Copy
        </button>
        <span
          role="status"
          className={`category-view__copy-status category-view__copy-status--${status}`}
        >
          {COPY_STATUS_TEXT[status]}
        </span>
      </div>
    </>
  );
}

/*
 * One way to keep the space from growing back, with its snippet to copy. Copy only:
 * Leteo never edits shell config (D21).
 */
function TipCard({ tip }: { tip: RecurrenceTip }) {
  return (
    <div className="category-view__tip">
      <p className="category-view__tip-text">{tip.text}</p>
      <CopySnippet text={tip.snippet} />
    </div>
  );
}

/*
 * A flag with a hint. A button, so the keyboard reaches it; the hint is a rendered element
 * its description names, shown on hover and focus, never only a title tooltip.
 */
function FlagWithHint({ flag }: { flag: HintedFlag }) {
  const hintId = useId();
  return (
    <span className="action-tooltip category-table__hinted-flag">
      <button type="button" className="category-table__flag-button" aria-describedby={hintId}>
        {flag.label}
      </button>
      <span id={hintId} className="action-tooltip__reason">
        {flag.hint}
      </span>
    </span>
  );
}

/*
 * The template every Category screen is an instance of: its Items, sorted, grouped and
 * searched, each with a toggle into the shared selection. Instances supply the badge,
 * the flag, the age verb and the project grouping; nothing here names a Category.
 * Hidden sizes or ages take their column, sort, grouping and totals with them.
 *
 * Beside it, the selection of this screen: its count and size, and the Will run lines,
 * which are the Scan's commands verbatim. Nothing here runs or deletes anything.
 *
 * Roving tabindex across the row toggles, as the rail does: one tab stop, which follows
 * focus. Arrows and Home/End move it; Enter and Space toggle. Protected and unavailable
 * toggles are disabled, so they are skipped, unless already selected: then they only clear.
 */
export function CategoryTable({
  label,
  items,
  badgeFor,
  badgeHeading,
  flagFor,
  showAge,
  ageVerb,
  groupKeyOf,
  groupLabel = 'Project',
  ungroupedLabel = 'No project',
  nowSecs,
  protectedPaths,
  unavailableReasonFor,
  runYourself,
  itemKeys = NO_KEYS,
  onReviewPlan,
  reviewPlanDisabledReason,
  reviewPlanExpanded,
  planTotals,
  showSize = true,
  sizeHeading = 'Size',
  columns = NO_COLUMNS,
  rowActionFor,
  aside,
}: CategoryTableProps) {
  const selection = useSelection();
  const selectedWorktrees = useSelectedWorktrees();
  const agesShown = showAge !== false;
  // The age line, or none while ages are hidden; the narrowing gives it its verb.
  const ageText =
    showAge === false
      ? null
      : (item: ScanItem, days: number) =>
          // A worktree's age is its last commit's, whatever the screen's verb.
          formatDaysAgo(item.agentWorktree ? 'last commit' : ageVerb, days);
  const [chosenSort, setSort] = useState<SortKey>(showSize ? 'size' : 'path');
  // A hidden size or age is never the sort, even when it is hidden after being chosen.
  const sort =
    (!showSize && chosenSort === 'size') || (!agesShown && chosenSort === 'age')
      ? 'path'
      : chosenSort;
  const sortByOptions = useMemo(
    () => sortOptions(showSize, sizeHeading, agesShown),
    [showSize, sizeHeading, agesShown],
  );
  const tableRef = useRef<HTMLElement>(null);
  const [chosenGroup, setGroup] = useState<GroupKey>('none');
  const group = !agesShown && chosenGroup === 'age' ? 'none' : chosenGroup;
  const [query, setQuery] = useState('');
  const [tabStop, setTabStop] = useState<string | null>(null);
  const toggles = useRef(new Map<string, HTMLButtonElement>());
  const idPrefix = useId();
  const groupByOptions = useMemo(
    () => groupOptions(groupLabel, agesShown),
    [groupLabel, agesShown],
  );

  // The grid needs the number of extra columns; set from a ref, as the CSP allows no inline style.
  useLayoutEffect(() => {
    tableRef.current?.style.setProperty('--category-table-extra-count', String(columns.length));
  }, [columns.length]);
  // The Scan's own reason first, then the instance's; stable while the instance's is.
  const reasonFor = useMemo(
    () => (item: ScanItem) => item.unavailable ?? unavailableReasonFor?.(item) ?? null,
    [unavailableReasonFor],
  );

  const data = useMemo(
    () =>
      deriveTable({
        items,
        selection,
        protectedPaths,
        nowSecs,
        sort,
        group,
        query,
        groupKeyOf,
        ungroupedLabel,
        unavailableReasonFor: reasonFor,
        keys: itemKeys,
        selectedWorktrees,
      }),
    [
      items,
      selection,
      protectedPaths,
      nowSecs,
      sort,
      group,
      query,
      groupKeyOf,
      ungroupedLabel,
      reasonFor,
      itemKeys,
      selectedWorktrees,
    ],
  );
  const ids = useMemo(() => rowIds(items), [items]);
  const idOf = (row: TableRow) => ids.get(row.item) ?? row.item.path;

  // The rows in the order they are shown, groups included; only the selectable take focus,
  // and the selected ones that are not, so that they can be cleared.
  const focusable = data.groups.flatMap((g) => g.rows).filter(isToggleable);
  const activeStop = focusable.some((row) => idOf(row) === tabStop)
    ? tabStop
    : focusable[0]
      ? idOf(focusable[0])
      : null;

  function focusAt(index: number) {
    const count = focusable.length;
    const row = focusable[(index + count) % count];
    if (row) toggles.current.get(idOf(row))?.focus();
  }

  // A row that cannot be selected is never ticked; if it already is, it is cleared.
  function toggle(row: TableRow) {
    if (isToggleable(row)) setItemSelected(row.item, !row.selected, itemKeys);
  }

  function handleKeyDown(event: KeyboardEvent<HTMLButtonElement>, row: TableRow) {
    const index = focusable.indexOf(row);
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        focusAt(index + 1);
        break;
      case 'ArrowUp':
        event.preventDefault();
        focusAt(index - 1);
        break;
      case 'Home':
        event.preventDefault();
        focusAt(0);
        break;
      case 'End':
        event.preventDefault();
        focusAt(focusable.length - 1);
        break;
      case 'Enter':
      case ' ':
        event.preventDefault();
        toggle(row);
        break;
    }
  }

  // Ids come from positions, not paths: a path may hold a space, which splits an id list.
  function renderRow(row: TableRow, groupIndex: number, rowIndex: number) {
    const { item } = row;
    const badge = badgeFor(item);
    const flag = flagFor?.(item) ?? null;
    const reasonId = `${idPrefix}-reason-${groupIndex}-${rowIndex}`;
    const decision = item.safety !== 'regenerates';
    const gated = item.clean.kind === 'privileged';
    const id = idOf(row);
    // The protected reason comes first: protecting a path is the user's own choice.
    const reason = row.protected ? PROTECTED_REASON : row.unavailableReason;
    const action = rowActionFor?.(item) ?? null;
    // Not on a row the user protected: they asked for that path to be kept.
    const userRuns = !row.protected && item.unavailable !== null && runYourself?.(item) === true;
    return (
      <li
        key={id}
        className={`category-table__row${decision ? ' category-table__row--decision' : ''}`}
      >
        <button
          ref={(button) => {
            if (button) toggles.current.set(id, button);
            else toggles.current.delete(id);
          }}
          type="button"
          className="category-table__toggle"
          aria-label={`${row.selected ? 'Exclude' : 'Include'} ${row.key === item.path ? item.path : `${item.label} at ${item.path}`}`}
          aria-pressed={row.selected}
          disabled={!isToggleable(row)}
          aria-describedby={reason !== null ? reasonId : undefined}
          tabIndex={id === activeStop ? 0 : -1}
          onClick={() => toggle(row)}
          onFocus={() => setTabStop(id)}
          onKeyDown={(event) => handleKeyDown(event, row)}
        >
          {row.protected ? <LockIcon /> : row.selected ? <CheckIcon /> : null}
        </button>
        <div className="category-table__item">
          <span className="category-table__path mono">{item.path}</span>
          {userRuns ? null : <code className="category-table__command mono">{item.command}</code>}
          {item.note !== null ? <span className="category-table__note">{item.note}</span> : null}
          {item.agentWorktree ? <WorktreeDetails worktree={item.agentWorktree} brief /> : null}
          {row.covered ? <span className="category-table__note">{COVERED_NOTE}</span> : null}
          {item.readOnlyDirs ? (
            <span className="category-table__note">{READ_ONLY_HINT}</span>
          ) : null}
          {reason !== null ? (
            <span id={reasonId} className="category-table__reason">
              {reason}
            </span>
          ) : null}
          {(ageText && row.ageDays !== null) || flag ? (
            <span className="category-table__meta">
              {ageText && row.ageDays !== null ? <span>{ageText(item, row.ageDays)}</span> : null}
              {typeof flag === 'string' && flag ? (
                <span className="category-table__flag">{flag}</span>
              ) : null}
              {flag && typeof flag !== 'string' ? <FlagWithHint flag={flag} /> : null}
            </span>
          ) : null}
        </div>
        {columns.map((column) => (
          <span key={column.heading} className="category-table__cell">
            {column.cell(item)}
          </span>
        ))}
        <span className={`category-table__badge category-table__badge--${badge.tone}`}>
          {gated ? (
            <>
              <LockIcon className="category-table__badge-lock" />
              <span className="visually-hidden">Gated </span>
            </>
          ) : null}
          {badge.label}
        </span>
        {showSize ? (
          <>
            <ShareBar share={row.share} selected={row.selected} />
            <span className="category-table__size mono">
              {item.sizeComplete ? '' : '≥ '}
              {formatBytes(item.sizeBytes)}
            </span>
          </>
        ) : null}
        {/* Last in the row, so a row without one leaves only its own cell empty. */}
        {action !== null ? <span className="category-table__action">{action}</span> : null}
        {userRuns ? (
          <div className="category-table__run-yourself">
            <CopySnippet
              text={item.command}
              copyLabel={`Copy the command to run yourself for ${item.path}`}
            />
          </div>
        ) : null}
      </li>
    );
  }

  const noMatch = data.listed.length === 0 && query.trim() !== '';

  // Select all ticks the listed, selectable emerald Items only; amber ones are opted into
  // one by one, and protected or unavailable ones not at all. Clearing also clears the
  // listed emerald rows that are selected but cannot be selected. Rows that go with a
  // selected worktree are left out: only a tick of their own replaces it.
  const listedEmerald = data.listed.filter(
    (row) => row.item.safety === 'regenerates' && isSelectable(row) && !row.covered,
  );
  const allOn = listedEmerald.length > 0 && listedEmerald.every((row) => row.selected);
  const selectAllRows = allOn
    ? data.listed.filter((row) => row.item.safety === 'regenerates' && isToggleable(row))
    : listedEmerald;
  const noteId = `${idPrefix}-amber-note`;

  // The tips the Scan attached, once per snippet; which Items carry one is core's rule.
  const tips = useMemo(() => {
    const bySnippet = new Map<string, RecurrenceTip>();
    for (const item of items) {
      const tip = item.recurrenceTip;
      if (tip && !bySnippet.has(tip.snippet)) bySnippet.set(tip.snippet, tip);
    }
    return [...bySnippet.values()];
  }, [items]);

  // Two Items may share a command; the occurrence count keeps their keys apart.
  const seen = new Map<string, number>();
  const willRunKeyed = data.willRun.map((line) => {
    const n = (seen.get(line.command) ?? 0) + 1;
    seen.set(line.command, n);
    return { key: `${line.command}#${n}`, line };
  });

  const selectedItems = items.filter((item) => selection.has(itemKey(item, itemKeys)));
  const selectedBytes = selectedItems.reduce((sum, item) => sum + item.sizeBytes, 0);

  return (
    <div className="category-view">
      <section
        ref={tableRef}
        className={`category-table glass-panel${showSize ? '' : ' category-table--no-size'}${
          columns.length > 0 ? ' category-table--extra' : ''
        }${rowActionFor ? ' category-table--action' : ''}`}
        aria-label={label}
      >
        <div className="category-table__toolbar">
          <PressedGroup label="Sort by" options={sortByOptions} value={sort} onChange={setSort} />
          <PressedGroup
            label="Group by"
            options={groupByOptions}
            value={group}
            onChange={setGroup}
          />
          <input
            type="search"
            className="category-table__search"
            placeholder="Search paths and names"
            aria-label="Search paths and names"
            spellCheck={false}
            autoComplete="off"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>
        <div className="category-table__select-bar">
          <button
            type="button"
            className="category-table__select-all"
            aria-pressed={allOn}
            disabled={listedEmerald.length === 0}
            aria-describedby={data.ambersListed > 0 ? noteId : undefined}
            onClick={() =>
              setItemsSelected(
                selectAllRows.map((row) => row.item),
                !allOn,
                itemKeys,
              )
            }
          >
            <span className="category-table__select-box" aria-hidden="true">
              {allOn ? <CheckIcon /> : null}
            </span>
            Select all
          </button>
          {data.ambersListed > 0 ? (
            <span id={noteId} className="category-table__amber-note">
              {plural(data.ambersListed, 'amber Item')} left out — tick them one by one
            </span>
          ) : null}
        </div>
        <div className="category-table__head" aria-hidden="true">
          <span />
          <span>Path</span>
          {columns.map((column) => (
            <span key={column.heading}>{column.heading}</span>
          ))}
          <span>{badgeHeading}</span>
          {showSize ? (
            <>
              <span>Share of total</span>
              <span className="category-table__size">{sizeHeading}</span>
            </>
          ) : null}
          {rowActionFor ? <span /> : null}
        </div>
        {noMatch ? (
          <p className="category-table__no-match">
            No Items match <span className="mono">{query.trim()}</span>.
          </p>
        ) : null}
        {data.groups.map((g, groupIndex) => {
          const rows = g.rows.map((row, rowIndex) => renderRow(row, groupIndex, rowIndex));
          if (group === 'none') {
            return (
              <ul key={g.key} className="category-table__rows">
                {rows}
              </ul>
            );
          }
          const headingId = `${idPrefix}-group-${groupIndex}`;
          return (
            <div key={g.key} className="category-table__group">
              <div className="category-table__group-head">
                <h2 id={headingId} className="category-table__group-label">
                  {g.label}
                </h2>
                {showSize ? (
                  <span className="category-table__group-size mono">
                    {formatBytes(g.totalBytes)}
                  </span>
                ) : null}
              </div>
              <ul className="category-table__rows" aria-labelledby={headingId}>
                {rows}
              </ul>
            </div>
          );
        })}
      </section>
      <aside className="category-view__side">
        <section className="category-view__selected glass-panel" aria-label="Selected">
          <p className="label">Selected</p>
          <p className="category-view__figure">
            {showSize ? (
              <span className="category-view__bytes mono">{formatBytes(selectedBytes)}</span>
            ) : null}
            <span className="category-view__count">
              {selectedItems.length} of {plural(items.length, 'Item')}
              {/* No byte total stands for sizes nobody measured. */}
              {showSize ? '' : ' selected, size unknown'}
            </span>
          </p>
          {planTotals ? (
            <p className="category-view__plan-total">
              <span className="label">Plan total</span>
              <span className="mono">
                {itemCountLabel(planTotals.itemCount)} · {formatBytes(planTotals.bytes)}
              </span>
            </p>
          ) : null}
          <ReviewPlanButton
            onReviewPlan={onReviewPlan}
            disabledReason={reviewPlanDisabledReason}
            expanded={reviewPlanExpanded}
          />
        </section>
        {aside}
        {tips.length > 0 ? (
          <section className="category-view__tips" aria-label="Stop this from coming back">
            <p className="category-view__tips-head">Stop this from coming back</p>
            {tips.map((tip) => (
              <TipCard key={tip.snippet} tip={tip} />
            ))}
          </section>
        ) : null}
        <section className="category-view__will-run" aria-label="Will run">
          <p className="category-view__will-run-head label">Will run</p>
          {data.willRun.length === 0 ? (
            <p className="category-view__nothing">Nothing selected</p>
          ) : (
            <ul className="category-view__commands">
              {willRunKeyed.map(({ key, line }) => (
                <li key={key} className="category-view__command">
                  {line.gated ? (
                    <>
                      <LockIcon className="category-view__lock" />
                      <span className="visually-hidden">Gated </span>
                    </>
                  ) : (
                    <span className="category-view__prompt" aria-hidden="true">
                      $
                    </span>
                  )}
                  <code className="mono">{line.command}</code>
                </li>
              ))}
            </ul>
          )}
        </section>
      </aside>
    </div>
  );
}
