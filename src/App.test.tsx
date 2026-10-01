import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import App from './App';

describe('App', () => {
  it('renders the rail with Overview selected', () => {
    render(<App />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(rail).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Overview' })).toHaveAttribute(
      'aria-current',
      'page',
    );
  });

  it('renders the Overview heading', () => {
    render(<App />);
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
  });

  it('shows the app version once get_app_info resolves', async () => {
    render(<App />);
    expect(await screen.findByText(/0\.0\.0-test/)).toBeInTheDocument();
  });

  it('shows a coming-soon panel for a non-Overview item and returns to Overview', () => {
    render(<App />);
    const artifacts = screen.getByRole('button', { name: 'Build artifacts' });
    fireEvent.click(artifacts);

    expect(screen.getByRole('heading', { name: 'Build artifacts' })).toBeInTheDocument();
    expect(screen.getByText(/coming soon/i)).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Overview' })).not.toBeInTheDocument();
    expect(artifacts).toHaveAttribute('aria-current', 'page');
    expect(screen.getByRole('button', { name: 'Overview' })).not.toHaveAttribute('aria-current');

    fireEvent.click(screen.getByRole('button', { name: 'Overview' }));
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });
});
