import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { NAV_ITEMS } from '../nav';
import iconsTsx from './icons.tsx?raw';
import { Rail } from './Rail';

describe('NAV_ITEMS', () => {
  it('lists Overview, Build artifacts and Run & results in order', () => {
    expect(NAV_ITEMS.map(({ id, label }) => [id, label])).toEqual([
      ['overview', 'Overview'],
      ['build-artifacts', 'Build artifacts'],
      ['run-results', 'Run & results'],
    ]);
  });
});

describe('Rail', () => {
  it('renders one button per nav item, with the brand wordmark', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(rail).toHaveTextContent('Leteo');
    for (const { label } of NAV_ITEMS) {
      expect(screen.getByRole('button', { name: label })).toHaveAttribute('type', 'button');
    }
  });

  it('marks only the active item with aria-current="page"', () => {
    render(<Rail active="run-results" onSelect={() => {}} />);
    expect(screen.getByRole('button', { name: 'Run & results' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    for (const label of ['Overview', 'Build artifacts']) {
      expect(screen.getByRole('button', { name: label })).not.toHaveAttribute('aria-current');
    }
  });

  it('reports the clicked item through onSelect', () => {
    const onSelect = vi.fn();
    render(<Rail active="overview" onSelect={onSelect} />);
    fireEvent.click(screen.getByRole('button', { name: 'Build artifacts' }));
    expect(onSelect).toHaveBeenCalledWith('build-artifacts');
  });

  it('draws every icon as a decorative inline svg', () => {
    const { container } = render(<Rail active="overview" onSelect={() => {}} />);
    const svgs = container.querySelectorAll('svg');
    // One brand mark plus one icon per nav item.
    expect(svgs).toHaveLength(NAV_ITEMS.length + 1);
    for (const svg of svgs) {
      expect(svg).toHaveAttribute('aria-hidden', 'true');
    }
  });
});

describe('icons.tsx', () => {
  it('paints with currentColor only', () => {
    expect(iconsTsx).toContain('currentColor');
    const paints = iconsTsx.match(/\b(?:stroke|fill)="([^"]*)"/g) ?? [];
    expect(paints.length).toBeGreaterThan(0);
    for (const paint of paints) {
      expect(paint).toMatch(/="(?:currentColor|none)"$/);
    }
  });
});
