import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { GateCard } from './GateCard';

const LAUNCH = ['/usr/bin/pkexec', '/usr/lib/leteo/leteo-helper', 'snapshot-list'];
const OP = { op: 'snapshot-list' } as const;
const QGROUP_OP = { op: 'qgroup-show' } as const;

describe('GateCard', () => {
  it('shows a query Gate with no commands: launch line, op, both answers, no command lines', () => {
    const onSkip = vi.fn();
    const onAuthenticate = vi.fn();
    const onAnswer = vi.fn();
    const { container } = render(
      <GateCard
        title="List snapshots"
        launch={LAUNCH}
        ops={[OP]}
        commands={[]}
        subject="listing"
        onAnswer={onAnswer}
        onSkip={onSkip}
        onAuthenticate={onAuthenticate}
      />,
    );
    const card = screen.getByRole('region', { name: 'Gate: List snapshots' });
    expect(within(card).getByText('Needs admin rights')).toBeInTheDocument();
    expect(card).toHaveTextContent(`$ ${LAUNCH.join(' ')}`);
    expect(card).toHaveTextContent(`op ${JSON.stringify(OP)}`);
    expect(container.querySelectorAll('.run-gate__line')).toHaveLength(2);
    expect(container.querySelector('.run-gate__line--command')).toBeNull();
    expect(within(card).queryByRole('alert')).toBeNull();

    fireEvent.click(within(card).getByRole('button', { name: 'Skip' }));
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onSkip).toHaveBeenCalledTimes(1);
    fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' }));
    expect(onAnswer).toHaveBeenCalledTimes(2);
    expect(onAuthenticate).toHaveBeenCalledTimes(1);
  });

  it.each([
    [600, 'Left unanswered for 10 minutes, this Step is skipped and nothing runs.'],
    [60, 'Left unanswered for 1 minute, this Step is skipped and nothing runs.'],
    [90, 'Left unanswered for 90 seconds, this Step is skipped and nothing runs.'],
  ])('says a Gate timing out after %i s is skipped and runs nothing', (timeoutSecs, copy) => {
    render(
      <GateCard
        title="Coredumps"
        launch={LAUNCH}
        ops={[]}
        commands={[]}
        subject="Step"
        timeoutSecs={timeoutSecs}
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    expect(screen.getByRole('region', { name: 'Gate: Coredumps' })).toHaveTextContent(copy);
  });

  it('says nothing about a timeout for a Gate that never times out', () => {
    render(
      <GateCard
        title="List snapshots"
        launch={LAUNCH}
        ops={[OP]}
        commands={[]}
        subject="listing"
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    expect(screen.getByRole('region', { name: 'Gate: List snapshots' })).not.toHaveTextContent(
      /unanswered/i,
    );
  });

  it('holds both answers while one is in flight and shows a failed answer as an alert', () => {
    render(
      <GateCard
        title="List snapshots"
        launch={LAUNCH}
        ops={[]}
        commands={[]}
        subject="Step"
        answered
        error="The Run is no longer waiting on this Gate."
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    expect(screen.getByRole('button', { name: 'Skip' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Authenticate' })).toBeDisabled();
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The Run is no longer waiting on this Gate.',
    );
    expect(screen.queryByText(/^op$/)).toBeNull();
  });

  it('shows one op line per op, in order, before any command line', () => {
    const { container } = render(
      <GateCard
        title="List snapshots"
        launch={LAUNCH}
        ops={[OP, QGROUP_OP]}
        commands={[]}
        subject="listing"
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    const lines = [...container.querySelectorAll('.run-gate__line')].map((l) => l.textContent);
    expect(lines).toEqual([
      `$ ${LAUNCH.join(' ')}`,
      `op ${JSON.stringify(OP)}`,
      `op ${JSON.stringify(QGROUP_OP)}`,
    ]);
  });

  it('keeps the pkexec line in view and folds the op JSON and helper argvs into Details', () => {
    const commands = [
      ['/usr/bin/paccache', '-r', '-k', '1'],
      ['/usr/bin/paccache', '-r', '-u', '-k', '0'],
    ];
    const { container } = render(
      <GateCard
        title="Trim the pacman cache"
        launch={LAUNCH}
        ops={[OP]}
        commands={commands}
        subject="Step"
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    const details = container.querySelector('details.run-gate__details');
    expect(details).not.toBeNull();
    expect(details).not.toHaveAttribute('open');
    expect(details?.querySelector('summary')).toHaveTextContent('Details · 1 op · 2 commands');
    const launchLine = container.querySelector('.run-gate__line');
    expect(launchLine?.textContent).toBe(`$ ${LAUNCH.join(' ')}`);
    expect(details?.contains(launchLine ?? null)).toBe(false);
    const folded = [...(details?.querySelectorAll('.run-gate__line') ?? [])].map(
      (line) => line.textContent,
    );
    expect(folded).toEqual([
      `op ${JSON.stringify(OP)}`,
      `→ ${commands[0]?.join(' ')}`,
      `→ ${commands[1]?.join(' ')}`,
    ]);
    // The human hint stays outside the disclosure.
    expect(details?.contains(container.querySelector('.run-gate__hint'))).toBe(false);
  });

  it('has no Details when the Gate sends neither an op nor a command', () => {
    const { container } = render(
      <GateCard
        title="List snapshots"
        launch={LAUNCH}
        ops={[]}
        commands={[]}
        subject="Step"
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    expect(container.querySelector('details')).toBeNull();
    expect(container.querySelectorAll('.run-gate__line')).toHaveLength(1);
  });

  it.each([
    ['Step', 'skips this Step;'],
    ['listing', 'skips this listing;'],
  ])('names what a dismissed dialog skips: %s', (subject, hint) => {
    const { container } = render(
      <GateCard
        title="List snapshots"
        launch={LAUNCH}
        ops={[OP]}
        commands={[]}
        subject={subject}
        onSkip={() => {}}
        onAuthenticate={() => {}}
      />,
    );
    expect(container.querySelector('.run-gate__hint')).toHaveTextContent(hint);
  });
});
