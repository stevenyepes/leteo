import type { ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge } from './CategoryTable';
import type { VolumeOption } from './VolumePicker';

interface LargeFilesProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

// The detector's own label; emerald when the space regenerates, amber when it is the user's call.
function badgeFor(item: ScanItem): CategoryBadge {
  return { label: item.label, tone: item.safety === 'regenerates' ? 'emerald' : 'amber' };
}

const SECTIONS: Readonly<Record<string, string>> = {
  'vm-image': 'VM images',
  'hugging-face': 'AI models',
  ollama: 'AI models',
  'ollama-system': 'AI models',
  'lm-studio': 'AI models',
  'large-file': 'Largest unclaimed files',
};

// The Section an Item's detector belongs to; a detector not listed falls under Other.
function sectionOf(item: ScanItem): string | null {
  return SECTIONS[item.detector] ?? null;
}

/*
 * The Large files & games instance of the Category table: VM images, AI models and the
 * largest files no other detector claims, grouped by Section. Every one is the user's call,
 * so none is pre-selected and Select all leaves them out.
 */
export function LargeFiles({ volume, onNavigate }: LargeFilesProps) {
  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="large-files"
      title="Large files & games"
      emptyTitle="No large files found"
      emptyHint={
        <>
          The last Scan of <span className="mono">{volume?.mountPoint}</span> found no VM images, AI
          models or large unclaimed files.
        </>
      }
      noScanHint="Scan this Volume from the Overview to see its VM images, AI models and largest files."
      badgeFor={badgeFor}
      badgeHeading="Kind"
      ageVerb="modified"
      groupKeyOf={sectionOf}
      groupLabel="Section"
      ungroupedLabel="Other"
    />
  );
}
