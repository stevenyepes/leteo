import { useId } from 'react';
import { ChevronsUpDownIcon } from './icons';

/** One choice in the picker. Presentation only — not a domain Volume. */
export interface VolumeOption {
  id: string;
  label: string;
  detail?: string;
}

interface VolumePickerProps {
  volumes: readonly VolumeOption[];
  selectedId?: string;
  /** Id of the visible "Volume" label that, with the shown text, names the button. */
  labelId?: string;
}

/*
 * Shows the selected Volume (or the first, if the selection is unknown). There is
 * no menu yet, so the picker is display-only and always disabled, rather than
 * enabled and doing nothing. The Volume-detection work adds the menu and its
 * `onSelect` together.
 *
 * The name is the "Volume" label followed by the shown text, so assistive tech
 * hears "No Volume detected" or the shown Volume, not just "Volume".
 */
export function VolumePicker({ volumes, selectedId, labelId }: VolumePickerProps) {
  const shown = volumes.find(({ id }) => id === selectedId) ?? volumes[0];
  const ownLabelId = useId();
  const textId = useId();

  return (
    <button
      type="button"
      className="volume-picker"
      aria-labelledby={`${labelId ?? ownLabelId} ${textId}`}
      disabled
    >
      {!labelId && (
        <span id={ownLabelId} className="visually-hidden">
          Volume
        </span>
      )}
      {shown && <span className="volume-picker__dot" aria-hidden="true" />}
      <span id={textId} className="volume-picker__text">
        {shown ? (
          <>
            <span className="volume-picker__label mono">{shown.label}</span>
            {shown.detail && <span className="volume-picker__detail">{shown.detail}</span>}
          </>
        ) : (
          <span className="volume-picker__empty">No Volume detected</span>
        )}
      </span>
      <ChevronsUpDownIcon size={14} className="volume-picker__chevrons" />
    </button>
  );
}
