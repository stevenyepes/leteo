import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import type { ScanItem } from '../lib/scan';
import { protectingEntry } from '../lib/settings';
import { isSteamInstalled, openSteamStorage, uninstallInSteam } from '../lib/steam';
import type { NavId } from '../nav';
import { cancelMove, useMoves } from '../state/moves';
import { useScan } from '../state/scan';
import { useProtectedPaths } from '../state/selection';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge } from './CategoryTable';
import { MovePanel } from './MovePanel';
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
  'steam-game': 'Steam games',
};

// The detectors whose Items may move to another Volume: the canvas offers "Move…" on VM
// images and unclaimed files only, never on an AI model, and the Plan refuses any other.
const MOVABLE: ReadonlySet<string> = new Set(['vm-image', 'large-file']);

// Core's Steam buttons, by label: the verb that names the game, and the wrapper call that
// builds the URL. The URL core lists beside each label is never opened (D17).
const STEAM_ACTIONS: Readonly<
  Record<string, { verb: string; open: (appid: number) => Promise<void> }>
> = {
  'Uninstall in Steam': { verb: 'Uninstall', open: uninstallInSteam },
  'Move in Steam': { verb: 'Move', open: () => openSteamStorage() },
};

// The Section an Item's detector belongs to; a detector not listed falls under Other.
function sectionOf(item: ScanItem): string | null {
  return SECTIONS[item.detector] ?? null;
}

/*
 * The Large files & games instance of the Category table: VM images, AI models and the
 * largest files no other detector claims, grouped by Section. Every one is the user's call,
 * so none is pre-selected and Select all leaves them out. VM images and unclaimed files
 * offer "Move…", which opens the Move panel beside the table; a move is queued only when
 * the user adds it there (D265). A Steam game can't be selected: its row offers "Uninstall
 * in Steam" and "Move in Steam", which hand it to Steam through `src/lib/steam.ts`, and
 * Leteo never edits Steam's files (D17). Whether Steam is installed is asked once on mount;
 * when it isn't, both are disabled under a cyan hint, and a failed open shows a ruby alert.
 */
export function LargeFiles({ volume, onNavigate }: LargeFilesProps) {
  const { report } = useScan();
  const moves = useMoves();
  const protectedPaths = useProtectedPaths();
  // The Item the Move panel is open for; nothing is ever queued until the user adds it.
  const [movingPath, setMovingPath] = useState<string | null>(null);
  // The row whose action takes focus once it renders, after the panel or a move closes.
  const [focusPath, setFocusPath] = useState<string | null>(null);
  const actions = useRef(new Map<string, HTMLButtonElement>());
  // Unknown until asked, and a failed answer counts as installed: the buttons stay usable.
  const [steamInstalled, setSteamInstalled] = useState(true);
  // The Steam game whose last open failed; its row shows the alert.
  const [steamFailed, setSteamFailed] = useState<string | null>(null);
  const idPrefix = useId();

  useEffect(() => {
    let live = true;
    isSteamInstalled().then(
      (installed) => {
        if (live) setSteamInstalled(installed);
      },
      () => {
        if (live) setSteamInstalled(true);
      },
    );
    return () => {
      live = false;
    };
  }, []);

  // Looked up in the shown Scan, so a fresh Scan or another Volume closes a stale panel.
  const moving = useMemo(() => {
    if (movingPath === null || !report || report.volume.uuid !== volume?.id) return null;
    for (const entry of report.categories) {
      if (entry.category !== 'large-files') continue;
      const item = entry.items.find((i) => i.path === movingPath && MOVABLE.has(i.detector));
      if (item) return item;
    }
    return null;
  }, [movingPath, report, volume?.id]);

  useEffect(() => {
    if (focusPath === null) return;
    actions.current.get(focusPath)?.focus();
    setFocusPath(null);
  }, [focusPath]);

  const rowActionFor = useCallback(
    (item: ScanItem) => {
      if (item.detector === 'steam-game') {
        const game = item.game;
        if (!game || item.clean.kind !== 'in-steam') return null;
        const hintId = `${idPrefix}-steam-hint-${game.appid}`;
        return (
          <span className="large-files__steam">
            <span className="large-files__steam-actions">
              {item.clean.actions.map(({ label }) => {
                const action = STEAM_ACTIONS[label];
                if (!action) return null;
                return (
                  <button
                    key={label}
                    type="button"
                    className="button button--secondary large-files__move"
                    aria-label={`${action.verb} ${game.name} in Steam`}
                    aria-describedby={steamInstalled ? undefined : hintId}
                    disabled={!steamInstalled}
                    onClick={async () => {
                      setSteamFailed(null);
                      try {
                        await action.open(game.appid);
                      } catch {
                        setSteamFailed(item.path);
                      }
                    }}
                  >
                    {label}
                  </button>
                );
              })}
            </span>
            {steamInstalled ? null : (
              <span id={hintId} className="large-files__steam-hint">
                Steam isn't installed. Install it to uninstall or move this game.
              </span>
            )}
            {steamFailed === item.path ? (
              <span role="alert" className="large-files__steam-error">
                Couldn't open Steam.
              </span>
            ) : null}
          </span>
        );
      }
      if (!MOVABLE.has(item.detector)) return null;
      const ref = (button: HTMLButtonElement | null) => {
        if (button) actions.current.set(item.path, button);
        else actions.current.delete(item.path);
      };
      const queued = moves.get(item.path);
      if (queued !== undefined) {
        return (
          <span className="large-files__queued">
            <span className="large-files__queued-to mono" title={queued}>
              {`Queued to ${queued}`}
            </span>
            <button
              ref={ref}
              type="button"
              className="button button--secondary large-files__move"
              aria-label={`Cancel the move of ${item.path}`}
              onClick={() => {
                cancelMove(item.path);
                setFocusPath(item.path);
              }}
            >
              Cancel
            </button>
          </span>
        );
      }
      // An Item Leteo may not remove may not move either: the move ends in removing it.
      const locked =
        item.unavailable !== null ||
        item.protected ||
        protectingEntry(item.path, protectedPaths) !== null;
      return (
        <button
          ref={ref}
          type="button"
          className="button button--secondary large-files__move"
          aria-label={`Move ${item.path}`}
          aria-expanded={movingPath === item.path}
          disabled={locked}
          onClick={() => setMovingPath(item.path)}
        >
          Move…
        </button>
      );
    },
    [idPrefix, moves, movingPath, protectedPaths, steamFailed, steamInstalled],
  );

  const close = useCallback(() => {
    setFocusPath(movingPath);
    setMovingPath(null);
  }, [movingPath]);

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
      rowActionFor={rowActionFor}
      aside={
        moving ? (
          <MovePanel key={moving.path} item={moving} onDone={close} onCancel={close} />
        ) : undefined
      }
    />
  );
}
