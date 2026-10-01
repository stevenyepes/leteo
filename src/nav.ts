import type { JSX } from 'react';
import { ArtifactsIcon, type IconProps, OverviewIcon, RunResultsIcon } from './components/icons';

/*
 * The rail's entries. The canvas could not be opened, so this is the minimum
 * list the spec names (OQ3); add the canvas's other rail items here once it is.
 */
export type NavId = 'overview' | 'build-artifacts' | 'run-results';

export interface NavItem {
  id: NavId;
  label: string;
  icon: (props: IconProps) => JSX.Element;
}

export const NAV_ITEMS: readonly NavItem[] = [
  { id: 'overview', label: 'Overview', icon: OverviewIcon },
  { id: 'build-artifacts', label: 'Build artifacts', icon: ArtifactsIcon },
  { id: 'run-results', label: 'Run & results', icon: RunResultsIcon },
];
