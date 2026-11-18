import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { ChangedIcon, CloseIcon, DashIcon, InfoIcon, PauseIcon, ShieldIcon } from './icons';

describe('review sheet glyphs', () => {
  it.each([
    [CloseIcon, 'M18 6 6 18'],
    [InfoIcon, 'M12 16v-4'],
    [DashIcon, 'M6 12h12'],
    [PauseIcon, 'M10 8v8'],
    [ShieldIcon, 'M12 2 4 5v6c0 5 3.4 9.3 8 11 4.6-1.7 8-6 8-11V5z'],
    [ChangedIcon, 'M12 8v4'],
  ])('renders an inline SVG with the expected path', (Icon, path) => {
    const { container } = render(<Icon size={13} className="result-icon" />);
    const svg = container.querySelector('svg');
    expect(svg).toHaveAttribute('width', '13');
    expect(svg).toHaveAttribute('height', '13');
    expect(svg).toHaveAttribute('class', 'result-icon');
    expect(svg).toHaveAttribute('stroke', 'currentColor');
    expect(svg).toHaveAttribute('aria-hidden', 'true');
    expect(svg?.querySelector(`path[d="${path}"]`)).not.toBeNull();
  });
});
