import { render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { getAppInfo } from '../lib/appInfo';
import { Overview } from './Overview';
import overviewTsx from './Overview.tsx?raw';

// Spy on the typed wrapper so one test can make it fail; the rest fall through
// to the real wrapper and setup.ts's transport mock.
vi.mock('../lib/appInfo', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../lib/appInfo')>();
  return { ...actual, getAppInfo: vi.fn(actual.getAppInfo) };
});

describe('Overview', () => {
  it('renders the version in the mono font', async () => {
    render(<Overview />);
    const version = await screen.findByText('v0.0.0-test');
    expect(version).toHaveClass('mono');
  });

  it('leaves the version empty when get_app_info fails', async () => {
    vi.mocked(getAppInfo).mockClear().mockRejectedValueOnce(new Error('no backend'));
    render(<Overview />);
    // Wait for the rejection itself to settle, so the assertions see the final state.
    await waitFor(() =>
      expect(vi.mocked(getAppInfo).mock.settledResults[0]?.type).toBe('rejected'),
    );
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByText(/^v/)).not.toBeInTheDocument();
  });

  it('shows empty states and a disabled scan action', async () => {
    render(<Overview />);
    await screen.findByText('v0.0.0-test');
    expect(screen.getAllByText('No scan yet').length).toBeGreaterThan(0);
    expect(screen.getByRole('button', { name: 'Scan' })).toBeDisabled();
  });

  it('holds no sample data: no numbers in its source', () => {
    expect(overviewTsx).not.toBe('');
    // A digit glued to a letter is an identifier such as <h2>, not a value.
    expect(overviewTsx).not.toMatch(/(?<![A-Za-z])\d/);
  });
});
