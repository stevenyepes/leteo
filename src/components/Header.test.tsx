import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { Header, ScanActions } from './Header';

describe('Header', () => {
  it('shows the version in a mono meta line and renders no actions by default', () => {
    render(<Header title="X" version="1.2.3" />);
    expect(screen.getByRole('heading', { name: 'X' })).toBeInTheDocument();
    expect(screen.getByText('v1.2.3')).toHaveClass('mono');
    expect(screen.queryAllByRole('button')).toHaveLength(0);
  });

  it('reserves the meta line without a version, hidden and with no visible text', () => {
    const { container } = render(<Header title="X" />);
    const meta = container.querySelector('.page-header__meta');
    expect(meta).toBeInTheDocument();
    expect(meta).toHaveAttribute('aria-hidden', 'true');
    expect(meta?.textContent?.trim()).toBe('');
    expect(screen.queryByText(/^v/)).not.toBeInTheDocument();
  });

  it('does not hide the meta line when it shows a version', () => {
    render(<Header title="X" version="1.2.3" />);
    expect(screen.getByText('v1.2.3')).not.toHaveAttribute('aria-hidden');
  });
});

describe('ScanActions', () => {
  const actions = [
    ['Rescan', 'No Volume detected yet, so there is nothing to scan.'],
    ['Review plan', 'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.'],
  ] as const;

  it.each(actions)('renders %s disabled, with its reason', (name, reason) => {
    render(<Header title="Overview" actions={<ScanActions />} />);
    const button = screen.getByRole('button', { name });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute('type', 'button');
    expect(button).toHaveAccessibleDescription(reason);
  });

  it.each(actions)(
    'hosts the %s tooltip on a wrapper, not on the disabled button',
    (name, reason) => {
      render(<ScanActions />);
      const button = screen.getByRole('button', { name });
      expect(button).not.toHaveAttribute('title');
      expect(button.closest('.action-tooltip')).toHaveAttribute('title', reason);
    },
  );

  it('gives Review plan no size badge', () => {
    render(<ScanActions />);
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveTextContent(/^Review plan$/);
  });
});
