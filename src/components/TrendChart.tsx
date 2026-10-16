import { useId } from 'react';
import type { RunRecord } from '../lib/history';
import { trendOf } from '../state/trend';

/* A tick label sits this far left of the plot and this far below its gridline, as drawn. */
const TICK_LABEL_DX = -8;
const TICK_LABEL_DY = 4;
/* The not-measured marker's thickness, hanging under the zero line. */
const MARKER_HEIGHT = 2;

/**
 * Space freed per Run, newest Runs last, as inline SVG: emerald freed bars with the
 * not-yet-returned part stacked on top in the amber hatch, a slate marker for a Run that
 * was not measured, and a direct label on the newest Run. Every number comes from
 * `trendOf`; colour comes only from the `.trend__…` classes.
 */
export function TrendChart({ runs }: { runs: RunRecord[] }) {
  const titleId = useId();
  const descId = useId();
  // useId's colons and guillemets are not valid inside `url(#…)`.
  const patternId = useId().replace(/[^\w-]/g, '');
  const trend = trendOf(runs);

  return (
    <svg
      className="trend"
      role="img"
      aria-labelledby={`${titleId} ${descId}`}
      viewBox={`0 0 ${trend.width} ${trend.height}`}
    >
      <title id={titleId}>Space freed per Run</title>
      <desc id={descId}>{trend.desc}</desc>
      <defs>
        <pattern
          id={patternId}
          width="6"
          height="6"
          patternUnits="userSpaceOnUse"
          patternTransform="rotate(135)"
        >
          <rect className="trend__hatch-ground" width="6" height="6" />
          <rect className="trend__hatch-stripe" width="3" height="6" />
        </pattern>
      </defs>
      {trend.ticks.map((tick) => (
        <g key={tick.value}>
          <line
            className={`trend__grid${tick.value === 0 ? ' trend__grid--zero' : ''}`}
            x1={trend.plotLeft}
            x2={trend.plotRight}
            y1={tick.y}
            y2={tick.y}
          />
          <text
            className="trend__tick-label"
            x={trend.plotLeft}
            y={tick.y}
            dx={TICK_LABEL_DX}
            dy={TICK_LABEL_DY}
          >
            {tick.label}
          </text>
        </g>
      ))}
      {trend.bars.map((bar) => {
        const { gainedBytes, notYetReturnedBytes } = bar.run.reconciliation;
        /* Ids can repeat on disk, as in the Runs table, so the bar's slot keys it instead. */
        return (
          <g key={bar.x} className="trend__run">
            <title>{bar.title}</title>
            {bar.kind === 'not-measured' ? (
              <rect
                className="trend__bar trend__bar--not-measured"
                x={bar.x}
                y={trend.baseline}
                width={bar.width}
                height={MARKER_HEIGHT}
              />
            ) : null}
            {gainedBytes !== null && gainedBytes > 0 ? (
              <rect
                className="trend__bar trend__bar--freed"
                x={bar.x}
                y={bar.freedY}
                width={bar.width}
                height={bar.freedHeight}
                rx="2"
              />
            ) : null}
            {gainedBytes !== null && notYetReturnedBytes !== null && notYetReturnedBytes > 0 ? (
              <rect
                className="trend__bar trend__bar--not-yet"
                x={bar.x}
                y={bar.notYetReturnedY}
                width={bar.width}
                height={bar.notYetReturnedHeight}
                rx="2"
                fill={`url(#${patternId})`}
              />
            ) : null}
          </g>
        );
      })}
      {trend.latestLabel === null ? null : (
        <text className="trend__latest" x={trend.latestLabel.x} y={trend.latestLabel.y}>
          {trend.latestLabel.text}
        </text>
      )}
    </svg>
  );
}
