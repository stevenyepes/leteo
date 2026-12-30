import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { MoveRequest, Plan, StepPreflight } from '../lib/run';
import { ReviewSheet } from './ReviewSheet';

const paths = ['/data/a', '/data/b', '/var/cache/pacman/pkg'];
const plan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [
    {
      id: 1,
      title: 'First',
      category: 'build-artifacts',
      itemIds: [1],
      itemPaths: [paths[0]],
      display: 'rm -- /data/a',
      kind: { kind: 'user-command', argv: ['rm', '--', '/data/a'] },
      needsRoot: false,
      expectedBytes: 1_000_000_000,
      dependsOn: [],
    },
    {
      id: 2,
      title: 'Second',
      category: 'build-artifacts',
      itemIds: [2],
      itemPaths: [paths[1]],
      display: 'rm -- /data/b',
      kind: { kind: 'user-command', argv: ['rm', '--', '/data/b'] },
      needsRoot: false,
      expectedBytes: 2_000_000_000,
      dependsOn: [],
    },
    {
      id: 3,
      title: 'Package cache',
      category: 'package-caches',
      itemIds: [3],
      itemPaths: [paths[2]],
      display: 'paccache -rk2 -ruk1',
      kind: { kind: 'privileged', op: { op: 'paccache-trim', keep: 2, keepUninstalled: 1 } },
      needsRoot: true,
      expectedBytes: 3_000_000_000,
      dependsOn: [],
    },
  ],
};
const defaultInvoke = vi.mocked(invoke).getMockImplementation();
const onClose = vi.fn();
const onStartRun =
  vi.fn<
    (
      paths: readonly string[],
      moves: readonly MoveRequest[],
      plan: Plan,
      approveGates: boolean,
    ) => void
  >();
const onLeaveOut = vi.fn<(keys: readonly string[], movePaths: readonly string[]) => void>();
function setup(moves: readonly MoveRequest[] = [], readOnly?: ReadonlySet<string>) {
  return render(
    <ReviewSheet
      paths={paths}
      moves={moves}
      mountPoint="/data"
      readOnly={readOnly}
      onClose={onClose}
      onLeaveOut={onLeaveOut}
      onStartRun={onStartRun}
    />,
  );
}
const moveSource = '/data/vms/win11.qcow2';
const moveDestination = '/run/media/ana/Archive/vms/win11.qcow2';
const moveLines = [
  `cp --no-dereference --no-target-directory --no-clobber --sparse=auto --preserve=timestamps -- ${moveSource} ${moveDestination}`,
  `sync --data -- ${moveDestination}`,
  `cmp --silent -- ${moveSource} ${moveDestination}`,
  `rm -- ${moveSource}`,
];
const moves: MoveRequest[] = [{ path: moveSource, targetDir: '/run/media/ana/Archive/vms' }];
const movePlan: Plan = {
  fingerprint: 'f0e1d2c3b4a59687',
  steps: [
    plan.steps[0],
    {
      id: 2,
      title: 'win11.qcow2',
      category: 'large-files',
      itemIds: [7],
      itemPaths: [moveSource],
      display: moveLines.join('\n'),
      kind: {
        kind: 'move',
        source: moveSource,
        destination: moveDestination,
        argvs: moveLines.map((line) => line.split(' ')),
      },
      needsRoot: false,
      expectedBytes: 40_000_000_000,
      dependsOn: [],
    },
  ],
};
function mockBuild(
  answer: Plan | Error | Promise<Plan>,
  preflightAnswer?: StepPreflight[] | Error | Promise<StepPreflight[]>,
) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'build_plan') {
      if (answer instanceof Error) throw answer;
      return answer;
    }
    if (cmd === 'preflight' && preflightAnswer !== undefined) {
      if (preflightAnswer instanceof Error) throw preflightAnswer;
      return preflightAnswer;
    }
    return defaultInvoke?.(cmd, args);
  });
}
function expectNoRun() {
  expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_run')).toHaveLength(0);
}

describe('ReviewSheet', () => {
  afterEach(() => {
    vi.mocked(invoke).mockImplementation(defaultInvoke ?? vi.fn());
    vi.mocked(invoke).mockClear();
    onClose.mockClear();
    onStartRun.mockClear();
    onLeaveOut.mockClear();
  });

  it('shows loading with actions disabled, then every Step in order with the total and Gate count', async () => {
    let resolve!: (value: Plan) => void;
    mockBuild(
      new Promise<Plan>((r) => {
        resolve = r;
      }),
    );
    setup();
    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(dialog).toHaveAccessibleName(/review plan/i);
    expect(screen.getByRole('status')).toHaveTextContent('Building the Plan…');
    expect(screen.getByRole('button', { name: 'Dry run' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Start run' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus();
    await act(async () => resolve(plan));
    expect(invoke).toHaveBeenCalledWith('build_plan', { selection: paths, moves: [] });
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Dry run' })).toBeEnabled();
    const rows = within(screen.getByRole('list', { name: 'Steps, in Run order' })).getAllByRole(
      'listitem',
    );
    expect(rows).toHaveLength(3);
    plan.steps.forEach((step, index) => {
      expect(rows[index]).toHaveTextContent(step.display);
      expect(rows[index]).toHaveTextContent(formatBytes(step.expectedBytes));
    });
    expect(dialog).toHaveTextContent(formatBytes(6_000_000_000));
    expect(screen.getByRole('status')).toHaveTextContent('1 gated');
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Cancel' }));
    expect(document.activeElement).not.toBe(screen.getByRole('button', { name: 'Start run' }));
    for (const button of within(dialog).getAllByRole('button'))
      expect(button).toHaveAccessibleName();
    expect(screen.getByRole('button', { name: 'Close' })).toHaveAccessibleName('Close');
    expectNoRun();
  });

  it('warns in cyan on a Step whose Item holds read-only folders, and on no other', async () => {
    mockBuild(plan);
    setup([], new Set([paths[1]]));
    const rows = within(
      await screen.findByRole('list', { name: 'Steps, in Run order' }),
    ).getAllByRole('listitem');
    const HINT = 'Holds read-only folders, so removing it may fail partway.';
    expect(within(rows[1]).getByText(HINT)).toHaveClass('review-sheet__step-hint');
    expect(rows[0]).not.toHaveTextContent(HINT);
    expect(rows[2]).not.toHaveTextContent(HINT);
    // The command shown is unchanged: the hint only warns.
    expect(rows[1]).toHaveTextContent(plan.steps[1].display);
  });

  it('shows a command run at a path whole, with the path after it', async () => {
    const path = '/home/ana/.local/share/mise/installs/node/18.20.4';
    const step: Plan['steps'][number] = {
      ...plan.steps[0],
      title: 'mise tool',
      category: 'package-caches',
      itemPaths: [path],
      display: `/usr/bin/mise uninstall node@18.20.4  # ${path}`,
      kind: { kind: 'user-command', argv: ['/usr/bin/mise', 'uninstall', 'node@18.20.4'] },
    };
    mockBuild({ ...plan, steps: [step] });
    setup();
    const [row] = await screen.findAllByRole('listitem');
    expect(row.querySelector('code')?.textContent).toBe(step.display);
    expect(row).not.toHaveTextContent('gated');
  });

  it('says gated Steps ask for polkit approval before a dry run, including a privileged Step', async () => {
    mockBuild(plan);
    setup();
    const dialog = screen.getByRole('dialog');
    const rows = within(
      await screen.findByRole('list', { name: 'Steps, in Run order' }),
    ).getAllByRole('listitem');
    expect(rows[2]).toHaveTextContent('paccache -rk2 -ruk1');
    expect(rows[2]).toHaveTextContent('gated · admin');

    const gateCount = screen.getByRole('status', {
      name: '1 gated Step. Gated Steps ask for your password through polkit when the Run reaches them.',
    });
    expect(gateCount).toHaveTextContent('1 gated · need admin rights');
    const hint = document.getElementById(dialog.getAttribute('aria-describedby') ?? '');
    expect(hint).toHaveTextContent(
      'Gated Steps ask for your password through polkit when the Run reaches them.',
    );
    expect(dialog).not.toHaveTextContent(/not-run|no polkit request|not available yet/i);
    expect(dialog.innerHTML).not.toMatch(/not-run|does not request polkit approval yet/i);
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'preflight')).toHaveLength(0);
    expectNoRun();
  });

  it('preflights the snapshot and shows each Step result without starting a Run', async () => {
    const fiveSteps: Plan = {
      ...plan,
      steps: [
        ...plan.steps,
        { ...plan.steps[0], id: 4, title: 'Fourth', display: 'rm -- /data/d' },
        { ...plan.steps[1], id: 5, title: 'Fifth', display: 'rm -- /data/e' },
      ],
    };
    const results: StepPreflight[] = [
      { step: 5, result: { kind: 'unreadable', path: '/data/e', error: 'Permission denied' } },
      { step: 3, result: { kind: 'in-use', pid: 48211, comm: 'cargo', cwd: '/data' } },
      { step: 1, result: { kind: 'ok' } },
      {
        step: 4,
        result: {
          kind: 'protected',
          path: '/data/d',
          resolved: '/data/d',
          protected: { kind: 'floor', floor: '/data' },
        },
      },
      { step: 2, result: { kind: 'missing', path: '/data/b' } },
    ];
    mockBuild(fiveSteps, results);
    setup();
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
    await screen.findByRole('list', { name: 'Steps with preflight results' });
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'preflight')).toHaveLength(1);
    expect(invoke).toHaveBeenCalledWith('preflight', {
      selection: paths,
      moves: [],
      reviewedFingerprint: 'a1b2c3d4e5f60718',
    });
    const rows = within(
      screen.getByRole('list', { name: 'Steps with preflight results' }),
    ).getAllByRole('listitem');
    ['ok', 'missing', 'in use', 'protected', 'unreadable'].forEach((label, index) => {
      expect(rows[index]).toHaveTextContent(fiveSteps.steps[index].display);
      expect(rows[index]).toHaveTextContent(label);
    });
    expect(rows[2]).toHaveTextContent('PID 48211 · cargo');
    expect(rows[1].querySelector('code.review-sheet__result-detail.mono')).toHaveTextContent(
      '/data/b',
    );
    expect(rows[2].querySelector('code.review-sheet__result-detail.mono')).toHaveTextContent(
      'PID 48211 · cargo',
    );
    expect(rows[3].querySelector('code.review-sheet__result-detail.mono')).toHaveTextContent(
      '/data/d',
    );
    expect(rows[4].querySelector('code.review-sheet__result-detail.mono')).toHaveTextContent(
      'Permission denied',
    );
    for (const label of ['ok', 'missing', 'in use', 'protected', 'unreadable']) {
      expect(screen.getByText(`1 ${label}`)).toHaveClass('mono');
    }
    expect(screen.getByRole('status', { name: /nothing was run or deleted/i })).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent('The backend will refuse the Run');
    expect(screen.getByRole('button', { name: 'Start run' })).toBeEnabled();
    expectNoRun();
    expect(screen.getByRole('button', { name: 'Back to review' })).toHaveFocus();
    fireEvent.click(screen.getByRole('button', { name: 'Back to review' }));
    expect(screen.getByRole('list', { name: 'Steps, in Run order' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start run' })).toBeEnabled();
    expectNoRun();
  });

  it('says gated Steps will be skipped when the dry run finds no installed helper', async () => {
    mockBuild(plan, [
      { step: 1, result: { kind: 'ok' } },
      { step: 2, result: { kind: 'ok' } },
      { step: 3, result: { kind: 'gate-needs-package' } },
    ]);
    setup();
    const dialog = screen.getByRole('dialog');
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
    const rows = within(
      await screen.findByRole('list', { name: 'Steps with preflight results' }),
    ).getAllByRole('listitem');

    expect(rows[2]).toHaveTextContent(
      'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm',
    );
    const hint = document.getElementById(dialog.getAttribute('aria-describedby') ?? '');
    expect(hint).toHaveTextContent(
      'This copy of Leteo has no installed helper, so gated Steps will be skipped. Install leteo-bin from the AUR, or the .deb or .rpm, to run them. Steps that run as you still run.',
    );
    expect(hint).not.toHaveTextContent(/polkit/i);
    expect(screen.queryByRole('checkbox', { name: /without asking again/ })).toBeNull();
    expectNoRun();
  });

  it('keeps the polkit hint after a dry run whose Gates can ask', async () => {
    mockBuild(plan, [
      { step: 1, result: { kind: 'ok' } },
      { step: 2, result: { kind: 'ok' } },
      { step: 3, result: { kind: 'gate-asks-polkit' } },
    ]);
    setup();
    const dialog = screen.getByRole('dialog');
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
    await screen.findByRole('list', { name: 'Steps with preflight results' });

    const hint = document.getElementById(dialog.getAttribute('aria-describedby') ?? '');
    expect(hint).toHaveTextContent(
      'Gated Steps ask for your password through polkit when the Run reaches them.',
    );
    expect(hint).not.toHaveTextContent(/no installed helper/);
  });

  it('ignores a late preflight result after the sheet closes', async () => {
    let resolve!: (value: StepPreflight[]) => void;
    mockBuild(
      plan,
      new Promise<StepPreflight[]>((r) => {
        resolve = r;
      }),
    );
    const { unmount } = setup();
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
    expect(screen.getByRole('button', { name: 'Start run' })).toBeDisabled();
    unmount();
    await expect(
      act(async () => resolve([{ step: 1, result: { kind: 'ok' } }])),
    ).resolves.not.toThrow();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(onStartRun).not.toHaveBeenCalled();
    expectNoRun();
  });

  it('disables actions while preflighting and keeps Steps visible after rejection', async () => {
    let reject!: (reason: Error) => void;
    mockBuild(
      plan,
      new Promise<StepPreflight[]>((_, r) => {
        reject = r;
      }),
    );
    setup();
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
    expect(screen.getByRole('button', { name: 'Dry run' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Start run' })).toBeDisabled();
    await act(async () => reject(new Error('FingerprintChanged')));
    expect(screen.getByRole('alert')).toHaveTextContent('FingerprintChanged');
    expect(screen.getByRole('alert').querySelector('.mono')).toHaveTextContent(
      'FingerprintChanged',
    );
    expect(screen.getByRole('list', { name: 'Steps, in Run order' })).toBeInTheDocument();
    expectNoRun();
  });

  it('passes the reviewed Plan only when Start run is clicked', async () => {
    mockBuild(plan);
    setup();
    const start = screen.getByRole('button', { name: 'Start run' });
    await waitFor(() => expect(start).toBeEnabled());
    expect(onStartRun).not.toHaveBeenCalled();
    fireEvent.click(start);
    expect(onStartRun).toHaveBeenCalledTimes(1);
    expect(onStartRun).toHaveBeenCalledWith(paths, [], plan, false);
    const [, , started] = onStartRun.mock.calls[0];
    expect(started).toBe(plan);
    expect(started.fingerprint).toBe('a1b2c3d4e5f60718');
    expectNoRun();
  });

  it('starts with every gated Step approved only once the user ticks the approval', async () => {
    mockBuild(plan);
    setup();
    const dialog = screen.getByRole('dialog');
    const approve = await screen.findByRole('checkbox', {
      name: 'Run the gated Step without asking again',
    });
    expect(approve).not.toBeChecked();
    fireEvent.click(approve);
    expect(approve).toBeChecked();
    const hint = document.getElementById(dialog.getAttribute('aria-describedby') ?? '');
    expect(hint).toHaveTextContent('Gated Steps run as soon as the Run reaches them');
    fireEvent.click(screen.getByRole('button', { name: 'Start run' }));
    expect(onStartRun).toHaveBeenCalledWith(paths, [], plan, true);
    expectNoRun();
  });

  it('closes on Escape, Cancel, and Close without starting a Run', async () => {
    mockBuild(plan);
    setup();
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    const dialog = screen.getByRole('dialog');
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledTimes(3);
    fireEvent.click(document.querySelector('.review-sheet__backdrop') as HTMLElement);
    expect(onClose).toHaveBeenCalledTimes(3);
    expectNoRun();
  });

  it('wraps Tab in both directions inside the dialog', async () => {
    mockBuild(plan);
    setup();
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    const dialog = screen.getByRole('dialog');
    const first = screen.getByRole('button', { name: 'Close' });
    const last = screen.getByRole('button', { name: 'Start run' });
    last.focus();
    fireEvent.keyDown(dialog, { key: 'Tab' });
    expect(first).toHaveFocus();
    first.focus();
    fireEvent.keyDown(dialog, { key: 'Tab', shiftKey: true });
    expect(last).toHaveFocus();
    expect(dialog.contains(document.activeElement)).toBe(true);
  });

  it('shows an error and leaves Cancel working', async () => {
    mockBuild(new Error('NoScan'));
    setup();
    expect(await screen.findByRole('alert')).toHaveTextContent('NoScan');
    await waitFor(() => expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus());
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledOnce();
    expectNoRun();
  });

  it('shows a Move Step as its four command lines, with no Gate badge and no op line', async () => {
    mockBuild(movePlan);
    setup(moves);
    const rows = within(
      await screen.findByRole('list', { name: 'Steps, in Run order' }),
    ).getAllByRole('listitem');
    expect(invoke).toHaveBeenCalledWith('build_plan', { selection: paths, moves });
    const lines = Array.from(rows[1].querySelectorAll('code.review-sheet__display'));
    expect(lines.map((line) => line.textContent)).toStrictEqual(moveLines);
    for (const line of lines) expect(line).toHaveClass('mono');
    expect(rows[1]).toHaveClass('review-sheet__step--move');
    expect(rows[1]).not.toHaveClass('review-sheet__step--gated');
    expect(within(rows[1]).getByText('Move')).toHaveClass('review-sheet__badge');
    expect(rows[1]).not.toHaveTextContent('gated · admin');
    expect(rows[1].querySelector('.review-sheet__op')).toBeNull();
    expect(rows[1]).toHaveTextContent(formatBytes(40_000_000_000));
    expect(screen.getByRole('status', { name: /^0 gated Steps\./ })).toHaveTextContent(
      '0 gated · need admin rights',
    );
    expect(screen.getByText('2 run as you')).toBeInTheDocument();
    expect(screen.queryByRole('checkbox', { name: /without asking again/ })).toBeNull();
    expectNoRun();
  });

  it('preflights with the queued moves and shows a destination that already exists', async () => {
    mockBuild(movePlan, [
      { step: 1, result: { kind: 'ok' } },
      { step: 2, result: { kind: 'destination-exists', path: moveDestination } },
    ]);
    setup(moves);
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
    const rows = within(
      await screen.findByRole('list', { name: 'Steps with preflight results' }),
    ).getAllByRole('listitem');
    expect(invoke).toHaveBeenCalledWith('preflight', {
      selection: paths,
      moves,
      reviewedFingerprint: 'f0e1d2c3b4a59687',
    });
    expect(rows[1]).toHaveTextContent('destination already exists');
    expect(rows[1].querySelector('.review-sheet__step-icon--decision svg')).not.toBeNull();
    expect(rows[1].querySelector('code.review-sheet__result-detail--decision')).toHaveTextContent(
      moveDestination,
    );
    expect(rows[1]).not.toHaveTextContent('gated · admin');
    expectNoRun();
  });

  it('shows Nothing to run for an empty Plan', async () => {
    mockBuild({ steps: [], fingerprint: plan.fingerprint });
    setup();
    expect(await screen.findByText('Nothing to run')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start run' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus();
  });

  it('ignores a build_plan answer after unmount', async () => {
    let resolve!: (value: Plan) => void;
    mockBuild(
      new Promise<Plan>((r) => {
        resolve = r;
      }),
    );
    const { unmount } = setup();
    unmount();
    await expect(act(async () => resolve(plan))).resolves.not.toThrow();
    expectNoRun();
  });

  describe('editing the Plan', () => {
    // build_plan answers with the Steps whose Item is still selected, under a new fingerprint.
    function mockRebuild(preflightAnswer?: StepPreflight[] | Error) {
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        const request = args as { selection: string[]; moves: MoveRequest[] } | undefined;
        if (cmd === 'build_plan' && request) {
          const steps = [...plan.steps, { ...movePlan.steps[1], id: 4 }].filter((step) =>
            step.kind.kind === 'move'
              ? request.moves.some((move) => move.path === step.itemPaths[0])
              : request.selection.includes(step.itemPaths[0]),
          );
          const first = steps.length === plan.steps.length && request.moves.length === 0;
          return {
            steps,
            fingerprint: first ? plan.fingerprint : `f${steps.length}`.padEnd(16, '0'),
          };
        }
        if (cmd === 'preflight' && preflightAnswer !== undefined) {
          if (preflightAnswer instanceof Error) throw preflightAnswer;
          return preflightAnswer;
        }
        return defaultInvoke?.(cmd, args);
      });
    }
    function buildCalls() {
      return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan');
    }

    it('leaves a Step out in place, says so, and starts the rebuilt Plan', async () => {
      mockRebuild();
      setup();
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Leave out Step 2: Second' }));
      expect(onLeaveOut).toHaveBeenCalledExactlyOnceWith(['/data/b'], []);
      expect(buildCalls()).toEqual([
        ['build_plan', { selection: paths, moves: [] }],
        ['build_plan', { selection: ['/data/a', '/var/cache/pacman/pkg'], moves: [] }],
      ]);
      const rows = within(
        await screen.findByRole('list', { name: 'Steps, in Run order' }),
      ).getAllByRole('listitem');
      expect(rows).toHaveLength(2);
      expect(screen.getByRole('dialog')).not.toHaveTextContent('rm -- /data/b');
      expect(screen.getByText(/^Left out/)).toHaveTextContent(
        'Left out Second. It is out of your selection now, and the Plan was rebuilt.',
      );
      fireEvent.click(screen.getByRole('button', { name: 'Start run' }));
      const [startedPaths, startedMoves, started] = onStartRun.mock.calls[0];
      expect(startedPaths).toEqual(['/data/a', '/var/cache/pacman/pkg']);
      expect(startedMoves).toEqual([]);
      expect(started.steps.map((step) => step.title)).toEqual(['First', 'Package cache']);
      expect(started.fingerprint).not.toBe(plan.fingerprint);
      expectNoRun();
    });

    it('leaves a Move Step out by cancelling its move', async () => {
      mockRebuild();
      setup(moves);
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Leave out Step 4: win11.qcow2' }));
      expect(onLeaveOut).toHaveBeenCalledExactlyOnceWith([], [moveSource]);
      expect(buildCalls()[buildCalls().length - 1]).toEqual([
        'build_plan',
        { selection: paths, moves: [] },
      ]);
      const rows = within(
        await screen.findByRole('list', { name: 'Steps, in Run order' }),
      ).getAllByRole('listitem');
      expect(rows).toHaveLength(3);
      expect(screen.getByRole('dialog')).not.toHaveTextContent(moveLines[0]);
      fireEvent.click(screen.getByRole('button', { name: 'Start run' }));
      expect(onStartRun.mock.calls[0][1]).toEqual([]);
    });

    it('clears the approval of gated Steps when a Step is left out, and says so', async () => {
      mockRebuild();
      setup();
      fireEvent.click(
        await screen.findByRole('checkbox', { name: 'Run the gated Step without asking again' }),
      );
      fireEvent.click(screen.getByRole('button', { name: 'Leave out Step 1: First' }));
      const approve = await screen.findByRole('checkbox', {
        name: 'Run the gated Step without asking again',
      });
      expect(approve).not.toBeChecked();
      expect(screen.getByText(/^Left out/)).toHaveTextContent(
        'Tick the approval of gated Steps again to keep it.',
      );
    });

    it('offers to leave out the Steps a dry run found will not run, then reviews again', async () => {
      mockRebuild([
        { step: 1, result: { kind: 'missing', path: '/data/a' } },
        { step: 2, result: { kind: 'ok' } },
        { step: 3, result: { kind: 'symlink', path: '/var/cache/pacman/pkg' } },
      ]);
      setup();
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
      await screen.findByRole('list', { name: 'Steps with preflight results' });
      expect(screen.getByText('2 Steps will not run as things stand.')).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: "Leave out 2 Steps that won't run" }));
      expect(onLeaveOut).toHaveBeenCalledExactlyOnceWith(['/data/a', '/var/cache/pacman/pkg'], []);
      expect(buildCalls()[buildCalls().length - 1]).toEqual([
        'build_plan',
        { selection: ['/data/b'], moves: [] },
      ]);
      const rows = within(
        await screen.findByRole('list', { name: 'Steps, in Run order' }),
      ).getAllByRole('listitem');
      expect(rows).toHaveLength(1);
      expect(screen.getByText(/^Left out/)).toHaveTextContent(
        'Left out 2 Steps: First, Package cache. They are out of your selection now',
      );
      expect(screen.getByRole('button', { name: 'Dry run' })).toBeEnabled();
      expect(screen.queryByRole('button', { name: /that won't run/ })).toBeNull();
      expectNoRun();
    });

    it('offers nothing to leave out when every Step can start', async () => {
      mockRebuild([
        { step: 1, result: { kind: 'ok' } },
        { step: 2, result: { kind: 'ok' } },
        { step: 3, result: { kind: 'gate-asks-polkit' } },
      ]);
      setup();
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
      await screen.findByRole('list', { name: 'Steps with preflight results' });
      expect(screen.queryByRole('button', { name: /that won't run/ })).toBeNull();
    });

    it('gives a preflight error a way back to review', async () => {
      mockRebuild(new Error('FingerprintChanged'));
      setup();
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
      await screen.findByText(/FingerprintChanged/);
      const back = screen.getByRole('button', { name: 'Back to review' });
      await waitFor(() => expect(back).toHaveFocus());
      expect(screen.getByRole('button', { name: 'Dry run' })).toBeDisabled();
      fireEvent.click(back);
      expect(screen.queryByText(/FingerprintChanged/)).toBeNull();
      expect(screen.getByRole('button', { name: 'Dry run' })).toBeEnabled();
      expectNoRun();
    });

    it('disables leaving out while a dry run is in flight', async () => {
      mockBuild(plan, new Promise<StepPreflight[]>(() => {}));
      setup();
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
      expect(screen.getByRole('button', { name: 'Leave out Step 1: First' })).toBeDisabled();
    });
  });

  it("keeps a gated Step's display line in view and its helper op behind Details", async () => {
    mockBuild(plan);
    setup();
    const rows = within(
      await screen.findByRole('list', { name: 'Steps, in Run order' }),
    ).getAllByRole('listitem');
    expect(within(rows[2]).getByText('paccache -rk2 -ruk1')).toBeVisible();
    const details = rows[2].querySelector('details');
    expect(details).not.toBeNull();
    expect(details).not.toHaveAttribute('open');
    expect(within(rows[2]).getByText('Details').tagName).toBe('SUMMARY');
    expect(details?.querySelector('code.review-sheet__op')).toHaveTextContent(
      'op {"op":"paccache-trim","keep":2,"keepUninstalled":1}',
    );
    expect(rows[0].querySelector('details')).toBeNull();
  });
});

describe('ReviewSheet with an agent worktree', () => {
  afterEach(() => {
    vi.mocked(invoke).mockImplementation(defaultInvoke ?? vi.fn());
  });

  it('names every ignored file its removal deletes, and the branch it keeps', async () => {
    const root = '/data/app/.claude/worktrees/fix';
    const argv = ['git', '-C', '/data/app', 'worktree', 'remove', '--', root];
    const ignored = ['.env.local', 'a.key', 'b.key', 'c.key', 'd.key'];
    mockBuild({
      ...plan,
      steps: [
        {
          ...plan.steps[0],
          title: 'Agent worktree',
          itemPaths: [root],
          display: argv.join(' '),
          kind: { kind: 'user-command', argv },
        },
      ],
    });
    render(
      <ReviewSheet
        paths={[root]}
        moves={[]}
        mountPoint="/data"
        worktrees={new Map([[root, { main: '/data/app', branch: 'fix', unpushed: 2, ignored }]])}
        onClose={onClose}
        onStartRun={onStartRun}
      />,
    );
    expect(await screen.findByText(argv.join(' '))).toBeInTheDocument();
    for (const path of ignored) expect(screen.getByText(path)).toBeInTheDocument();
    expect(screen.getByText(/is kept, with 2 commits not pushed/)).toHaveTextContent('Branch fix');
  });
});
