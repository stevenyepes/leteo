import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import App from './App';

describe('App', () => {
  it('renders the rail with Overview selected', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(rail).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Overview' })).toHaveAttribute(
      'aria-current',
      'page',
    );
  });

  it('shows the empty Volume picker in the rail', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const picker = within(rail).getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveAccessibleName('Volume No Volume detected');
    expect(picker).toBeDisabled();
    expect(picker).toHaveTextContent('No Volume detected');
  });

  it('renders the Overview heading', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
  });

  it('shows the app version once get_app_info resolves', async () => {
    render(<App />);
    expect(await screen.findByText(/0\.0\.0-test/)).toBeInTheDocument();
  });

  it('shows a coming-soon panel for a non-Overview item and returns to Overview', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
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

  it('shows Rescan and Review plan disabled on Overview only', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Review plan' })).toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: 'Build artifacts' }));
    expect(screen.queryByRole('button', { name: 'Rescan' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Review plan' })).not.toBeInTheDocument();
  });

  it('shows a coming-soon panel for System & apps', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    fireEvent.click(screen.getByRole('button', { name: 'System & apps' }));

    expect(screen.getByRole('heading', { name: 'System & apps' })).toBeInTheDocument();
    expect(screen.getByText(/coming soon/i)).toBeInTheDocument();
  });
});
