import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { type VolumeOption, VolumePicker } from './VolumePicker';

const OPTIONS: readonly VolumeOption[] = [
  { id: 'first', label: 'First option', detail: 'First detail' },
  { id: 'second', label: 'Second option', detail: 'Second detail' },
];

function statusDot(container: HTMLElement): Element | null {
  return container.querySelector('.volume-picker__dot');
}

describe('VolumePicker', () => {
  it('renders a disabled Volume button reading "No Volume detected" when empty', () => {
    const { container } = render(<VolumePicker volumes={[]} />);
    const picker = screen.getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveAttribute('type', 'button');
    expect(picker).toBeDisabled();
    expect(picker).toHaveTextContent('No Volume detected');
    expect(statusDot(container)).toBeNull();
  });

  it('shows the selected option with its detail, and not the others', () => {
    const { container } = render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    const picker = screen.getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveTextContent('Second option');
    expect(picker).toHaveTextContent('Second detail');
    expect(picker).not.toHaveTextContent('First option');
    expect(picker).not.toHaveTextContent('First detail');
    expect(picker).not.toHaveTextContent('No Volume detected');
    expect(statusDot(container)).not.toBeNull();
  });

  it('falls back to the first option when selectedId is unknown or absent', () => {
    const { rerender } = render(<VolumePicker volumes={OPTIONS} selectedId="missing" />);
    expect(screen.getByRole('button', { name: /^Volume\b/ })).toHaveTextContent('First option');

    rerender(<VolumePicker volumes={OPTIONS} />);
    const picker = screen.getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveTextContent('First option');
    expect(picker).not.toHaveTextContent('Second option');
  });

  it('renders no detail line when the option has none', () => {
    const { container } = render(<VolumePicker volumes={[{ id: 'bare', label: 'Bare option' }]} />);
    expect(screen.getByRole('button', { name: /^Volume\b/ })).toHaveTextContent('Bare option');
    expect(container.querySelector('.volume-picker__detail')).toBeNull();
  });

  it('is disabled when given options, since there is no menu yet', () => {
    render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    expect(screen.getByRole('button', { name: /^Volume\b/ })).toBeDisabled();
  });

  it('names itself from labelId plus the shown text, when empty', () => {
    render(
      <>
        <span id="volume-label">Volume</span>
        <VolumePicker volumes={[]} labelId="volume-label" />
      </>,
    );
    const picker = screen.getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveAccessibleName('Volume No Volume detected');
    expect(picker.getAttribute('aria-labelledby')).toMatch(/^volume-label \S+$/);
    expect(picker).not.toHaveAttribute('aria-label');
  });

  it('names itself from labelId plus the shown option', () => {
    render(
      <>
        <span id="volume-label">Volume</span>
        <VolumePicker volumes={OPTIONS} selectedId="second" labelId="volume-label" />
      </>,
    );
    const picker = screen.getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveAccessibleName(/^Volume Second option/);
    expect(picker).toHaveAccessibleName(/Second detail$/);
    expect(picker).not.toHaveAccessibleName(/First option/);
  });

  it('names itself "Volume" plus the shown text without a labelId', () => {
    const { rerender } = render(<VolumePicker volumes={[]} />);
    expect(screen.getByRole('button')).toHaveAccessibleName('Volume No Volume detected');

    rerender(<VolumePicker volumes={OPTIONS} />);
    expect(screen.getByRole('button')).toHaveAccessibleName(/^Volume First option/);
    expect(screen.getByRole('button')).not.toHaveAttribute('aria-label');
  });
});
