import { type KeyboardEvent, useId, useRef, useState } from 'react';
import { NAV_ITEMS, type NavId } from '../nav';
import { BrandMark, SlidersIcon } from './icons';
import { type VolumeOption, VolumePicker, type VolumePickerStatus } from './VolumePicker';

interface RailProps {
  /** The shown view: a list entry, or the Settings screen. */
  active: NavId | 'settings';
  modalOpen?: boolean;
  onSelect: (id: NavId) => void;
  onOpenSettings?: () => void;
  volumes?: readonly VolumeOption[];
  selectedVolumeId?: string;
  onSelectVolume?: (id: string) => void;
  volumeStatus?: VolumePickerStatus;
  /** Why Volume detection failed, shown under the picker. */
  volumeError?: string;
  onRetryVolumes?: () => void;
}

/*
 * Roving tabindex: the list holds one tab stop, which follows focus and returns
 * to the active entry whenever `active` changes. Arrows and Home/End only move
 * focus; Enter and Space select. The Volume picker below the list is its own
 * tab stop, outside the roving set, and so is the Settings entry in the footer
 * (DESIGN Departure 13). While Settings is shown, the list keeps its last tab stop.
 */
export function Rail({
  active,
  modalOpen = false,
  onSelect,
  onOpenSettings,
  volumes = [],
  selectedVolumeId,
  onSelectVolume,
  volumeStatus,
  volumeError,
  onRetryVolumes,
}: RailProps) {
  const [tabStop, setTabStop] = useState<NavId>(active === 'settings' ? 'overview' : active);
  const [prevActive, setPrevActive] = useState(active);
  const volumeLabelId = useId();
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);

  // Adjust during render, not in an effect, so a new `active` costs no second render.
  if (active !== prevActive) {
    setPrevActive(active);
    if (active !== 'settings') setTabStop(active);
  }

  function focusAt(index: number) {
    const count = NAV_ITEMS.length;
    buttons.current[(index + count) % count]?.focus();
  }

  function handleKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number, id: NavId) {
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        focusAt(index + 1);
        break;
      case 'ArrowUp':
        event.preventDefault();
        focusAt(index - 1);
        break;
      case 'Home':
        event.preventDefault();
        focusAt(0);
        break;
      case 'End':
        event.preventDefault();
        focusAt(NAV_ITEMS.length - 1);
        break;
      case 'Enter':
      case ' ':
        event.preventDefault();
        onSelect(id);
        break;
    }
  }

  return (
    <nav
      className="rail"
      aria-label="Primary"
      inert={modalOpen}
      aria-hidden={modalOpen || undefined}
    >
      <div className="rail__brand">
        <span className="rail__brand-tile" aria-hidden="true">
          <BrandMark className="rail__brand-mark" />
        </span>
        <span className="rail__wordmark">Leteo</span>
      </div>
      <ul className="rail__list">
        {NAV_ITEMS.map(({ id, label, icon: Icon }, index) => (
          <li key={id}>
            <button
              ref={(button) => {
                buttons.current[index] = button;
              }}
              type="button"
              className="rail__item"
              tabIndex={id === tabStop ? 0 : -1}
              aria-current={id === active ? 'page' : undefined}
              onClick={() => onSelect(id)}
              onFocus={() => setTabStop(id)}
              onKeyDown={(event) => handleKeyDown(event, index, id)}
            >
              <Icon className="rail__icon" />
              <span>{label}</span>
            </button>
          </li>
        ))}
      </ul>
      <div className="rail__spacer" />
      <span id={volumeLabelId} className="label rail__volume-label">
        Volume
      </span>
      <VolumePicker
        volumes={volumes}
        selectedId={selectedVolumeId}
        labelId={volumeLabelId}
        status={volumeStatus}
        onSelect={onSelectVolume}
        error={volumeError}
        onRetry={onRetryVolumes}
      />
      <div className="rail__footer">
        <button
          type="button"
          className="rail__item"
          aria-current={active === 'settings' ? 'page' : undefined}
          onClick={onOpenSettings}
        >
          <SlidersIcon className="rail__icon" />
          <span>Settings</span>
        </button>
      </div>
    </nav>
  );
}
