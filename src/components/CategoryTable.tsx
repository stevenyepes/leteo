import { type KeyboardEvent, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { copyText } from '../lib/clipboard';
import { formatBytes, formatDaysAgo } from '../lib/format';
import type { RecurrenceTip, ScanItem } from '../lib/scan';
import { deriveTable, type GroupKey, type SortKey, type TableRow } from '../state/categoryTable';
import { setItemSelected, setItemsSelected, useSelection } from '../state/selection';
import { CheckIcon, LockIcon } from './icons';

export type BadgeTone = 'emerald' | 'amber' | 'violet' | 'cyan' | 'ruby' | 'slate';

/** The one badge a row shows: what kind of Item it is, in the instance's words. */
export interface CategoryBadge {
  label: string;
  tone: BadgeTone;
}

interface CategoryTableProps {
  /** The table's accessible name. */
  label: string;
  items: readonly ScanItem[];
  badgeFor: (item: ScanItem) => CategoryBadge;
  /** The badge column's heading. */
  badgeHeading: string;
  /** A secondary flag beside the age, or `null` for none. */
  flagFor?: (item: ScanItem) => string | null;
  /** The verb of the age text: `built` gives "built 3 days ago". */
  ageVerb: string;
  /** The project an Item is grouped under; keep it stable, as the derivation memoises on it. */
  groupKeyOf: (item: ScanItem) => string | null;
  nowSecs: number;
  protectedPaths: readonly string[];
  /** Update plan: the instance takes the user to where the Plan is reviewed. */
  onUpdatePlan: () => void;
}

const SORT_OPTIONS: readonly { key: SortKey; label: string }[] = [
  { key: 'size', label: 'Size' },
  { key: 'path', label: 'Path' },
  { key: 'age', label: 'Age' },
];

const GROUP_OPTIONS: readonly { key: GroupKey; label: string }[] = [
  { key: 'none', label: 'None' },
  { key: 'project', label: 'Project' },
  { key: 'age', label: 'Age' },
];

const PROTECTED_REASON = 'This path is protected, so it cannot be selected.';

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
 * One way to keep the space from growing back, with its snippet to copy. Copy only:
 * Leteo never edits shell config (D21). The snippet stays selectable, since the
 * clipboard may be unavailable in the app.
 */
function TipCard({ tip }: { tip: RecurrenceTip }) {
  const [status, setStatus] = useState<CopyStatus>('idle');

  async function copy() {
    setStatus((await copyText(tip.snippet)) ? 'copied' : 'unavailable');
  }

  return (
    <div className="category-view__tip">
      <p className="category-view__tip-text">{tip.text}</p>
      <code className="category-view__snippet mono">{tip.snippet}</code>
      <div className="category-view__tip-actions">
        <button type="button" className="button category-view__copy" onClick={copy}>
          Copy
        </button>
        <span
          role="status"
          className={`category-view__copy-status category-view__copy-status--${status}`}
        >
          {COPY_STATUS_TEXT[status]}
        </span>
      </div>
    </div>
  );
}

/*
 * The template every Category screen is an instance of: its Items, sorted, grouped and
 * searched, each with a toggle into the shared selection. Instances supply the badge,
 * the flag, the age verb and the project grouping; nothing here names a Category.
 *
 * Beside it, the selection of this screen: its count and size, and the Will run lines,
 * which are the Scan's commands verbatim. Nothing here runs or deletes anything.
 *
 * Roving tabindex across the row toggles, as the rail does: one tab stop, which follows
 * focus. Arrows and Home/End move it; Enter and Space toggle. Protected toggles are
 * disabled, so they are skipped.
 */
export function CategoryTable({
  label,
  items,
  badgeFor,
  badgeHeading,
  flagFor,
  ageVerb,
  groupKeyOf,
  nowSecs,
  protectedPaths,
  onUpdatePlan,
}: CategoryTableProps) {
  const selection = useSelection();
  const [sort, setSort] = useState<SortKey>('size');
  const [group, setGroup] = useState<GroupKey>('none');
  const [query, setQuery] = useState('');
  const [tabStop, setTabStop] = useState<string | null>(null);
  const toggles = useRef(new Map<string, HTMLButtonElement>());
  const idPrefix = useId();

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
      }),
    [items, selection, protectedPaths, nowSecs, sort, group, query, groupKeyOf],
  );

  // The rows in the order they are shown, groups included; only these take focus.
  const focusable = data.groups.flatMap((g) => g.rows).filter((row) => !row.protected);
  const activeStop = focusable.some((row) => row.item.path === tabStop)
    ? tabStop
    : (focusable[0]?.item.path ?? null);

  function focusAt(index: number) {
    const count = focusable.length;
    const row = focusable[(index + count) % count];
    if (row) toggles.current.get(row.item.path)?.focus();
  }

  function toggle(row: TableRow) {
    setItemSelected(row.item, !row.selected);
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
    return (
      <li
        key={item.path}
        className={`category-table__row${decision ? ' category-table__row--decision' : ''}`}
      >
        <button
          ref={(button) => {
            if (button) toggles.current.set(item.path, button);
            else toggles.current.delete(item.path);
          }}
          type="button"
          className="category-table__toggle"
          aria-label={`${row.selected ? 'Exclude' : 'Include'} ${item.path}`}
          aria-pressed={row.selected}
          disabled={row.protected}
          aria-describedby={row.protected ? reasonId : undefined}
          tabIndex={item.path === activeStop ? 0 : -1}
          onClick={() => toggle(row)}
          onFocus={() => setTabStop(item.path)}
          onKeyDown={(event) => handleKeyDown(event, row)}
        >
          {row.protected ? <LockIcon /> : row.selected ? <CheckIcon /> : null}
        </button>
        {row.protected ? (
          <span id={reasonId} className="visually-hidden">
            {PROTECTED_REASON}
          </span>
        ) : null}
        <div className="category-table__item">
          <span className="category-table__path mono">{item.path}</span>
          {row.ageDays !== null || flag ? (
            <span className="category-table__meta">
              {row.ageDays !== null ? <span>{formatDaysAgo(ageVerb, row.ageDays)}</span> : null}
              {flag ? <span className="category-table__flag">{flag}</span> : null}
            </span>
          ) : null}
        </div>
        <span className={`category-table__badge category-table__badge--${badge.tone}`}>
          {badge.label}
        </span>
        <ShareBar share={row.share} selected={row.selected} />
        <span className="category-table__size mono">
          {item.sizeComplete ? '' : '≥ '}
          {formatBytes(item.sizeBytes)}
        </span>
      </li>
    );
  }

  const noMatch = data.listed.length === 0 && query.trim() !== '';

  // Select all ticks the listed emerald Items only; amber ones are opted into one by one.
  const listedEmerald = data.listed.filter(
    (row) => row.item.safety === 'regenerates' && !row.protected,
  );
  const allOn = listedEmerald.length > 0 && listedEmerald.every((row) => row.selected);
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

  const selectedItems = items.filter((item) => selection.has(item.path));
  const selectedBytes = selectedItems.reduce((sum, item) => sum + item.sizeBytes, 0);

  return (
    <div className="category-view">
      <section className="category-table glass-panel" aria-label={label}>
        <div className="category-table__toolbar">
          <PressedGroup label="Sort by" options={SORT_OPTIONS} value={sort} onChange={setSort} />
          <PressedGroup
            label="Group by"
            options={GROUP_OPTIONS}
            value={group}
            onChange={setGroup}
          />
          <input
            type="search"
            className="category-table__search"
            placeholder="Search paths"
            aria-label="Search paths"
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
                data.listed.map((row) => row.item),
                !allOn,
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
          <span>{badgeHeading}</span>
          <span>Share of total</span>
          <span className="category-table__size">Size</span>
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
                <span className="category-table__group-size mono">{formatBytes(g.totalBytes)}</span>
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
            <span className="category-view__bytes mono">{formatBytes(selectedBytes)}</span>
            <span className="category-view__count">
              {selectedItems.length} of {plural(items.length, 'Item')}
            </span>
          </p>
          <button type="button" className="button button--primary" onClick={onUpdatePlan}>
            Update plan
          </button>
        </section>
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
              {data.willRun.map((command) => (
                <li key={command} className="category-view__command">
                  <span className="category-view__prompt" aria-hidden="true">
                    $
                  </span>
                  <code className="mono">{command}</code>
                </li>
              ))}
            </ul>
          )}
        </section>
      </aside>
    </div>
  );
}
