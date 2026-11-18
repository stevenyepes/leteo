import type { JSX } from 'react';
import {
  ArtifactsIcon,
  ContainersIcon,
  HistoryIcon,
  type IconProps,
  LargeFilesIcon,
  OverviewIcon,
  PackageCachesIcon,
  SnapshotsIcon,
  SystemAppsIcon,
} from './components/icons';

/*
 * The rail's entries, in canvas order. System & apps is an eighth entry the
 * canvas does not draw; it sits before History.
 */
export type NavId =
  | 'overview'
  | 'build-artifacts'
  | 'package-caches'
  | 'containers'
  | 'snapshots'
  | 'large-files'
  | 'system-apps'
  | 'history';

export interface NavItem {
  id: NavId;
  label: string;
  icon: (props: IconProps) => JSX.Element;
}

export const NAV_ITEMS: readonly NavItem[] = [
  { id: 'overview', label: 'Overview', icon: OverviewIcon },
  { id: 'build-artifacts', label: 'Build artifacts', icon: ArtifactsIcon },
  { id: 'package-caches', label: 'Package caches', icon: PackageCachesIcon },
  { id: 'containers', label: 'Containers', icon: ContainersIcon },
  { id: 'snapshots', label: 'Snapshots', icon: SnapshotsIcon },
  { id: 'large-files', label: 'Large files & games', icon: LargeFilesIcon },
  { id: 'system-apps', label: 'System & apps', icon: SystemAppsIcon },
  { id: 'history', label: 'History', icon: HistoryIcon },
];
