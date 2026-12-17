import { fireEvent, render, screen, within } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { SECS_PER_DAY } from '../lib/format';
import type { ScanItem } from '../lib/scan';
import { AMBIGUOUS_PATH_REASON, projectKeyOf } from '../state/categoryTable';
import { type ItemKeys, itemKeysOf } from '../state/itemKey';
import { getSelection, resetSelection, setItemSelected } from '../state/selection';
import { type CategoryBadge, CategoryTable, type TableColumn } from './CategoryTable';

const NOW = 1_800_000_000;

function scanItem(path: string, sizeBytes: number, changes: Partial<ScanItem> = {}): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety: 'regenerates',
    clean: { kind: 'remove-tree', path },
    sizeBytes,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'test-detector',
    label: 'Output',
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: true,
    command: `rm -rf ${path}`,
    ...changes,
  };
}

function usedDaysAgo(days: number): ScanItem['staleness'] {
  return { kind: 'explicit', at: NOW - days * SECS_PER_DAY };
}

function ownedBy(group: string): Partial<ScanItem> {
  return { owner: { kind: 'repo', group, worktree: null } };
}

const ZETA = '/home/ana/code/zeta/out';
const MID = '/home/ana/Code/Mid/deps';
const ALPHA = '/home/ana/code/alpha/out';
const BETA = '/home/ana/code/beta/out';

// Default order (size): ZETA, MID, ALPHA, BETA.
const items: ScanItem[] = [
  scanItem(ALPHA, 100_000, { staleness: usedDaysAgo(100), ...ownedBy('/home/ana/code/alpha') }),
  scanItem(ZETA, 300_000, { staleness: usedDaysAgo(2), ...ownedBy('/home/ana/code/zeta') }),
  scanItem(BETA, 50_000, {
    safety: 'your-call',
    staleness: usedDaysAgo(10),
    ...ownedBy('/home/ana/code/alpha'),
  }),
  scanItem(MID, 200_000),
];

const badgeFor = (item: ScanItem): CategoryBadge => ({ label: item.label, tone: 'slate' });

function renderTable(
  list: readonly ScanItem[] = items,
  protectedPaths: readonly string[] = [],
  onReviewPlan: (() => void) | undefined = () => {},
  extra: {
    planTotals?: { itemCount: number; bytes: number } | null;
    reviewPlanDisabledReason?: string;
    groupLabel?: string;
    ungroupedLabel?: string;
    unavailableReasonFor?: (item: ScanItem) => string | null;
    itemKeys?: ItemKeys;
    showSize?: boolean;
    sizeHeading?: string;
    columns?: readonly TableColumn[];
    rowActionFor?: (item: ScanItem) => ReactNode | null;
    aside?: ReactNode;
  } = {},
) {
  return render(
    <CategoryTable
      label="Test Items"
      items={list}
      badgeFor={badgeFor}
      badgeHeading="Kind"
      ageVerb="used"
      groupKeyOf={projectKeyOf}
      nowSecs={NOW}
      protectedPaths={protectedPaths}
      onReviewPlan={onReviewPlan}
      {...extra}
    />,
  );
}

/** The report keys of `items` plus a twin of the Item at `path`, so no key names it alone. */
function twinned(path: string): ItemKeys {
  const twin = items.find((entry) => entry.path === path);
  if (!twin) throw new Error(`no item at ${path}`);
  return itemKeysOf({ categories: [{ items: [...items, twin] }] });
}

function toggles(scope: HTMLElement = screen.getByRole('region', { name: 'Test Items' })) {
  return within(scope).getAllByRole('button', { name: /^(Include|Exclude) / });
}

function rowPaths(scope?: HTMLElement): string[] {
  return toggles(scope).map((toggle) =>
    (toggle.getAttribute('aria-label') ?? '').replace(/^(Include|Exclude) /, ''),
  );
}

function toggleFor(path: string): HTMLElement {
  const toggle = toggles().find((t) => t.getAttribute('aria-label')?.endsWith(` ${path}`));
  if (!toggle) throw new Error(`no toggle for ${path}`);
  return toggle;
}

function willRun(): string[] {
  const region = screen.getByRole('region', { name: 'Will run' });
  return within(region)
    .queryAllByRole('listitem')
    .map((line) => line.querySelector('code')?.textContent ?? '');
}

function groupHeadings(): string[] {
  return screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent ?? '');
}

function press(group: string, option: string) {
  fireEvent.click(
    within(screen.getByRole('group', { name: group })).getByRole('button', { name: option }),
  );
}

afterEach(() => {
  resetSelection();
});

describe('CategoryTable', () => {
  it('sorts by size, largest first', () => {
    renderTable();
    press('Sort by', 'Path');
    expect(rowPaths()).not.toEqual([ZETA, MID, ALPHA, BETA]);
    press('Sort by', 'Size');
    expect(rowPaths()).toEqual([ZETA, MID, ALPHA, BETA]);
  });

  it('sorts by path', () => {
    renderTable();
    expect(rowPaths()).toEqual([ZETA, MID, ALPHA, BETA]);
    press('Sort by', 'Path');
    expect(rowPaths()).toEqual([MID, ALPHA, BETA, ZETA]);
  });

  it('sorts by age, oldest first and unknown last', () => {
    renderTable();
    expect(rowPaths()).toEqual([ZETA, MID, ALPHA, BETA]);
    press('Sort by', 'Age');
    expect(rowPaths()).toEqual([ALPHA, BETA, ZETA, MID]);
    expect(
      within(screen.getByRole('group', { name: 'Sort by' })).getByRole('button', { name: 'Age' }),
    ).toHaveAttribute('aria-pressed', 'true');
  });

  it('groups by project, largest first, with No project last', () => {
    renderTable();
    expect(screen.queryAllByRole('heading', { level: 2 })).toEqual([]);
    press('Group by', 'Project');
    expect(groupHeadings()).toEqual(['/home/ana/code/zeta', '/home/ana/code/alpha', 'No project']);
    expect(rowPaths(screen.getByRole('list', { name: '/home/ana/code/alpha' }))).toEqual([
      ALPHA,
      BETA,
    ]);
    expect(rowPaths(screen.getByRole('list', { name: 'No project' }))).toEqual([MID]);
  });

  describe('group labels', () => {
    function groupOptions(): string[] {
      return within(screen.getByRole('group', { name: 'Group by' }))
        .getAllByRole('button')
        .map((option) => option.textContent ?? '');
    }

    it('offers Project and heads the fallback group No project by default', () => {
      renderTable();
      expect(groupOptions()).toEqual(['None', 'Project', 'Age']);
      press('Group by', 'Project');
      expect(groupHeadings()).toContain('No project');
    });

    it('uses the given labels in place of both defaults', () => {
      renderTable(items, [], () => {}, { groupLabel: 'Section', ungroupedLabel: 'Your account' });
      expect(groupOptions()).toEqual(['None', 'Section', 'Age']);
      press('Group by', 'Section');
      expect(groupHeadings()).toEqual([
        '/home/ana/code/zeta',
        '/home/ana/code/alpha',
        'Your account',
      ]);
      expect(rowPaths(screen.getByRole('list', { name: 'Your account' }))).toEqual([MID]);
      expect(screen.queryByText('No project')).toBeNull();
    });
  });

  it('groups by age bucket', () => {
    renderTable();
    expect(screen.queryAllByRole('heading', { level: 2 })).toEqual([]);
    press('Group by', 'Age');
    expect(groupHeadings()).toEqual(['Under a week', '1–4 weeks', 'Over 3 months', 'Unknown age']);
    expect(rowPaths()).toEqual([ZETA, BETA, ALPHA, MID]);
    expect(rowPaths(screen.getByRole('list', { name: '1–4 weeks' }))).toEqual([BETA]);
  });

  it('searches paths case-insensitively and says when nothing matches', () => {
    renderTable();
    const search = screen.getByRole('searchbox', { name: 'Search paths and names' });
    expect(rowPaths()).toEqual([ZETA, MID, ALPHA, BETA]);
    fireEvent.change(search, { target: { value: 'mid' } });
    expect(rowPaths()).toEqual([MID]);
    expect(screen.queryByText(/No Items match/)).not.toBeInTheDocument();
    fireEvent.change(search, { target: { value: 'nowhere' } });
    expect(screen.queryAllByRole('button', { name: /^(Include|Exclude) / })).toEqual([]);
    expect(screen.getByText(/No Items match/)).toBeInTheDocument();
  });

  it('moves focus with ArrowDown and toggles with Space', () => {
    renderTable();
    const [first, second] = toggles();
    expect(toggles().filter((toggle) => toggle.tabIndex === 0)).toEqual([first]);
    first.focus();
    fireEvent.keyDown(first, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(second);
    expect(second).toHaveAttribute('aria-pressed', 'false');
    fireEvent.keyDown(second, { key: ' ' });
    expect(toggles()[1]).toHaveAttribute('aria-pressed', 'true');
    expect(toggles().filter((toggle) => toggle.tabIndex === 0)).toEqual([toggles()[1]]);
  });

  it('names toggles Include <path> and flips them to Exclude <path>', () => {
    renderTable();
    fireEvent.click(screen.getByRole('button', { name: `Include ${ZETA}` }));
    expect(screen.getByRole('button', { name: `Exclude ${ZETA}` })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.queryByRole('button', { name: `Include ${ZETA}` })).not.toBeInTheDocument();
  });

  it('disables a protected row and says why', () => {
    renderTable(items, ['/home/ana/code/zeta']);
    const toggle = screen.getByRole('button', { name: `Include ${ZETA}` });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(/protected/);
    expect(toggle.querySelector('svg')).not.toBeNull();
  });

  describe('unavailable rows', () => {
    const NOT_YET = 'Leteo cannot clean this one yet.';
    const notYetFor = (item: ScanItem): string | null => (item.path === MID ? NOT_YET : null);

    it('disables a row the instance gives a reason for and says why', () => {
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      const toggle = toggleFor(MID);
      expect(toggle).toBeDisabled();
      expect(toggle).toHaveAccessibleDescription(NOT_YET);
      expect(toggleFor(ZETA)).toBeEnabled();
      expect(toggleFor(ZETA)).not.toHaveAttribute('aria-describedby');
    });

    it('disables a row the Scan marks unavailable and says why, before the instance reason', () => {
      const HINT = 'Install pacman-contrib to clean the pacman cache';
      const list = items.map((item) =>
        item.path === ALPHA ? { ...item, unavailable: HINT } : item,
      );
      renderTable(list, [], () => {}, { unavailableReasonFor: () => NOT_YET });
      const toggle = toggleFor(ALPHA);
      expect(toggle).toBeDisabled();
      expect(toggle).toHaveAccessibleDescription(HINT);
      expect(screen.getByText(HINT)).toBeInTheDocument();
      expect(toggleFor(MID)).toHaveAccessibleDescription(NOT_YET);
    });

    it('disables a row the Scan marks unavailable without an instance reason', () => {
      const HINT = 'Install pacman-contrib to clean the pacman cache';
      renderTable([scanItem(ZETA, 1_000, { unavailable: HINT })]);
      expect(toggleFor(ZETA)).toBeDisabled();
      expect(toggleFor(ZETA)).toHaveAccessibleDescription(HINT);
    });

    it('disables a row no key names alone and shows why', () => {
      renderTable(items, [], () => {}, { itemKeys: twinned(ALPHA) });
      const toggle = toggleFor(ALPHA);
      expect(toggle).toBeDisabled();
      expect(toggle).toHaveAccessibleDescription(AMBIGUOUS_PATH_REASON);
      expect(screen.getByText(AMBIGUOUS_PATH_REASON)).toBeVisible();
    });

    it('gives the protected reason first when a row is both protected and unavailable', () => {
      renderTable(items, ['/home/ana/code/zeta'], () => {}, { itemKeys: twinned(ZETA) });
      expect(toggleFor(ZETA)).toHaveAccessibleDescription(/protected/);
    });

    it('skips an unavailable row with ArrowDown', () => {
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      // Size order: ZETA, MID, ALPHA, BETA; MID is unavailable.
      const first = toggleFor(ZETA);
      first.focus();
      fireEvent.keyDown(first, { key: 'ArrowDown' });
      expect(document.activeElement).toBe(toggleFor(ALPHA));
      expect(toggleFor(MID).tabIndex).toBe(-1);
    });

    it('leaves an unavailable row out of Select all and the selection', () => {
      renderTable(items, [], () => {}, {
        unavailableReasonFor: notYetFor,
        itemKeys: twinned(ALPHA),
      });
      fireEvent.click(screen.getByRole('button', { name: 'Select all' }));
      expect(toggleFor(ZETA)).toHaveAttribute('aria-pressed', 'true');
      expect(toggleFor(MID)).toHaveAttribute('aria-pressed', 'false');
      expect(toggleFor(ALPHA)).toHaveAttribute('aria-pressed', 'false');
      expect([...getSelection()]).toEqual([ZETA]);
      expect(screen.getByRole('button', { name: 'Select all' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
    });

    it('never ticks an unselected unavailable row, by click or by key', () => {
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      const toggle = toggleFor(MID);
      fireEvent.click(toggle);
      fireEvent.keyDown(toggle, { key: ' ' });
      expect(toggleFor(MID)).toBeDisabled();
      expect(toggleFor(MID)).toHaveAttribute('aria-pressed', 'false');
      expect(getSelection().size).toBe(0);
    });

    it('lets an unavailable row that is already selected be cleared, and only cleared', () => {
      setItemSelected(items[3], true);
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      const toggle = toggleFor(MID);
      expect(toggle).toBeEnabled();
      expect(toggle).toHaveAttribute('aria-pressed', 'true');
      expect(toggle).toHaveAccessibleDescription(NOT_YET);

      fireEvent.click(toggle);
      expect(getSelection().size).toBe(0);
      expect(toggleFor(MID)).toBeDisabled();
      expect(toggleFor(MID)).toHaveAttribute('aria-pressed', 'false');
      fireEvent.click(toggleFor(MID));
      expect(getSelection().size).toBe(0);
    });

    it('clears a selected unavailable row with Enter, and reaches it with ArrowDown', () => {
      setItemSelected(items[3], true);
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      // Size order: ZETA, MID, ALPHA, BETA; MID is unavailable but selected.
      const first = toggleFor(ZETA);
      first.focus();
      fireEvent.keyDown(first, { key: 'ArrowDown' });
      expect(document.activeElement).toBe(toggleFor(MID));
      fireEvent.keyDown(toggleFor(MID), { key: 'Enter' });
      expect(getSelection().size).toBe(0);
      expect(toggleFor(MID)).toBeDisabled();
    });

    it('clears selected unavailable emerald rows with Select all, and never ticks them', () => {
      for (const item of items) setItemSelected(item, item.path !== BETA);
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      const selectAll = screen.getByRole('button', { name: 'Select all' });
      expect(selectAll).toHaveAttribute('aria-pressed', 'true');
      expect(new Set(getSelection())).toEqual(new Set([ZETA, MID, ALPHA]));

      fireEvent.click(selectAll);
      expect(getSelection().size).toBe(0);
      expect(toggleFor(MID)).toBeDisabled();

      fireEvent.click(selectAll);
      expect(new Set(getSelection())).toEqual(new Set([ZETA, ALPHA]));
    });

    it('disables Select all when no listed emerald row is selectable', () => {
      renderTable(items, [], () => {}, { unavailableReasonFor: notYetFor });
      fireEvent.change(screen.getByRole('searchbox', { name: 'Search paths and names' }), {
        target: { value: 'mid' },
      });
      expect(screen.getByRole('button', { name: 'Select all' })).toBeDisabled();
    });
  });

  it('renders two rows for two Items that share a path, without a duplicate key', () => {
    const SHARED = '/var/lib/docker';
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      renderTable([
        scanItem(SHARED, 500_000, { detector: 'docker', label: 'Images' }),
        scanItem(SHARED, 400_000, { detector: 'docker', label: 'Build cache' }),
      ]);
      expect(rowPaths()).toEqual([SHARED, SHARED]);
      const keyWarnings = error.mock.calls.filter((call) =>
        call.some((arg) => String(arg).includes('same key')),
      );
      expect(keyWarnings).toEqual([]);
    } finally {
      error.mockRestore();
    }
  });

  it("renders each row's command verbatim in mono", () => {
    renderTable();
    for (const item of items) {
      const row = toggleFor(item.path).closest('li') as HTMLElement;
      const command = within(row).getByText(item.command);
      expect(command).toHaveClass('mono');
      expect(command.textContent).toBe(item.command);
    }
  });

  it('renders a note only on rows that carry one', () => {
    const NOTE = 'Used by two toolchains.';
    renderTable([{ ...items[0], note: NOTE }, ...items.slice(1)]);
    const noted = toggleFor(ALPHA).closest('li') as HTMLElement;
    expect(within(noted).getByText(NOTE)).toBeInTheDocument();
    const plain = toggleFor(ZETA).closest('li') as HTMLElement;
    expect(plain.querySelector('.category-table__note')).toBeNull();
    expect(screen.getAllByText(NOTE)).toHaveLength(1);
  });

  it('warns in cyan only on rows holding read-only folders, and leaves the row unselected', () => {
    const HINT = 'Holds read-only folders, so removing it may fail partway.';
    renderTable([{ ...items[0], readOnlyDirs: true }, ...items.slice(1)]);
    const flagged = toggleFor(ALPHA).closest('li') as HTMLElement;
    const hint = within(flagged).getByText(HINT);
    expect(hint).toHaveClass('category-table__note');
    expect(toggleFor(ALPHA)).toHaveAttribute('aria-pressed', 'false');
    const plain = toggleFor(ZETA).closest('li') as HTMLElement;
    expect(within(plain).queryByText(HINT)).toBeNull();
    expect(screen.getAllByText(HINT)).toHaveLength(1);
  });

  it("puts a lock and 'Gated' in a privileged row's badge only", () => {
    const CORES = '/var/lib/systemd/coredump';
    renderTable([
      ...items,
      scanItem(CORES, 80_000, {
        clean: { kind: 'privileged', op: { op: 'coredump-clean' } },
        command: 'coredumpctl --vacuum',
      }),
    ]);
    const gated = toggleFor(CORES).closest('li')?.querySelector('.category-table__badge');
    expect(gated?.querySelector('svg')).not.toBeNull();
    expect(gated).toHaveTextContent(/Gated/);
    const plain = toggleFor(ZETA).closest('li')?.querySelector('.category-table__badge');
    expect(plain?.querySelector('svg')).toBeNull();
    expect(plain).not.toHaveTextContent(/Gated/);
  });

  it('selects every listed emerald Item with Select all, never an amber or protected one', () => {
    const GAMMA = '/home/ana/code/gamma/out';
    const KEPT = '/home/ana/code/kept/out';
    renderTable([
      ...items,
      scanItem(GAMMA, 40_000, { safety: 'your-call' }),
      scanItem(KEPT, 30_000, { protected: true }),
    ]);
    const selectAll = screen.getByRole('button', { name: 'Select all' });
    expect(selectAll).toHaveAttribute('aria-pressed', 'false');
    expect(selectAll).toHaveAccessibleDescription(/2 amber Items left out/);

    fireEvent.click(selectAll);
    expect(selectAll).toHaveAttribute('aria-pressed', 'true');
    for (const path of [ZETA, MID, ALPHA]) {
      expect(toggleFor(path)).toHaveAttribute('aria-pressed', 'true');
    }
    for (const path of [BETA, GAMMA, KEPT]) {
      expect(toggleFor(path)).toHaveAttribute('aria-pressed', 'false');
    }

    fireEvent.click(selectAll);
    expect(toggles().filter((t) => t.getAttribute('aria-pressed') === 'true')).toEqual([]);
  });

  it('scopes Select all to the listed rows and disables it when none is emerald', () => {
    renderTable();
    const search = screen.getByRole('searchbox', { name: 'Search paths and names' });
    fireEvent.change(search, { target: { value: 'zeta' } });
    fireEvent.click(screen.getByRole('button', { name: 'Select all' }));
    fireEvent.change(search, { target: { value: '' } });
    expect(toggles().filter((t) => t.getAttribute('aria-pressed') === 'true')).toEqual([
      toggleFor(ZETA),
    ]);
    fireEvent.change(search, { target: { value: 'beta' } });
    expect(screen.getByRole('button', { name: 'Select all' })).toBeDisabled();
    expect(screen.getByText(/1 amber Item left out/)).toBeInTheDocument();
  });

  it("lists exactly the selected rows' commands under Will run, live", () => {
    setItemSelected(items[0], true);
    setItemSelected(items[2], true);
    renderTable();
    const expected = [items[0].command, items[2].command];
    expect(willRun()).toHaveLength(expected.length);
    expect(new Set(willRun())).toEqual(new Set(expected));

    fireEvent.click(toggleFor(MID));
    expect(willRun()).toHaveLength(3);
    expect(new Set(willRun())).toEqual(new Set([...expected, `rm -rf ${MID}`]));

    fireEvent.click(toggleFor(MID));
    expect(willRun()).toHaveLength(2);
    expect(new Set(willRun())).toEqual(new Set(expected));
  });

  it('says Nothing selected when the Will run list is empty', () => {
    renderTable();
    const region = screen.getByRole('region', { name: 'Will run' });
    expect(within(region).queryAllByRole('listitem')).toEqual([]);
    expect(within(region).getByText('Nothing selected')).toBeInTheDocument();
  });

  describe('gated Will run lines', () => {
    const CORES = '/var/lib/systemd/coredump';
    const cores = scanItem(CORES, 80_000, {
      clean: { kind: 'privileged', op: { op: 'coredump-clean' } },
      command: 'coredumpctl --vacuum',
    });

    function willRunLine(command: string): HTMLElement {
      const region = screen.getByRole('region', { name: 'Will run' });
      const line = within(region)
        .getAllByRole('listitem')
        .find((li) => li.querySelector('code')?.textContent === command);
      if (!line) throw new Error(`no Will run line for ${command}`);
      return line;
    }

    it("shows a lock instead of the $ prompt on a selected privileged Item's line", () => {
      setItemSelected(cores, true);
      setItemSelected(items[1], true);
      renderTable([...items, cores]);

      const gated = willRunLine(cores.command);
      expect(gated.querySelector('svg')).not.toBeNull();
      expect(gated).not.toHaveTextContent('$');
      expect(gated).toHaveTextContent(/Gated/);

      const plain = willRunLine(items[1].command);
      expect(plain.querySelector('svg')).toBeNull();
      expect(plain).toHaveTextContent(/^\$/);
    });

    it('never says gated Steps are not available, since they run (D172)', () => {
      renderTable([...items, cores]);
      fireEvent.click(toggleFor(CORES));
      const region = screen.getByRole('region', { name: 'Will run' });
      expect(willRunLine(cores.command)).toBeInTheDocument();
      expect(within(region).queryByText(/not available yet/i)).toBeNull();
    });

    it('shows $ and no notice for a selection with no gated line', () => {
      setItemSelected(items[0], true);
      setItemSelected(items[3], true);
      renderTable([...items, cores]);
      const region = screen.getByRole('region', { name: 'Will run' });
      const lines = within(region).getAllByRole('listitem');
      expect(lines).toHaveLength(2);
      for (const line of lines) {
        expect(line.querySelector('svg')).toBeNull();
        expect(line).toHaveTextContent(/^\$/);
      }
      expect(within(region).queryByText(/not available yet/i)).toBeNull();
    });
  });

  describe('size and extra columns', () => {
    function head(): string[] {
      const region = screen.getByRole('region', { name: 'Test Items' });
      const row = region.querySelector('.category-table__head');
      return [...(row?.children ?? [])].map((cell) => cell.textContent ?? '');
    }

    function sortOptions(): string[] {
      return within(screen.getByRole('group', { name: 'Sort by' }))
        .getAllByRole('button')
        .map((button) => button.textContent ?? '');
    }

    const COLUMNS: readonly TableColumn[] = [
      { heading: 'Detector', cell: (item) => <span className="mono">{item.detector}</span> },
      { heading: 'Label', cell: (item) => item.label },
    ];

    it('shows Share and Size, sorted by Size, by default', () => {
      renderTable();
      expect(head()).toEqual(['', 'Path', 'Kind', 'Share of total', 'Size']);
      expect(sortOptions()).toEqual(['Size', 'Path', 'Age']);
      const row = toggleFor(ZETA).closest('li') as HTMLElement;
      expect(row.querySelector('.category-table__share')).not.toBeNull();
      expect(row.querySelector('.category-table__size')).toHaveTextContent('300 kB');
      expect(rowPaths()).toEqual([ZETA, MID, ALPHA, BETA]);
    });

    it('removes the Size and Share headers, cells and sort with showSize off', () => {
      renderTable(items, [], () => {}, { showSize: false });
      expect(head()).toEqual(['', 'Path', 'Kind']);
      expect(sortOptions()).toEqual(['Path', 'Age']);
      const region = screen.getByRole('region', { name: 'Test Items' });
      expect(region.querySelector('.category-table__share')).toBeNull();
      expect(region.querySelector('.category-table__size')).toBeNull();
      expect(region).not.toHaveTextContent('300 kB');
      // A hidden size is never the sort: the rows fall back to Path.
      expect(rowPaths()).toEqual([MID, ALPHA, BETA, ZETA]);
      expect(
        within(screen.getByRole('group', { name: 'Sort by' })).getByRole('button', {
          name: 'Path',
        }),
      ).toHaveAttribute('aria-pressed', 'true');
    });

    it('leaves the Size sort when the size is hidden after the table is shown', () => {
      const { rerender } = renderTable();
      expect(rowPaths()).toEqual([ZETA, MID, ALPHA, BETA]);
      rerender(
        <CategoryTable
          label="Test Items"
          items={items}
          badgeFor={badgeFor}
          badgeHeading="Kind"
          ageVerb="used"
          groupKeyOf={projectKeyOf}
          nowSecs={NOW}
          protectedPaths={[]}
          onReviewPlan={() => {}}
          showSize={false}
        />,
      );
      expect(rowPaths()).toEqual([MID, ALPHA, BETA, ZETA]);
    });

    it('hides the group sizes with showSize off', () => {
      renderTable(items, [], () => {}, { showSize: false });
      press('Group by', 'Project');
      const region = screen.getByRole('region', { name: 'Test Items' });
      expect(region.querySelector('.category-table__group-size')).toBeNull();
    });

    it('relabels the size header and its sort with sizeHeading', () => {
      renderTable(items, [], () => {}, { sizeHeading: 'Exclusive' });
      expect(head()).toEqual(['', 'Path', 'Kind', 'Share of total', 'Exclusive']);
      expect(sortOptions()).toEqual(['Exclusive', 'Path', 'Age']);
      const row = toggleFor(ZETA).closest('li') as HTMLElement;
      expect(row.querySelector('.category-table__size')).toHaveTextContent('300 kB');
    });

    it('renders an extra header and cell per column, after the path', () => {
      renderTable(items, [], () => {}, { columns: COLUMNS });
      expect(head()).toEqual(['', 'Path', 'Detector', 'Label', 'Kind', 'Share of total', 'Size']);
      for (const item of items) {
        const row = toggleFor(item.path).closest('li') as HTMLElement;
        const cells = row.querySelectorAll('.category-table__cell');
        expect([...cells].map((cell) => cell.textContent)).toEqual([item.detector, item.label]);
        expect(cells[0]?.querySelector('.mono')).not.toBeNull();
      }
    });

    it('combines extra columns with a hidden size', () => {
      renderTable(items, [], () => {}, { columns: COLUMNS, showSize: false });
      expect(head()).toEqual(['', 'Path', 'Detector', 'Label', 'Kind']);
    });
  });

  describe('hidden ages', () => {
    function renderAgeless() {
      return render(
        <CategoryTable
          label="Test Items"
          items={items}
          badgeFor={badgeFor}
          badgeHeading="Kind"
          showAge={false}
          groupKeyOf={projectKeyOf}
          nowSecs={NOW}
          protectedPaths={[]}
          onReviewPlan={() => {}}
        />,
      );
    }

    function options(group: string): string[] {
      return within(screen.getByRole('group', { name: group }))
        .getAllByRole('button')
        .map((button) => button.textContent ?? '');
    }

    it('offers Age to sort and group by, and draws the age line, by default', () => {
      renderTable();
      expect(options('Sort by')).toEqual(['Size', 'Path', 'Age']);
      expect(options('Group by')).toEqual(['None', 'Project', 'Age']);
      expect(toggleFor(ZETA).closest('li')).toHaveTextContent('used 2 days ago');
    });

    it('offers no Age sort or grouping and draws no age line with showAge off', () => {
      renderAgeless();
      expect(options('Sort by')).toEqual(['Size', 'Path']);
      expect(options('Group by')).toEqual(['None', 'Project']);
      const region = screen.getByRole('region', { name: 'Test Items' });
      expect(region.querySelector('.category-table__meta')).toBeNull();
      expect(region).not.toHaveTextContent(/days? ago/);
    });
  });

  it('counts the selected Items and says their size is unknown with showSize off', () => {
    setItemSelected(items[1], true);
    setItemSelected(items[3], true);
    renderTable(items, [], () => {}, { showSize: false });
    const panel = screen.getByRole('region', { name: 'Selected' });
    expect(panel).toHaveTextContent('2 of 4 Items selected, size unknown');
    expect(panel).not.toHaveTextContent(/\d\s*[kMGT]?B\b/);
    expect(panel.querySelector('.category-view__bytes')).toBeNull();
  });

  it('counts and sums the selected Items, and Review plan opens the review', () => {
    const onReviewPlan = vi.fn();
    setItemSelected(items[1], true);
    setItemSelected(items[3], true);
    renderTable(items, [], onReviewPlan);
    const panel = screen.getByRole('region', { name: 'Selected' });
    expect(panel).toHaveTextContent('500 kB');
    expect(panel).toHaveTextContent('2 of 4 Items');
    expect(within(panel).queryByRole('button', { name: 'Update plan' })).toBeNull();
    const review = within(panel).getByRole('button', { name: 'Review plan' });
    expect(review).toHaveAttribute('aria-haspopup', 'dialog');
    fireEvent.click(review);
    expect(onReviewPlan).toHaveBeenCalledTimes(1);
  });

  it('shows the whole Plan total beside this screen subtotal', () => {
    setItemSelected(items[1], true);
    renderTable(items, [], () => {}, { planTotals: { itemCount: 7, bytes: 9_000_000 } });
    const panel = screen.getByRole('region', { name: 'Selected' });
    expect(panel).toHaveTextContent('1 of 4 Items');
    const total = within(panel).getByText('Plan total').closest('p');
    expect(total).toHaveTextContent('Plan total7 Items · 9.0 MB');
    expect(within(total as HTMLElement).getByText('7 Items · 9.0 MB')).toHaveClass('mono');
  });

  it('disables Review plan with the reason it is given', () => {
    renderTable(items, [], undefined, { reviewPlanDisabledReason: 'A Run is already running.' });
    const panel = screen.getByRole('region', { name: 'Selected' });
    const review = within(panel).getByRole('button', { name: 'Review plan' });
    expect(review).toHaveAttribute('aria-disabled', 'true');
    expect(review).toHaveAccessibleDescription('A Run is already running.');
    expect(within(panel).queryByText('Plan total')).toBeNull();
  });

  describe('recurrence tip', () => {
    const SNIPPET = 'export GOCACHE=~/.cache/go-build-shared';
    const TIP = { text: 'Point every checkout at one cache and it fills once.', snippet: SNIPPET };
    const original = Object.getOwnPropertyDescriptor(navigator, 'clipboard');

    afterEach(() => {
      if (original) Object.defineProperty(navigator, 'clipboard', original);
      else Reflect.deleteProperty(navigator, 'clipboard');
    });

    function withTip(): ScanItem[] {
      return [...items.slice(1), { ...items[0], recurrenceTip: TIP }];
    }

    it('shows the text and snippet, with Copy and no button that edits a shell file', () => {
      renderTable(withTip());
      expect(screen.getByText(TIP.text)).toBeInTheDocument();
      expect(screen.getByText(SNIPPET)).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Copy' })).toBeInTheDocument();
      for (const button of screen.getAllByRole('button')) {
        expect(button).not.toHaveAccessibleName(/zshenv|bashrc|zshrc|shell|add to/i);
      }
    });

    it('copies the exact snippet once and says Copied', async () => {
      const writeText = vi.fn().mockResolvedValue(undefined);
      Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
      renderTable(withTip());
      fireEvent.click(screen.getByRole('button', { name: 'Copy' }));
      expect(await screen.findByText('Copied')).toHaveAttribute('role', 'status');
      expect(writeText).toHaveBeenCalledTimes(1);
      expect(writeText).toHaveBeenCalledWith(SNIPPET);
    });

    it('says copying is unavailable without a clipboard, and keeps the snippet', async () => {
      Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true });
      renderTable(withTip());
      fireEvent.click(screen.getByRole('button', { name: 'Copy' }));
      expect(await screen.findByText(/unavailable/i)).toHaveAttribute('role', 'status');
      expect(screen.getByText(SNIPPET)).toBeInTheDocument();
    });

    it('renders no tip without an Item that carries one', () => {
      renderTable();
      expect(screen.queryByRole('button', { name: 'Copy' })).not.toBeInTheDocument();
      expect(screen.queryByRole('region', { name: /coming back/i })).not.toBeInTheDocument();
    });

    it('renders a snippet shared by two Items once', () => {
      renderTable([
        { ...items[0], recurrenceTip: TIP },
        { ...items[1], recurrenceTip: { ...TIP } },
        items[2],
      ]);
      expect(screen.getAllByText(SNIPPET)).toHaveLength(1);
      expect(screen.getAllByRole('button', { name: 'Copy' })).toHaveLength(1);
    });
  });

  describe('row action and aside slot', () => {
    const moveFor = (item: ScanItem) =>
      item.safety === 'your-call' || item.path === MID ? (
        <button type="button">Move {item.path}</button>
      ) : null;

    function rowOf(path: string): HTMLElement {
      return toggleFor(path).closest('li') as HTMLElement;
    }

    it("renders rowActionFor's node in its row, and nothing where it returns null", () => {
      renderTable(items, [], () => {}, { rowActionFor: moveFor });
      expect(within(rowOf(BETA)).getByRole('button', { name: `Move ${BETA}` })).toBeVisible();
      expect(within(rowOf(MID)).getByRole('button', { name: `Move ${MID}` })).toBeVisible();
      for (const path of [ZETA, ALPHA]) {
        expect(within(rowOf(path)).queryByRole('button', { name: /^Move / })).toBeNull();
        expect(rowOf(path).querySelector('.category-table__action')).toBeNull();
      }
      expect(screen.getAllByRole('button', { name: /^Move / })).toHaveLength(2);
    });

    it('renders no action cell or column without rowActionFor', () => {
      renderTable();
      const region = screen.getByRole('region', { name: 'Test Items' });
      expect(region.querySelector('.category-table__action')).toBeNull();
      expect(region).not.toHaveClass('category-table--action');
    });

    it('keeps the row action a tab stop of its own, outside the toggles roving tabindex', () => {
      renderTable(items, [], () => {}, { rowActionFor: moveFor });
      const action = screen.getByRole('button', { name: `Move ${BETA}` });
      expect(action).not.toHaveAttribute('tabindex', '-1');
      // One tab stop over the toggles still, and the arrows still move among them only.
      expect(toggles().filter((toggle) => toggle.tabIndex === 0)).toHaveLength(1);
      toggleFor(ZETA).focus();
      fireEvent.keyDown(toggleFor(ZETA), { key: 'ArrowDown' });
      expect(toggleFor(MID)).toHaveFocus();
    });

    it('renders the aside slot in the side panel, after Selected and before Will run', () => {
      renderTable(items, [], () => {}, {
        aside: <section aria-label="Move">Move panel</section>,
      });
      const panel = screen.getByRole('region', { name: 'Move' });
      expect(panel).toHaveTextContent('Move panel');
      const side = panel.closest('aside') as HTMLElement;
      const order = [...side.children].map((child) => child.getAttribute('aria-label'));
      expect(order).toEqual(['Selected', 'Move', 'Will run']);
    });

    it('renders no aside content without the slot', () => {
      renderTable();
      expect(screen.queryByRole('region', { name: 'Move' })).toBeNull();
    });
  });
});
