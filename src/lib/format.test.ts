import { describe, expect, it } from 'vitest';
import { formatBytes } from './format';

describe('formatBytes', () => {
  it('shows bytes as an integer, with no decimal even below 10', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(5)).toBe('5 B');
    expect(formatBytes(999)).toBe('999 B');
  });

  it('uses SI base 1000 and one decimal below 10', () => {
    expect(formatBytes(1_000)).toBe('1.0 kB');
    expect(formatBytes(1_500)).toBe('1.5 kB');
    expect(formatBytes(1_900_000_000_000)).toBe('1.9 TB');
  });

  it('shows an integer from 10 upward', () => {
    expect(formatBytes(10_000_000)).toBe('10 MB');
    expect(formatBytes(812_000_000_000)).toBe('812 GB');
  });

  it('reaches PB', () => {
    expect(formatBytes(2_500_000_000_000_000)).toBe('2.5 PB');
    expect(formatBytes(9_000_000_000_000_000)).toBe('9.0 PB');
  });

  it('stays in PB past 1000 PB', () => {
    expect(formatBytes(1_200_000_000_000_000_000)).toBe('1200 PB');
  });

  it('carries a value that rounds up to the next precision or unit', () => {
    expect(formatBytes(9_960)).toBe('10 kB');
    expect(formatBytes(999_600)).toBe('1.0 MB');
  });
});
