import type { JSX, ReactNode } from 'react';

/*
 * Inline SVG icons. Every stroke and fill is currentColor, so an icon takes its
 * colour from the surrounding text and the stylesheet decides it through tokens.
 * They are decorative: the label next to them carries the meaning.
 */

export interface IconProps {
  size?: number;
  className?: string;
}

function Svg({ size = 18, className, children }: IconProps & { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      className={className}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

/** Brand mark: three river currents. */
export function BrandMark(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M3 7c3-2.5 6-2.5 9 0s6 2.5 9 0" />
      <path d="M3 12c3-2.5 6-2.5 9 0s6 2.5 9 0" />
      <path d="M3 17c3-2.5 6-2.5 9 0s6 2.5 9 0" />
    </Svg>
  );
}

/** Overview: a dashboard of four tiles. */
export function OverviewIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <rect x="3.5" y="3.5" width="7" height="9" rx="1.5" />
      <rect x="13.5" y="3.5" width="7" height="5" rx="1.5" />
      <rect x="13.5" y="11.5" width="7" height="9" rx="1.5" />
      <rect x="3.5" y="15.5" width="7" height="5" rx="1.5" />
    </Svg>
  );
}

/** Build artifacts: a package box. */
export function ArtifactsIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M12 3 20 7.5v9L12 21l-8-4.5v-9L12 3Z" />
      <path d="M4 7.5 12 12l8-4.5" />
      <path d="M12 12v9" />
    </Svg>
  );
}

/** Run & results: a play triangle beside result lines. */
export function RunResultsIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M4 5.5v7l5.5-3.5L4 5.5Z" />
      <path d="M13 7h7" />
      <path d="M13 12h7" />
      <path d="M4 17h16" />
    </Svg>
  );
}
