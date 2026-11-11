import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import type { RunRecord } from '../lib/history';
import { TrendChart } from './TrendChart';

/* Unix seconds for a local wall-clock time, so the expected date holds in any time zone. */
function localSecs(year: number, month: number, day: number, hour = 12, minute = 0) {
  return new Date(year, month - 1, day, hour, minute).getTime() / 1000;
}

/** A Run started at `startedAt`; only its time and its Reconciliation matter to the chart. */
function run(
  startedAt: number,
  gainedBytes: number | null,
  notYetReturnedBytes: number | null = gainedBytes === null ? null : 0,
): RunRecord {
  return {
    schemaVersion: 1,
    id: `${startedAt}-4242-0`,
    startedAt,
    endedAt: startedAt + 60,
    volume: { uuid: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a', fsType: 'btrfs', mountPoint: '/' },
    fingerprint: '66ae756a965e368f',
    plannedSteps: [],
    steps: [],
    reconciliation: {
      deletedBytes: 0,
      movedBytes: 0,
      availBeforeBytes: null,
      availAfterBytes: null,
      gainedBytes,
      notYetReturnedBytes,
      measuredAt: startedAt + 60,
      mayStillBeSettling: false,
      mayBeCompressed: false,
    },
  };
}

const GB = 1_000_000_000;

/* Four Runs: freed with a hatch, not measured, negative with a hatch, freed with none. */
const runs = [
  run(localSecs(2026, 8, 3), 12 * GB, 4 * GB),
  run(localSecs(2026, 8, 10), null),
  run(localSecs(2026, 8, 17), -1_200_000_000, 2 * GB),
  run(localSecs(2026, 10, 5), 88 * GB),
];

function chart(): SVGSVGElement {
  const svg = screen.getByRole('img', { name: /Space freed per Run/ });
  if (!(svg instanceof SVGSVGElement)) throw new Error('the chart is not an <svg>');
  return svg;
}

function descText(svg: SVGSVGElement): string {
  return svg.querySelector('desc')?.textContent ?? '';
}

describe('TrendChart', () => {
  it('is an svg image named by a <title> and described by a <desc>, both inside it', () => {
    render(<TrendChart runs={runs} />);
    const svg = chart();
    const ids = (svg.getAttribute('aria-labelledby') ?? '').split(' ');
    expect(ids).toHaveLength(2);
    const [title, desc] = ids.map((id) => document.getElementById(id));
    expect(title?.tagName).toBe('title');
    expect(desc?.tagName).toBe('desc');
    expect(svg.contains(title ?? null)).toBe(true);
    expect(svg.contains(desc ?? null)).toBe(true);
    expect(title?.textContent).toMatch(/Space freed per Run/);
  });

  it('describes every drawn Run by date and amount, and ends with the total', () => {
    render(<TrendChart runs={runs} />);
    const desc = descText(chart());
    expect(desc).toContain('3 Aug 2026 +12 GB');
    expect(desc).toContain('10 Aug 2026 not measured');
    expect(desc).toContain('17 Aug 2026 −1.2 GB');
    expect(desc).toContain('5 Oct 2026 +88 GB');
    expect(desc).not.toMatch(/10 Aug 2026 \+?0/);
    expect(desc).toMatch(/Total freed \+99 GB\.$/);
  });

  it('draws one freed bar and one hatched segment per Run that has them', () => {
    render(<TrendChart runs={runs} />);
    const svg = chart();
    expect(svg.querySelectorAll('.trend__bar--freed')).toHaveLength(2);
    expect(svg.querySelectorAll('.trend__bar--not-measured')).toHaveLength(1);
    const hatched = svg.querySelectorAll('.trend__bar--not-yet');
    expect(hatched).toHaveLength(2);
    for (const segment of hatched) {
      const id = /^url\(#([\w-]+)\)$/.exec(segment.getAttribute('fill') ?? '')?.[1];
      expect(id).toBeTruthy();
      expect(svg.querySelector(`pattern[id="${id}"]`)).not.toBeNull();
    }
  });

  it('gives every bar a <title>', () => {
    render(<TrendChart runs={runs} />);
    const titles = [...chart().querySelectorAll('.trend__run > title')].map((t) => t.textContent);
    expect(titles).toEqual([
      '3 Aug 2026: +12 GB freed, 4.0 GB not yet returned',
      '10 Aug 2026: not measured',
      '17 Aug 2026: −1.2 GB freed, 2.0 GB not yet returned',
      '5 Oct 2026: +88 GB freed',
    ]);
  });

  it.each([
    [[run(localSecs(2026, 10, 5), 88 * GB)], '+88 GB'],
    [[run(localSecs(2026, 10, 5), -1_200_000_000)], '−1.2 GB'],
    [[run(localSecs(2026, 10, 5), null)], 'not measured'],
  ])('labels the newest Run directly', (input, label) => {
    render(<TrendChart runs={input} />);
    expect(chart().querySelector('.trend__latest')?.textContent).toBe(label);
  });

  it('draws gridlines with tick labels', () => {
    render(<TrendChart runs={runs} />);
    const svg = chart();
    const labels = [...svg.querySelectorAll('.trend__tick-label')].map((t) => t.textContent);
    expect(labels[0]).toBe('0 B');
    expect(labels.length).toBeGreaterThan(1);
    expect(svg.querySelectorAll('line.trend__grid')).toHaveLength(labels.length);
  });

  it('draws only the newest 12 of 13 Runs and says so', () => {
    const many = Array.from({ length: 13 }, (_, i) => run(localSecs(2026, 1, i + 1), (i + 1) * GB));
    render(<TrendChart runs={many} />);
    const svg = chart();
    expect(svg.querySelectorAll('.trend__run')).toHaveLength(12);
    expect(svg.querySelectorAll('.trend__bar--freed')).toHaveLength(12);
    const desc = descText(svg);
    expect(desc).toContain('last 12 of 13 Runs');
    expect(desc).not.toMatch(/\b1 Jan 2026/);
    expect(desc).toContain('13 Jan 2026');
  });

  it.each([
    ['mixed', runs],
    ['all zero', [run(localSecs(2026, 8, 3), 0), run(localSecs(2026, 8, 10), 0, 0)]],
    ['all not measured', [run(localSecs(2026, 8, 3), null), run(localSecs(2026, 8, 10), null)]],
    ['empty', []],
  ])('writes no NaN or Infinity into any attribute (%s)', (_, input) => {
    render(<TrendChart runs={input} />);
    const svg = chart();
    for (const element of [svg, ...svg.querySelectorAll('*')]) {
      for (const { name, value } of element.attributes) {
        expect(value, `${element.tagName} ${name}`).not.toMatch(/NaN|Infinity/);
      }
    }
  });
});
