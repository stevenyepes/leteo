import { formatBytes } from '../lib/format';
import type { RunRecord } from '../lib/history';

/** The trend draws at most this many Runs, the newest ones. */
export const TREND_MAX_RUNS = 12;

/** The chart's viewBox, in SVG user units, as the History artboard draws it. */
export const TREND_WIDTH = 700;
export const TREND_HEIGHT = 176;

const PLOT_LEFT = 44;
const PLOT_RIGHT = 692;
const PLOT_TOP = 12;
const BASELINE = 150;
const BAR_WIDTH = 26;
/** How far above a bar's top its direct label sits. */
const LABEL_GAP = 6;

const MONTHS = [
  'Jan',
  'Feb',
  'Mar',
  'Apr',
  'May',
  'Jun',
  'Jul',
  'Aug',
  'Sep',
  'Oct',
  'Nov',
  'Dec',
] as const;

/** One drawn Run. Heights are in user units; a y is the segment's top edge. */
export interface TrendBar {
  run: RunRecord;
  x: number;
  width: number;
  /** Zero when the Run freed nothing, freed a negative amount, or was not measured. */
  freedY: number;
  freedHeight: number;
  /** Stacked on the freed segment, or rising from the baseline when that is empty. */
  notYetReturnedY: number;
  notYetReturnedHeight: number;
  kind: 'measured' | 'not-measured';
  /** The bar's `<title>`. */
  title: string;
}

/** One y-axis gridline. */
export interface TrendTick {
  value: number;
  label: string;
  y: number;
}

/** The direct label on the newest drawn Run. */
export interface TrendLabel {
  text: string;
  x: number;
  y: number;
}

export interface Trend {
  width: number;
  height: number;
  plotLeft: number;
  plotRight: number;
  /** The y of the zero line; every bar stands on it. */
  baseline: number;
  /** Oldest → newest. */
  bars: TrendBar[];
  /** From 0 upward. */
  ticks: TrendTick[];
  latestLabel: TrendLabel | null;
  /** The sum of every Run's measured `gainedBytes`, drawn or not, negatives included. */
  totalFreedBytes: number;
  /** How many drawn Runs were not measured. */
  notMeasuredCount: number;
  /** How many Runs are drawn, and how many there are. */
  drawn: number;
  of: number;
  /** The chart's `<desc>`: every drawn Run's date and freed amount, then the total. */
  desc: string;
}

/** A date as `D Mon YYYY` in local time: `3 Aug 2026`. */
export function shortDate(secs: number): string {
  const date = new Date(secs * 1000);
  return `${date.getDate()} ${MONTHS[date.getMonth()]} ${date.getFullYear()}`;
}

/** A byte count with its sign, as the History table shows freed space: `+88 GB`, `−1.2 GB`. */
export function signedBytes(bytes: number): string {
  return `${bytes >= 0 ? '+' : '−'}${formatBytes(Math.abs(bytes))}`;
}

/* One decimal is finer than a pixel, and keeps the SVG attributes short. */
function round(n: number): number {
  return Math.round(n * 10) / 10;
}

/*
 * The y-axis step: the smallest 1, 2 or 5 × 10^k that splits `max` into at most three
 * intervals, and never under one byte, so no two tick labels round to the same text.
 */
function tickStep(max: number): number {
  const raw = max / 3;
  const pow = 10 ** Math.floor(Math.log10(raw));
  const mantissa = [1, 2, 5, 10].find((m) => m * pow >= raw) ?? 10;
  return Math.max(1, mantissa * pow);
}

/* What a bar stands for above the baseline: a negative freed amount draws no freed segment. */
function stackedBytes(run: RunRecord): number {
  const { gainedBytes, notYetReturnedBytes } = run.reconciliation;
  if (gainedBytes === null) return 0;
  return Math.max(0, gainedBytes) + Math.max(0, notYetReturnedBytes ?? 0);
}

function describeRun(run: RunRecord, date: string): { title: string; desc: string } {
  const { gainedBytes, notYetReturnedBytes } = run.reconciliation;
  if (gainedBytes === null) return { title: `${date}: not measured`, desc: `${date} not measured` };
  const freed = signedBytes(gainedBytes);
  const pending =
    notYetReturnedBytes !== null && notYetReturnedBytes > 0
      ? formatBytes(notYetReturnedBytes)
      : null;
  return {
    title: `${date}: ${freed} freed${pending === null ? '' : `, ${pending} not yet returned`}`,
    desc: `${date} ${freed}${pending === null ? '' : ` (${pending} not yet returned)`}`,
  };
}

/**
 * The trend chart of space freed per Run: the newest `TREND_MAX_RUNS` Runs, in any input
 * order, drawn oldest → newest, with the y-axis, the newest Run's direct label, the total
 * freed over every Run and the accessible summary.
 */
export function trendOf(runs: RunRecord[]): Trend {
  const sorted = [...runs].sort((a, b) => a.startedAt - b.startedAt);
  const shown = sorted.slice(-TREND_MAX_RUNS);

  const max = Math.max(0, ...shown.map(stackedBytes));
  const step = max > 0 ? tickStep(max) : 0;
  const intervals = max > 0 ? Math.ceil(max / step) : 0;
  const top = intervals * step;
  const scale = top > 0 ? (BASELINE - PLOT_TOP) / top : 0;
  const ticks: TrendTick[] = [];
  for (let i = 0; i <= intervals; i += 1) {
    ticks.push({
      value: i * step,
      label: formatBytes(i * step),
      y: round(BASELINE - i * step * scale),
    });
  }

  const slot = (PLOT_RIGHT - PLOT_LEFT) / Math.max(1, shown.length);
  const width = Math.min(BAR_WIDTH, slot);
  const descs: string[] = [];
  const bars = shown.map((run, i): TrendBar => {
    const { gainedBytes, notYetReturnedBytes } = run.reconciliation;
    const measured = gainedBytes !== null;
    const freedHeight = measured ? round(Math.max(0, gainedBytes) * scale) : 0;
    const pendingHeight = measured ? round(Math.max(0, notYetReturnedBytes ?? 0) * scale) : 0;
    const freedY = round(BASELINE - freedHeight);
    const text = describeRun(run, shortDate(run.startedAt));
    descs.push(text.desc);
    return {
      run,
      x: round(PLOT_LEFT + slot * i + (slot - width) / 2),
      width: round(width),
      freedY,
      freedHeight,
      notYetReturnedY: round(freedY - pendingHeight),
      notYetReturnedHeight: pendingHeight,
      kind: measured ? 'measured' : 'not-measured',
      title: text.title,
    };
  });

  const newest = bars[bars.length - 1] as TrendBar | undefined;
  const newestGained = newest?.run.reconciliation.gainedBytes ?? null;
  const latestLabel: TrendLabel | null =
    newest === undefined
      ? null
      : {
          text: newestGained === null ? 'not measured' : signedBytes(newestGained),
          x: round(newest.x + newest.width / 2),
          y: round(Math.min(newest.freedY, newest.notYetReturnedY) - LABEL_GAP),
        };

  const totalFreedBytes = runs.reduce((sum, run) => sum + (run.reconciliation.gainedBytes ?? 0), 0);
  const notMeasuredCount = bars.filter((bar) => bar.kind === 'not-measured').length;
  const total = `Total freed ${signedBytes(totalFreedBytes)}.`;
  let desc: string;
  if (bars.length === 0) {
    desc = `No Runs yet. ${total}`;
  } else {
    const head =
      runs.length > bars.length
        ? `Space freed in the last ${bars.length} of ${runs.length} Runs`
        : `Space freed in ${bars.length} Run${bars.length === 1 ? '' : 's'}`;
    const missing = notMeasuredCount > 0 ? ` ${notMeasuredCount} not measured.` : '';
    desc = `${head}: ${descs.join(', ')}.${missing} ${total}`;
  }

  return {
    width: TREND_WIDTH,
    height: TREND_HEIGHT,
    plotLeft: PLOT_LEFT,
    plotRight: PLOT_RIGHT,
    baseline: BASELINE,
    bars,
    ticks,
    latestLabel,
    totalFreedBytes,
    notMeasuredCount,
    drawn: bars.length,
    of: runs.length,
    desc,
  };
}
