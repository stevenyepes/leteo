import type { JSX, ReactNode } from 'react';

/*
 * Inline SVG icons. Every stroke and fill is currentColor, so an icon takes its
 * colour from the surrounding text and the stylesheet decides it through tokens.
 * They are decorative: the label next to them carries the meaning.
 *
 * Paths, the 16px size and the stroke width of 2 are copied from the design
 * canvas (see docs/design/), except where a comment says an icon is original.
 */

export interface IconProps {
  size?: number;
  className?: string;
}

function Svg({ size = 16, className, children }: IconProps & { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      className={className}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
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
      <rect x="3" y="3" width="7" height="9" rx="1" />
      <rect x="14" y="3" width="7" height="5" rx="1" />
      <rect x="14" y="12" width="7" height="9" rx="1" />
      <rect x="3" y="16" width="7" height="5" rx="1" />
    </Svg>
  );
}

/** Build artifacts: code chevrons. */
export function ArtifactsIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="m16 18 6-6-6-6" />
      <path d="m8 6-6 6 6 6" />
    </Svg>
  );
}

/** Package caches: a package box. */
export function PackageCachesIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M21 8 12 3 3 8v8l9 5 9-5z" />
      <path d="m3 8 9 5 9-5" />
      <path d="M12 13v8" />
    </Svg>
  );
}

/** Containers: a case with a handle. */
export function ContainersIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <rect x="2" y="7" width="20" height="13" rx="2" />
      <path d="M6 7V4h12v3" />
    </Svg>
  );
}

/** Snapshots: a clock face. */
export function SnapshotsIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7v5l3 2" />
    </Svg>
  );
}

/** Large files & games: a gamepad. */
export function LargeFilesIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <rect x="2" y="6" width="20" height="12" rx="3" />
      <path d="M6 12h4M8 10v4" />
      <circle cx="16" cy="11" r="1" />
      <circle cx="18" cy="13" r="1" />
    </Svg>
  );
}

/**
 * System & apps: a gear. Original — the canvas does not draw this entry — kept
 * on the same 24-unit grid and stroke as the others.
 */
export function SystemAppsIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <circle cx="12" cy="12" r="3" />
      <path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9 7 7M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1" />
    </Svg>
  );
}

/** History: a pulse line. */
export function HistoryIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M3 12h4l3-8 4 16 3-8h4" />
    </Svg>
  );
}

/** Settings: three sliders. Drawn in the in-repo Settings artboard (Departure 13). */
export function SlidersIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M4 6h9" />
      <path d="M17 6h3" />
      <circle cx="15" cy="6" r="2" />
      <path d="M4 12h3" />
      <path d="M11 12h9" />
      <circle cx="9" cy="12" r="2" />
      <path d="M4 18h11" />
      <path d="M19 18h1" />
      <circle cx="17" cy="18" r="2" />
    </Svg>
  );
}

/** Rescan: a rotating arrow. */
export function RescanIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M21 12a9 9 0 1 1-3-6.7L21 8" />
      <path d="M21 3v5h-5" />
    </Svg>
  );
}

/** Selected Category: a check inside the toggle. */
export function CheckIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M20 6 9 17l-5-5" />
    </Svg>
  );
}

/** Snapper warning: a triangle with an exclamation mark. */
export function WarningIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M12 9v4" />
      <path d="M12 17h.01" />
      <path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z" />
    </Svg>
  );
}

/** Opens a picker: chevrons pointing up and down. */
export function ChevronsUpDownIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="m7 15 5 5 5-5" />
      <path d="m7 9 5-5 5 5" />
    </Svg>
  );
}

/** Encrypted (LUKS) Volume: a padlock. */
export function LockIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <rect x="4" y="11" width="16" height="10" rx="2" />
      <path d="M8 11V7a4 4 0 0 1 8 0v4" />
    </Svg>
  );
}

/** Closes the review sheet. */
export function CloseIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M18 6 6 18" />
      <path d="m6 6 12 12" />
    </Svg>
  );
}

/** Remove a list entry, or an error: a cross. */
export function CrossIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M18 6 6 18" />
      <path d="m6 6 12 12" />
    </Svg>
  );
}

/**
 * Expands a History row: a chevron pointing right, turned down by its open class.
 * The history artboard draws it pointing down, open; this is that path turned a quarter.
 */
export function ChevronIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="m9 18 6-6-6-6" />
    </Svg>
  );
}

/** Review and dry-run hints. */
export function InfoIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 16v-4" />
      <path d="M12 8h.01" />
    </Svg>
  );
}

/** Skipped Step: skip forward. Drawn in the in-repo run-states artboard. */
export function SkipIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="m5 5 10 7-10 7z" />
      <path d="M19 5v14" />
    </Svg>
  );
}

/** Step that never started, or a missing Step: a dash. Drawn in the in-repo run-states artboard. */
export function DashIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M6 12h12" />
    </Svg>
  );
}

/** Step held because a process is in its path (in use): pause. Drawn in the in-repo run-states artboard. */
export function PauseIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M10 8v8" />
      <path d="M14 8v8" />
    </Svg>
  );
}

/** Protected Step: a shield. */
export function ShieldIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <path d="M12 2 4 5v6c0 5 3.4 9.3 8 11 4.6-1.7 8-6 8-11V5z" />
    </Svg>
  );
}

/** Step the user stopped: a stop square. Drawn in the in-repo run-states artboard. */
export function StopIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <rect x="6" y="6" width="12" height="12" rx="1" />
    </Svg>
  );
}

/** Changed since the Scan: an alert in a circle. Original on the artboard grid. */
export function ChangedIcon(props: IconProps): JSX.Element {
  return (
    <Svg {...props}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 8v4" />
      <path d="M12 16h.01" />
    </Svg>
  );
}
