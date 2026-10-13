import type { ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge } from './CategoryTable';
import type { VolumeOption } from './VolumePicker';

interface PackageCachesProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

const RUSTUP_REASON =
  'Leteo cannot run rustup toolchain uninstall yet, so this toolchain cannot be selected.';

// The tool's own label; emerald when the cache regenerates, amber when it is the user's call.
function badgeFor(item: ScanItem): CategoryBadge {
  return { label: item.label, tone: item.safety === 'regenerates' ? 'emerald' : 'amber' };
}

function toolOf(item: ScanItem): string {
  return item.label;
}

// rustup is not yet a program a Plan may run, so a toolchain is shown but not offered.
function unavailableReasonFor(item: ScanItem): string | null {
  return item.detector === 'rustup-toolchain' ? RUSTUP_REASON : null;
}

/*
 * The Package caches instance of the Category table: what the Scan found, grouped by
 * tool. No "no project pins this" flag yet (R8); which rows start ticked is the Scan's
 * `preselected` alone.
 */
export function PackageCaches({ volume, onNavigate }: PackageCachesProps) {
  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="package-caches"
      title="Package caches"
      emptyTitle="No package caches found"
      emptyHint={
        <>
          The last Scan of <span className="mono">{volume?.mountPoint}</span> found no package
          caches.
        </>
      }
      noScanHint="Scan this Volume from the Overview to see its package caches."
      badgeFor={badgeFor}
      badgeHeading="Tool"
      ageVerb="used"
      groupKeyOf={toolOf}
      groupLabel="Tool"
      unavailableReasonFor={unavailableReasonFor}
    />
  );
}
