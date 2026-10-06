const UNITS = ['B', 'kB', 'MB', 'GB', 'TB', 'PB'] as const;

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
