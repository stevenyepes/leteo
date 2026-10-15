const UNITS = ['B', 'kB', 'MB', 'GB', 'TB', 'PB'] as const;

/** Seconds in one day, the unit Item ages are counted in. */
export const SECS_PER_DAY = 86_400;

/**
 * A byte count in SI units (base 1000), as the canvas shows sizes: one decimal
 * below 10, an integer otherwise, and bytes always as an integer.
 * `1_900_000_000_000` gives `1.9 TB`; `812_000_000_000` gives `812 GB`.
 */
export function formatBytes(n: number): string {
  let unit = 0;
  let value = n;
  // Compare the rounded value so 999_600 carries to `1.0 MB`, not `1000 kB`.
  while (unit < UNITS.length - 1 && Math.round(value) >= 1000) {
    value /= 1000;
    unit += 1;
  }
  const oneDecimal = value.toFixed(1);
  const shown = unit > 0 && Number(oneDecimal) < 10 ? oneDecimal : String(Math.round(value));
  return `${shown} ${UNITS[unit]}`;
}

/**
 * How long ago a Scan ran, as the age phrase the Overview prefixes with `Scanned `.
 * Counts are floored and singular at one: `3 hours ago`, `1 day ago`; under a minute
 * gives `just now`. A negative age (the clock moved back) clamps to `just now`.
 */
export function formatScanAge(ageSecs: number): string {
  const secs = Math.max(0, ageSecs);
  if (secs < 60) return 'just now';
  const [count, unit] =
    secs < 3_600
      ? [Math.floor(secs / 60), 'minute']
      : secs < 86_400
        ? [Math.floor(secs / 3_600), 'hour']
        : [Math.floor(secs / 86_400), 'day'];
  return `${count} ${unit}${count === 1 ? '' : 's'} ago`;
}

/**
 * Whole seconds from a Scan's `scannedAt` (seconds since the epoch) to `nowMs`
 * (milliseconds, `Date.now()` by default). A Scan stamped in the future clamps to 0.
 */
export function scanAgeSecs(scannedAt: number, nowMs: number = Date.now()): number {
  return Math.max(0, Math.floor(nowMs / 1000) - scannedAt);
}

/**
 * Whole days from `atSecs` to `nowSecs`, both Unix seconds, floored.
 * A time in the future (the clock moved back) clamps to 0.
 */
export function daysSince(atSecs: number, nowSecs: number): number {
  return Math.max(0, Math.floor((nowSecs - atSecs) / SECS_PER_DAY));
}

/**
 * An age in whole days after `verb`: `built today`, `built 1 day ago`, `built 5 days ago`.
 * A negative count clamps to today.
 */
export function formatDaysAgo(verb: string, days: number): string {
  if (days <= 0) return `${verb} today`;
  return `${verb} ${days} day${days === 1 ? '' : 's'} ago`;
}

/**
 * A time as local `YYYY-MM-DD HH:MM`, zero-padded, from Unix seconds.
 * Seconds are dropped, not rounded.
 */
export function formatDate(secs: number): string {
  const d = new Date(secs * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/**
 * An IPC rejection as a sentence: the backend's lower-case error, capitalised.
 * A string is used as is, an `Error` gives its message, anything else is stringified.
 */
export function messageOf(reason: unknown): string {
  const text =
    typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : String(reason);
  return /^\p{Ll}/u.test(text) ? text.charAt(0).toUpperCase() + text.slice(1) : text;
}
