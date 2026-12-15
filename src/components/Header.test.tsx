import { fireEvent, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { describe, expect, it, vi } from 'vitest';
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

  it('shows a given meta line in place of the version', () => {
    const { container } = render(
      <Header title="X" version="1.2.3" meta={<span>applies later</span>} />,
    );
    const meta = container.querySelector('.page-header__meta');
    expect(meta).toHaveTextContent(/^applies later$/);
    expect(meta).toHaveClass('mono');
    expect(meta).not.toHaveAttribute('aria-hidden');
    expect(screen.queryByText('v1.2.3')).not.toBeInTheDocument();
  });
});

describe('ScanActions', () => {
  it('calls onRescan when Rescan is enabled, without a tooltip or description', () => {
    const onRescan = vi.fn();
    render(<ScanActions onRescan={onRescan} />);
    const button = screen.getByRole('button', { name: 'Rescan' });

    expect(button).toBeEnabled();
    expect(button).toHaveAttribute('type', 'button');
    expect(button).not.toHaveAttribute('aria-describedby');
    expect(button.closest('.action-tooltip')).toBeNull();
    fireEvent.click(button);
    expect(onRescan).toHaveBeenCalledOnce();
  });

  it('disables Rescan with the given reason even when onRescan is set', () => {
    const onRescan = vi.fn();
    const reason = 'A Scan is already running.';
    render(<ScanActions onRescan={onRescan} rescanDisabledReason={reason} />);
    const button = screen.getByRole('button', { name: 'Rescan' });
    const reasonId = button.getAttribute('aria-describedby');

    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(button).toBeEnabled();
    expect(reasonId).toBeTruthy();
    expect(document.getElementById(reasonId ?? '')).toHaveTextContent(reason);
    expect(button).toHaveAccessibleDescription(reason);
    expect(button).not.toHaveAttribute('title');
    expect(button.closest('.action-tooltip')).not.toHaveAttribute('title');
    expect(
      button.closest('.action-tooltip')?.querySelector('.action-tooltip__reason'),
    ).toHaveTextContent(reason);
    fireEvent.click(button);
    expect(onRescan).not.toHaveBeenCalled();
  });

  it('uses the existing Rescan reason when no props are passed', () => {
    const reason = 'No Volume detected yet, so there is nothing to scan.';
    render(<Header title="Overview" actions={<ScanActions />} />);
    const button = screen.getByRole('button', { name: 'Rescan' });

    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(button).toBeEnabled();
    expect(button).toHaveAccessibleDescription(reason);
    expect(button.closest('.action-tooltip')).not.toHaveAttribute('title');
    expect(
      button.closest('.action-tooltip')?.querySelector('.action-tooltip__reason'),
    ).toHaveTextContent(reason);
  });

  it('keeps Review plan disabled with its existing reason', () => {
    render(<ScanActions onRescan={vi.fn()} />);
    const button = screen.getByRole('button', { name: 'Review plan' });
    const reason = 'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.';

    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(button).toBeEnabled();
    expect(button).toHaveAttribute('type', 'button');
    expect(button).toHaveAccessibleDescription(reason);
    expect(button).not.toHaveAttribute('title');
    expect(button.closest('.action-tooltip')).not.toHaveAttribute('title');
    expect(
      button.closest('.action-tooltip')?.querySelector('.action-tooltip__reason'),
    ).toHaveTextContent(reason);
  });

  it('enables Review plan with a handler and opens a dialog', () => {
    const onReviewPlan = vi.fn();
    const reviewPlanRef = createRef<HTMLButtonElement>();
    const { rerender } = render(
      <ScanActions onReviewPlan={onReviewPlan} reviewPlanRef={reviewPlanRef} />,
    );
    const button = screen.getByRole('button', { name: 'Review plan' });

    expect(button).toBeEnabled();
    expect(button).toHaveAttribute('type', 'button');
    expect(button).toHaveClass('button', 'button--primary');
    expect(button).toHaveAttribute('aria-haspopup', 'dialog');
    expect(button).toHaveAttribute('aria-expanded', 'false');
    expect(button).not.toHaveAttribute('aria-describedby');
    expect(button.closest('.action-tooltip')).toBeNull();
    expect(reviewPlanRef.current).toBe(button);
    fireEvent.click(button);
    expect(onReviewPlan).toHaveBeenCalledOnce();

    rerender(
      <ScanActions onReviewPlan={onReviewPlan} reviewPlanExpanded reviewPlanRef={reviewPlanRef} />,
    );
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    expect(reviewPlanRef.current).toBe(screen.getByRole('button', { name: 'Review plan' }));
  });

  it('disables Review plan with a passed reason even when a handler is set', () => {
    const onReviewPlan = vi.fn();
    const reviewPlanRef = createRef<HTMLButtonElement>();
    const reason = 'A Scan is already running.';
    render(
      <ScanActions
        onReviewPlan={onReviewPlan}
        reviewPlanDisabledReason={reason}
        reviewPlanRef={reviewPlanRef}
      />,
    );
    const button = screen.getByRole('button', { name: 'Review plan' });
    const reasonId = button.getAttribute('aria-describedby');

    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(button).toBeEnabled();
    expect(button).toHaveAttribute('type', 'button');
    expect(button).toHaveClass('button', 'button--primary');
    expect(reasonId).toBeTruthy();
    expect(document.getElementById(reasonId ?? '')).toHaveTextContent(reason);
    expect(button).toHaveAccessibleDescription(reason);
    expect(button.closest('.action-tooltip')).not.toHaveAttribute('title');
    expect(
      button.closest('.action-tooltip')?.querySelector('.action-tooltip__reason'),
    ).toHaveTextContent(reason);
    expect(reviewPlanRef.current).toBe(button);
    fireEvent.click(button);
    expect(onReviewPlan).not.toHaveBeenCalled();
  });

  it('keeps an unavailable action on the tab order, its reason a rendered element in its wrapper', () => {
    render(<ScanActions />);
    for (const name of ['Rescan', 'Review plan']) {
      const button = screen.getByRole('button', { name });
      button.focus();
      expect(button).toHaveFocus();
      const reason = document.getElementById(button.getAttribute('aria-describedby') ?? '');
      expect(reason).toHaveClass('action-tooltip__reason');
      expect(reason).not.toHaveClass('visually-hidden');
      expect(reason?.parentElement).toBe(button.closest('.action-tooltip'));
    }
  });

  it('gives Review plan no size badge', () => {
    render(<ScanActions />);
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveTextContent(/^Review plan$/);
  });
});
