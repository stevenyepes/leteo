import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { SECS_PER_DAY } from '../lib/format';
import type { ScanItem } from '../lib/scan';
import { projectKeyOf } from '../state/categoryTable';
import { resetSelection, setItemSelected } from '../state/selection';
import { type CategoryBadge, CategoryTable } from './CategoryTable';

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
  onUpdatePlan: () => void = () => {},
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
      onUpdatePlan={onUpdatePlan}
    />,
  );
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
    const search = screen.getByRole('searchbox', { name: 'Search paths' });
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
    const search = screen.getByRole('searchbox', { name: 'Search paths' });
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

  it('counts and sums the selected Items, and Update plan hands off', () => {
    const onUpdatePlan = vi.fn();
    setItemSelected(items[1], true);
    setItemSelected(items[3], true);
    renderTable(items, [], onUpdatePlan);
    const panel = screen.getByRole('region', { name: 'Selected' });
    expect(panel).toHaveTextContent('500 kB');
    expect(panel).toHaveTextContent('2 of 4 Items');
    fireEvent.click(within(panel).getByRole('button', { name: 'Update plan' }));
    expect(onUpdatePlan).toHaveBeenCalledTimes(1);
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
});
