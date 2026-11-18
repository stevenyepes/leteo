import {
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react';
import { ChevronsUpDownIcon, LockIcon } from './icons';

/** One choice in the picker. Presentation only — not a domain Volume. */
export interface VolumeOption {
  id: string;
  mountPoint: string;
  fsType: string;
  encrypted: boolean;
  /** Display string, already formatted. */
  used: string;
  /** Display string, already formatted. */
  free: string;
}

/**
 * Where Volume detection stands: still running, done, or failed; or done, with every
 * Volume found ignored in Settings.
 */
export type VolumePickerStatus = 'loading' | 'ready' | 'error' | 'all-ignored';

interface VolumePickerProps {
  volumes: readonly VolumeOption[];
  selectedId?: string;
  /** Id of the visible "Volume" label that, with the shown text, names the button. */
  labelId?: string;
  status?: VolumePickerStatus;
  /** Called with the chosen option's id; the picker does not track the selection itself. */
  onSelect?: (id: string) => void;
  /** Why detection failed, shown under the button in the error state. */
  error?: string;
  /** Called by the error state's Retry; without it there is no Retry. */
  onRetry?: () => void;
}

/*
 * One Volume as the button and every option draw it: mount point and fs type, then
 * a detail line with a lock when it is LUKS-encrypted and its used and free space.
 * The lock is an aria-hidden icon, so a hidden "LUKS" carries its meaning. The flex
 * layout drops the plain spaces between the parts; they only keep the name's words
 * apart.
 */
function VolumeEntry({ volume }: { volume: VolumeOption }) {
  return (
    <>
      <span className="volume-picker__label mono">
        {volume.mountPoint} · {volume.fsType}
      </span>{' '}
      <span className="volume-picker__detail">
        {volume.encrypted && (
          <>
            <span className="volume-picker__lock">
              <LockIcon size={11} />
              <span className="visually-hidden">LUKS</span>
            </span>{' '}
          </>
        )}
        <span className="mono">
          {volume.used} used · {volume.free} free
        </span>
      </span>
    </>
  );
}

/** The index of the option under a pointer event, if any; options carry it as `data-index`. */
function optionIndex(event: MouseEvent<HTMLDivElement>): number | undefined {
  const option = event.target instanceof Element ? event.target.closest('[role="option"]') : null;
  const index = Number(option?.getAttribute('data-index'));
  return option && Number.isInteger(index) ? index : undefined;
}

/*
 * Shows the selected Volume (or the first, if the selection is unknown) on a button
 * that opens a listbox of every Volume. While detection runs, after it fails, or when
 * it finds nothing, or when Settings ignore every Volume it found, the button shows that
 * state instead and stays disabled, with no listbox.
 *
 * Enter, Space, ArrowDown or a click opens the listbox and moves focus to it, with the
 * shown Volume active. Focus stays on the listbox; `aria-activedescendant` names the
 * active option. Arrows wrap, Home/End jump, Enter or Space selects through `onSelect`,
 * Escape closes without selecting, and leaving the listbox closes it. Handled keys stop
 * here, so the rail's roving tabindex never sees them; the picker is one tab stop.
 * Clicks and hover are handled on the listbox too, which finds the option by its
 * `data-index`.
 *
 * The button's name is the "Volume" label followed by the shown text, so assistive
 * tech hears "No Volume detected" or the shown Volume, not just "Volume".
 *
 * On error, the reason and a Retry sit under the button, not in it: a disabled button
 * shows no tooltip in WebKitGTK, and its name stays "Volume detection failed". The
 * reason is clamped, with the full text in its `title`, and describes the button. When
 * every Volume is ignored, the same line points to Settings instead.
 */
export function VolumePicker({
  volumes,
  selectedId,
  labelId,
  status = 'ready',
  onSelect,
  error,
  onRetry,
}: VolumePickerProps) {
  const selectedIndex = volumes.findIndex(({ id }) => id === selectedId);
  const shownIndex = status === 'ready' ? Math.max(0, selectedIndex) : -1;
  const shown = volumes[shownIndex];
  const canOpen = shown !== undefined;
  const [isOpen, setIsOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const open = isOpen && canOpen;
  // Clamped, in case the list shrinks while open.
  const active = Math.min(activeIndex, volumes.length - 1);
  const ownLabelId = useId();
  const textId = useId();
  const listboxId = useId();
  const reasonId = useId();
  const reason =
    status === 'error'
      ? error
      : status === 'all-ignored'
        ? 'Un-ignore one in Settings to scan it.'
        : undefined;
  const buttonRef = useRef<HTMLButtonElement>(null);
  const listboxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (open) {
      listboxRef.current?.focus();
    }
  }, [open]);

  function openList() {
    setActiveIndex(shownIndex);
    setIsOpen(true);
  }

  function close() {
    setIsOpen(false);
    buttonRef.current?.focus();
  }

  function choose(id: string) {
    close();
    onSelect?.(id);
  }

  function handleButtonKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (!canOpen || !['Enter', ' ', 'ArrowDown'].includes(event.key)) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    openList();
  }

  function handleListKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const count = volumes.length;
    switch (event.key) {
      case 'ArrowDown':
        setActiveIndex((active + 1) % count);
        break;
      case 'ArrowUp':
        setActiveIndex((active - 1 + count) % count);
        break;
      case 'Home':
        setActiveIndex(0);
        break;
      case 'End':
        setActiveIndex(count - 1);
        break;
      case 'Enter':
      case ' ': {
        const volume = volumes[active];
        if (volume) {
          choose(volume.id);
        }
        break;
      }
      case 'Escape':
        close();
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  function handleListBlur(event: FocusEvent<HTMLDivElement>) {
    // A click on the button closes the list itself; closing here would reopen it.
    const to = event.relatedTarget;
    if (to !== buttonRef.current && !(to instanceof Node && listboxRef.current?.contains(to))) {
      setIsOpen(false);
    }
  }

  let text: ReactNode;
  if (status === 'error') {
    text = <span className="volume-picker__error">Volume detection failed</span>;
  } else if (status === 'loading') {
    text = <span className="volume-picker__empty">Detecting Volumes…</span>;
  } else if (status === 'all-ignored') {
    text = <span className="volume-picker__empty">Every Volume is ignored</span>;
  } else if (shown) {
    text = <VolumeEntry volume={shown} />;
  } else {
    text = <span className="volume-picker__empty">No Volume detected</span>;
  }

  return (
    <div className="volume-picker-anchor">
      <button
        ref={buttonRef}
        type="button"
        className="volume-picker"
        aria-labelledby={`${labelId ?? ownLabelId} ${textId}`}
        aria-haspopup={canOpen ? 'listbox' : undefined}
        aria-expanded={canOpen ? open : undefined}
        aria-controls={open ? listboxId : undefined}
        aria-describedby={reason ? reasonId : undefined}
        disabled={!canOpen}
        onClick={() => (open ? close() : openList())}
        onKeyDown={handleButtonKeyDown}
      >
        {!labelId && (
          <span id={ownLabelId} className="visually-hidden">
            Volume
          </span>
        )}
        {shown && <span className="volume-picker__dot" aria-hidden="true" />}
        <span id={textId} className="volume-picker__text">
          {text}
        </span>
        <ChevronsUpDownIcon size={14} className="volume-picker__chevrons" />
      </button>
      {reason && (
        <p
          id={reasonId}
          className={status === 'error' ? 'volume-picker__reason mono' : 'volume-picker__reason'}
          title={reason}
        >
          {reason}
        </p>
      )}
      {status === 'error' && onRetry && (
        <button
          type="button"
          className="button button--secondary volume-picker__retry"
          onClick={onRetry}
        >
          Retry
        </button>
      )}
      {open && (
        <div
          ref={listboxRef}
          id={listboxId}
          role="listbox"
          className="volume-picker__listbox"
          aria-labelledby={labelId ?? ownLabelId}
          aria-activedescendant={`${listboxId}-${active}`}
          tabIndex={-1}
          onKeyDown={handleListKeyDown}
          onBlur={handleListBlur}
          onClick={(event) => {
            const index = optionIndex(event);
            const volume = index === undefined ? undefined : volumes[index];
            if (volume) {
              choose(volume.id);
            }
          }}
          // Keep focus on the listbox, where the keys are handled, when an option is pressed.
          onMouseDown={(event) => event.preventDefault()}
          onMouseMove={(event) => {
            const index = optionIndex(event);
            if (index !== undefined) {
              setActiveIndex(index);
            }
          }}
        >
          {volumes.map((volume, index) => (
            <div
              key={volume.id}
              id={`${listboxId}-${index}`}
              role="option"
              aria-selected={index === shownIndex}
              data-index={index}
              tabIndex={-1}
              className={
                index === active
                  ? 'volume-picker__option volume-picker__option--active'
                  : 'volume-picker__option'
              }
            >
              <span className="volume-picker__text">
                <VolumeEntry volume={volume} />
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
