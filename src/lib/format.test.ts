import { describe, expect, it } from 'vitest';
import { daysSince, formatBytes, formatDaysAgo, formatScanAge, scanAgeSecs } from './format';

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

describe('formatScanAge', () => {
  it('says just now under a minute', () => {
    expect(formatScanAge(0)).toBe('just now');
    expect(formatScanAge(59)).toBe('just now');
  });

  it('counts whole minutes under an hour, singular at one', () => {
    expect(formatScanAge(60)).toBe('1 minute ago');
    expect(formatScanAge(119)).toBe('1 minute ago');
    expect(formatScanAge(120)).toBe('2 minutes ago');
    expect(formatScanAge(3_599)).toBe('59 minutes ago');
  });

  it('counts whole hours under a day, singular at one', () => {
    expect(formatScanAge(3_600)).toBe('1 hour ago');
    expect(formatScanAge(7_200)).toBe('2 hours ago');
    expect(formatScanAge(86_399)).toBe('23 hours ago');
  });

  it('counts whole days from a day upward, singular at one', () => {
    expect(formatScanAge(86_400)).toBe('1 day ago');
    expect(formatScanAge(172_800)).toBe('2 days ago');
  });

  it('clamps a negative age, from a clock moved back, to just now', () => {
    expect(formatScanAge(-30)).toBe('just now');
  });
});

describe('scanAgeSecs', () => {
  it('counts whole seconds from the Scan to now, flooring the milliseconds', () => {
    expect(scanAgeSecs(1_700_000_000, 1_700_000_090_999)).toBe(90);
  });

  it('clamps a Scan stamped in the future, from a clock moved back, to zero', () => {
    expect(scanAgeSecs(1_700_000_100, 1_700_000_000_000)).toBe(0);
  });
});

describe('daysSince', () => {
  it('counts a whole day at exactly one day', () => {
    expect(daysSince(1_700_000_000, 1_700_086_400)).toBe(1);
  });

  it('floors a partial day', () => {
    expect(daysSince(1_700_000_000, 1_700_086_399)).toBe(0);
    expect(daysSince(1_700_000_000, 1_700_259_199)).toBe(2);
  });

  it('clamps a time in the future, from a clock moved back, to zero', () => {
    expect(daysSince(1_700_100_000, 1_700_000_000)).toBe(0);
  });
});

describe('formatDaysAgo', () => {
  it('says today at zero days', () => {
    expect(formatDaysAgo('built', 0)).toBe('built today');
  });

  it('is singular at one day', () => {
    expect(formatDaysAgo('built', 1)).toBe('built 1 day ago');
  });

  it('is plural from two days', () => {
    expect(formatDaysAgo('built', 5)).toBe('built 5 days ago');
  });

  it('clamps a negative count to today', () => {
    expect(formatDaysAgo('built', -3)).toBe('built today');
  });
});
