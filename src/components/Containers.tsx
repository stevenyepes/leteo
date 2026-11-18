import { useId } from 'react';
import { formatBytes } from '../lib/format';
import type { CategoryResult, ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { CategoryScreen, defaultDeniedCopy } from './CategoryScreen';
import type { CategoryBadge } from './CategoryTable';
import type { VolumeOption } from './VolumePicker';

interface ContainersProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

// The kind of space a prune frees; emerald when it regenerates, amber when it is the user's call.
function badgeFor(item: ScanItem): CategoryBadge {
  return { label: item.label, tone: item.safety === 'regenerates' ? 'emerald' : 'amber' };
}

function kindOf(item: ScanItem): string {
  return item.label;
}

// A root-only Docker socket still lists the gated prune, sized as the walk measured the data
// root. Any other denial, or another detector, is described as the shell describes it.
function deniedCopy(result: CategoryResult): string {
  if (result.id !== 'docker' || result.denied !== 'permission-denied') {
    return defaultDeniedCopy(result);
  }
  return `${result.label} — its socket is root-only, so only the gated prune is offered.`;
}

function ProbeErrors({ errored }: { errored: readonly CategoryResult[] }) {
  return (
    <>
      {errored.map((result) => (
        <section
          key={result.id}
          className="category-screen__panel glass-panel probe-error"
          role="alert"
        >
          <h2 className="probe-error__title">Couldn't measure {result.label}</h2>
          <p className="probe-error__message mono">{result.error}</p>
        </section>
      ))}
    </>
  );
}

// What a probe measured but offers no way to remove, such as a data root left behind (D104).
function Readings({ results }: { results: readonly CategoryResult[] }) {
  const headingId = useId();
  const readings = results.flatMap((result) =>
    // Two readings of one result may share a label, so their position keeps the key unique.
    result.readings.map((reading, position) => ({ key: `${result.id}:${position}`, reading })),
  );
  return (
    <section className="category-screen__panel glass-panel readings" aria-labelledby={headingId}>
      <h2 id={headingId} className="readings__title">
        Readings
      </h2>
      <p className="readings__hint">Measured by the Scan; Leteo offers no way to remove these.</p>
      <ul className="readings__list">
        {readings.map(({ key, reading }) => (
          <li key={key} className="readings__row">
            <span className="readings__label">{reading.label}</span>
            <span className="readings__size mono">{formatBytes(reading.sizeBytes)}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function renderErrors(errored: readonly CategoryResult[]) {
  return <ProbeErrors errored={errored} />;
}

function renderExtra(results: readonly CategoryResult[]) {
  return results.some((result) => result.readings.length > 0) ? (
    <Readings results={results} />
  ) : null;
}

/*
 * The Containers instance of the Category table: Docker's prunes, grouped by Kind. The
 * five user-level prunes share the data root's path, so the shell's ambiguous-path rule
 * keeps them unselectable (R1); a lone gated prune can be opted in. Sizes come from each
 * Item alone, never added to the unclaimed space, which counts the data root too (D103).
 */
export function Containers({ volume, onNavigate }: ContainersProps) {
  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="containers"
      title="Containers"
      emptyTitle="No Docker data measured on this Volume"
      emptyHint={
        <>
          The last Scan of <span className="mono">{volume?.mountPoint}</span> measured no Docker
          images, containers, volumes or build cache. Docker may not be installed, or its data may
          live on another Volume.
        </>
      }
      noScanHint="Scan this Volume from the Overview to see its Docker data."
      badgeFor={badgeFor}
      badgeHeading="Kind"
      ageVerb="used"
      groupKeyOf={kindOf}
      groupLabel="Kind"
      deniedCopy={deniedCopy}
      renderErrors={renderErrors}
      renderExtra={renderExtra}
    />
  );
}
