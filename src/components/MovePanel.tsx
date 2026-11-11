import { type KeyboardEvent, useEffect, useId, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import type { ScanItem } from '../lib/scan';
import { type MoveFit, type MoveTarget, moveTargets } from '../lib/volumes';
import { moveCommandLines } from '../state/categoryTable';
import { queueMove } from '../state/moves';
import { CheckIcon, CrossIcon } from './icons';

export interface MovePanelProps {
  /** The VM image or unclaimed file to move. */
  item: ScanItem;
  /** Called once the move is queued. */
  onDone: () => void;
  onCancel: () => void;
}

type Targets =
  | { state: 'loading' }
  | { state: 'failed'; reason: string }
  | { state: 'loaded'; targets: MoveTarget[] };

function fits(target: MoveTarget): boolean {
  return target.fit.kind === 'fits';
}

function fitLine(fit: MoveFit): string {
  switch (fit.kind) {
    case 'fits':
      return `Fits · ${formatBytes(fit.leftAfterBytes)} left after`;
    case 'short':
      return `Doesn't fit · ${formatBytes(fit.shortBytes)} short`;
    case 'too-large-for-fs':
      return "Doesn't fit · vfat holds no file over 4 GiB";
  }
}

/**
 * The index of the next fitting target from `from` in `step` direction, wrapping at both
 * ends, or `from` when no other target fits.
 */
function nextFitting(targets: MoveTarget[], from: number, step: 1 | -1): number {
  const count = targets.length;
  for (let i = 1; i <= count; i++) {
    const index = (((from + step * i) % count) + count) % count;
    if (fits(targets[index])) return index;
  }
  return from;
}

/** The folder as the Plan takes it: trimmed, with no trailing slash unless it is `/`. */
function normalFolder(folder: string): string {
  const trimmed = folder.trim();
  return trimmed.length > 1 ? trimmed.replace(/\/+$/, '') || '/' : trimmed;
}

/**
 * The Move panel of Large files & games: picks the Volume a file moves to and queues the
 * move. Only a target the file fits on can be checked, and none is checked at first; the
 * user opts in (D265, D266). The Folder must already exist, as Leteo never creates it
 * (D265). The move is the user's own Step, shown here with its four exact commands, so
 * its badge is the amber decision tone and never a Gate (D262, D264).
 */
export function MovePanel({ item, onDone, onCancel }: MovePanelProps) {
  const [targets, setTargets] = useState<Targets>({ state: 'loading' });
  const [checked, setChecked] = useState<number | null>(null);
  const [folder, setFolder] = useState('');
  const radios = useRef<(HTMLDivElement | null)[]>([]);
  const folderId = useId();

  useEffect(() => {
    let current = true;
    setTargets({ state: 'loading' });
    setChecked(null);
    moveTargets(item.path).then(
      (list) => {
        if (current) setTargets({ state: 'loaded', targets: list });
      },
      (reason: unknown) => {
        if (current) {
          setTargets({
            state: 'failed',
            reason: reason instanceof Error ? reason.message : String(reason),
          });
        }
      },
    );
    return () => {
      current = false;
    };
  }, [item.path]);

  const list = targets.state === 'loaded' ? targets.targets : [];
  const chosen = checked === null ? undefined : list[checked];
  const targetDir = normalFolder(folder);
  const canAdd = chosen !== undefined && fits(chosen) && targetDir !== '';
  const firstFitting = list.findIndex(fits);
  const tabStop = checked ?? firstFitting;

  function check(index: number) {
    const target = list[index];
    if (!target || !fits(target)) return;
    if (index !== checked) {
      setChecked(index);
      setFolder(target.mountPoint);
    }
  }

  function checkAndFocus(index: number) {
    check(index);
    radios.current[index]?.focus();
  }

  // The radio-group keys of WAI-ARIA, after VolumePicker's wrap/Home/End, skipping
  // targets the file does not fit on.
  function handleKeyDown(event: KeyboardEvent<HTMLDivElement>, index: number) {
    switch (event.key) {
      case 'ArrowDown':
      case 'ArrowRight':
        checkAndFocus(nextFitting(list, index, 1));
        break;
      case 'ArrowUp':
      case 'ArrowLeft':
        checkAndFocus(nextFitting(list, index, -1));
        break;
      case 'Home':
        checkAndFocus(nextFitting(list, list.length - 1, 1));
        break;
      case 'End':
        checkAndFocus(nextFitting(list, 0, -1));
        break;
      case ' ':
        check(index);
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  function add() {
    if (!canAdd) return;
    queueMove(item.path, targetDir);
    onDone();
  }

  return (
    <section className="move-panel" aria-label="Move">
      <div className="move-panel__head">
        <span className="label move-panel__title">Move to another Volume</span>
        <span className="move-panel__badge mono">Move</span>
      </div>
      <div className="move-panel__source">
        <code className="mono move-panel__path">{item.path}</code>
        <span className="mono">{formatBytes(item.sizeBytes)}</span>
      </div>

      {targets.state === 'loading' && (
        <p className="move-panel__note" role="status">
          Finding Volumes…
        </p>
      )}
      {targets.state === 'failed' && (
        <p className="move-panel__error" role="alert">
          {targets.reason}
        </p>
      )}
      {targets.state === 'loaded' && list.length === 0 && (
        <p className="move-panel__note">No other Volume can take this file.</p>
      )}
      {list.length > 0 && (
        <div role="radiogroup" aria-label="Target Volume" className="move-panel__targets">
          {list.map((target, index) => {
            const fitting = fits(target);
            const nameId = `${folderId}-target-${index}`;
            return (
              // biome-ignore lint/a11y/useSemanticElements: an ARIA radio row as the canvas draws it, so a target that doesn't fit is announced with aria-disabled beside its fit line
              <div
                key={target.uuid}
                ref={(el) => {
                  radios.current[index] = el;
                }}
                role="radio"
                aria-checked={checked === index}
                aria-disabled={fitting ? undefined : true}
                aria-labelledby={nameId}
                tabIndex={index === tabStop ? 0 : -1}
                className="move-panel__target"
                onClick={() => check(index)}
                onKeyDown={(event) => handleKeyDown(event, index)}
              >
                <span className="move-panel__dot" aria-hidden="true" />
                <span className="move-panel__target-text">
                  <span id={nameId} className="mono move-panel__target-name">
                    {target.mountPoint} · {target.fsType} · {formatBytes(target.availBytes)} free
                  </span>
                  <span
                    className={`move-panel__fit move-panel__fit--${fitting ? 'fits' : 'short'}`}
                  >
                    {fitting ? <CheckIcon size={11} /> : <CrossIcon size={11} />}
                    {fitLine(target.fit)}
                  </span>
                </span>
              </div>
            );
          })}
        </div>
      )}

      {chosen && (
        <>
          <div className="move-panel__folder">
            <label htmlFor={folderId} className="move-panel__folder-label">
              Folder
            </label>
            <input
              id={folderId}
              type="text"
              className="path-field__input"
              spellCheck={false}
              autoComplete="off"
              value={folder}
              onChange={(event) => setFolder(event.target.value)}
            />
            <span className="move-panel__hint">
              The folder must already exist; Leteo never creates it.
            </span>
          </div>
          {targetDir !== '' && (
            <ul className="move-panel__commands" aria-label="Will run">
              {moveCommandLines(item.path, targetDir).map((line) => (
                <li key={line} className="mono">
                  {line}
                </li>
              ))}
            </ul>
          )}
        </>
      )}

      <div className="move-panel__actions">
        <button type="button" className="button button--secondary" onClick={onCancel}>
          Cancel
        </button>
        <button type="button" className="button move-panel__add" disabled={!canAdd} onClick={add}>
          Add move to plan
        </button>
      </div>
    </section>
  );
}
