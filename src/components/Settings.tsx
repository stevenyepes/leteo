import { type FormEvent, type ReactNode, useEffect, useId, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import {
  addAgentCheckoutRoot,
  addExcludedPath,
  addProtectedPath,
  type DetectorInfo,
  removeAgentCheckoutRoot,
  removeExcludedPath,
  removeProtectedPath,
  type Settings as SettingsData,
  setDetectorEnabled,
  setScanStaleAfterHours,
  setStaleAfterDays,
  setVolumeIgnored,
  validateAgentCheckoutRoot,
  validateExcludedPath,
  validateProtectedPath,
  validateScanStaleAfterHours,
  validateStaleAfterDays,
} from '../lib/settings';
import { listVolumes, type Volume } from '../lib/volumes';
import { applyStaleAfterDays, applyStaleAfterSecs } from '../state/scan';
import {
  forgetChoices,
  protectedPathsGeneration,
  rememberedChoicesReady,
  setProtectedPaths,
  useProtectedPaths,
  useRememberedCount,
} from '../state/selection';
import {
  beginSettingsWrite,
  getSettingsState,
  refreshSettings,
  replaceSettings,
  useSettings,
} from '../state/settings';
import { Header } from './Header';
import { CheckIcon, CrossIcon, LockIcon } from './icons';

/*
 * A backend message in sentence case, to match the client validator's copy. Only a
 * leading lower-case letter is raised, so a message that starts with a path stays as
 * it is.
 */
function messageOf(reason: unknown): string {
  const text =
    typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : String(reason);
  return /^\p{Ll}/u.test(text) ? text.charAt(0).toUpperCase() + text.slice(1) : text;
}

interface PathListPanelProps {
  title: string;
  hint: string;
  /** The add field's accessible name. */
  fieldLabel: string;
  paths: readonly string[];
  /** The reason a draft cannot be added to `existing`, or `null`. */
  validate: (input: string, existing: readonly string[]) => string | null;
  add: (path: string) => Promise<SettingsData>;
  remove: (path: string) => Promise<SettingsData>;
  /** Drawn on each row between the path and its Remove button. */
  tag?: (path: string) => ReactNode;
  /** A cyan line under the list, shown once any remove succeeds. */
  removedNote?: string;
  /** Why the Settings could not be loaded, shown on the message line. */
  loadError?: string | null;
}

/*
 * A list of paths with an add field under it. The validator gives feedback as the user
 * types; the backend re-validates and answers with the whole new Settings, which replace
 * the shared copy. Errors share one message line under the field.
 */
function PathListPanel({
  title,
  hint,
  fieldLabel,
  paths,
  validate,
  add: addPath,
  remove: removePath,
  tag,
  removedNote,
  loadError = null,
}: PathListPanelProps) {
  const [draft, setDraft] = useState('');
  // A backend rejection of the current draft; cleared as soon as the draft changes.
  const [rejection, setRejection] = useState<string | null>(null);
  // A failure not tied to the draft: removing an entry.
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [removed, setRemoved] = useState(false);
  const mounted = useRef(true);
  const messageId = useId();

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  // An empty draft disables Add without calling it an error.
  const invalid = draft.trim() === '' ? null : validate(draft, paths);
  const inputError = invalid === null ? rejection : messageOf(invalid);
  const message = inputError ?? failure ?? (loadError === null ? null : messageOf(loadError));
  const canAdd = draft.trim() !== '' && invalid === null && !busy;

  async function add(event: FormEvent) {
    event.preventDefault();
    if (!canAdd) return;
    setBusy(true);
    try {
      const seq = beginSettingsWrite();
      replaceSettings(await addPath(draft.trim()), seq);
      if (!mounted.current) return;
      setDraft('');
      setFailure(null);
    } catch (reason: unknown) {
      if (mounted.current) setRejection(messageOf(reason));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  // One request at a time, so a double click sends one remove and no response can
  // land after a later one.
  async function remove(path: string) {
    if (busy) return;
    setBusy(true);
    try {
      const seq = beginSettingsWrite();
      replaceSettings(await removePath(path), seq);
      if (!mounted.current) return;
      setFailure(null);
      setRemoved(true);
    } catch (reason: unknown) {
      if (mounted.current) setFailure(messageOf(reason));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  return (
    <section className="settings-panel glass-panel" aria-label={title}>
      <h2 className="settings-panel__title">{title}</h2>
      <p className="settings-panel__hint">{hint}</p>
      <ul className="path-list">
        {paths.map((path) => (
          <li key={path} className="path-list__item">
            <code className="path-list__path">{path}</code>
            {tag?.(path)}
            <button
              type="button"
              className="path-list__remove"
              aria-label={`Remove ${path}`}
              disabled={busy}
              onClick={() => remove(path)}
            >
              <CrossIcon size={14} />
            </button>
          </li>
        ))}
      </ul>
      {removed && removedNote ? (
        <p className="settings-panel__note" role="status">
          {removedNote}
        </p>
      ) : null}
      <form className="path-field" onSubmit={add}>
        <div className="path-field__row">
          <input
            type="text"
            className="path-field__input"
            spellCheck={false}
            autoComplete="off"
            aria-label={fieldLabel}
            aria-invalid={inputError !== null}
            aria-describedby={messageId}
            value={draft}
            onChange={(event) => {
              setDraft(event.target.value);
              setRejection(null);
            }}
          />
          <button type="submit" className="button button--secondary" disabled={!canAdd}>
            Add
          </button>
        </div>
        <span id={messageId} className="path-field__message">
          {message ? (
            <>
              <CrossIcon size={13} className="path-field__message-icon" />
              {message}
            </>
          ) : null}
        </span>
      </form>
    </section>
  );
}

// The returned Settings also replace the selection store's list, which the selection
// and the Overview apply.
async function addProtected(path: string): Promise<SettingsData> {
  const settings = await addProtectedPath(path);
  setProtectedPaths(settings.protectedPaths);
  return settings;
}

async function removeProtected(path: string): Promise<SettingsData> {
  const settings = await removeProtectedPath(path);
  setProtectedPaths(settings.protectedPaths);
  return settings;
}

function lockTag() {
  return <LockIcon size={13} className="path-list__lock" />;
}

/*
 * Protected paths: never deleted, whatever a detector finds inside. The backend checks
 * the path exists. The panel shows the list the selection store holds, the one the
 * selection and the Overview apply, so the two never disagree. A Scan marks Items
 * protected when it runs, so a removed path keeps them locked until the next one (D143).
 */
function ProtectedPaths({ loadError }: { loadError: string | null }) {
  return (
    <PathListPanel
      title="Protected paths"
      hint="Never deleted, whatever a detector finds inside."
      fieldLabel="Add a protected path"
      paths={useProtectedPaths()}
      validate={validateProtectedPath}
      add={addProtected}
      remove={removeProtected}
      tag={lockTag}
      removedNote="Items under a removed path stay locked until the next Scan."
      loadError={loadError}
    />
  );
}

/* Excluded paths: never scanned. They need not exist, and take effect from the next Scan. */
function ExcludedPaths({ paths }: { paths: readonly string[] }) {
  return (
    <PathListPanel
      title="Excluded paths"
      hint="Scans skip these entirely, so nothing under them is measured or offered."
      fieldLabel="Add an excluded path"
      paths={paths}
      validate={validateExcludedPath}
      add={addExcludedPath}
      remove={removeExcludedPath}
    />
  );
}

const DEFAULT_AGENT_ROOT = '~/Projects/Agentic/projects/*/repos/*';

function defaultTag(root: string) {
  return root === DEFAULT_AGENT_ROOT ? <span className="path-list__tag">default</span> : null;
}

/*
 * Agent checkout roots: globs whose matches get the Agent checkout badge from the next
 * Scan. The default is tagged and can be removed like any other root (D22).
 */
function AgentCheckoutRoots({ roots }: { roots: readonly string[] }) {
  return (
    <PathListPanel
      title="Agent checkout roots"
      hint="Globs. Checkouts that match get the Agent checkout badge."
      fieldLabel="Add an Agent checkout root"
      paths={roots}
      validate={validateAgentCheckoutRoot}
      add={addAgentCheckoutRoot}
      remove={removeAgentCheckoutRoot}
      tag={defaultTag}
    />
  );
}

/* One row of the Volumes panel: `name` in mono, then `detail` in body text. */
interface VolumeRow {
  uuid: string;
  /** The checkbox's accessible name. */
  label: string;
  name: string;
  detail: string;
}

/*
 * Every detected Volume, ignored ones included, named by its first mount and fs type.
 * An ignored UUID that is not mounted now follows them, so it can still be un-ignored.
 */
function volumeRows(volumes: readonly Volume[], ignored: readonly string[]): VolumeRow[] {
  const rows = volumes.map((v) => {
    const name = `${v.mounts[0]?.target ?? v.uuid} · ${v.fsType}`;
    const size = formatBytes(v.sizeBytes);
    return {
      uuid: v.uuid,
      label: `Ignore ${name}`,
      name,
      detail: v.encrypted ? `LUKS · ${size}` : size,
    };
  });
  const detected = new Set(volumes.map((v) => v.uuid));
  for (const uuid of ignored) {
    if (!detected.has(uuid)) {
      rows.push({ uuid, label: `Ignore ${uuid} · not mounted`, name: uuid, detail: 'Not mounted' });
    }
  }
  return rows;
}

type Detection =
  | { status: 'loading' }
  | { status: 'ready'; volumes: Volume[] }
  | { status: 'error'; error: string };

/*
 * Volumes to ignore: a native checkbox per Volume, checked when ignored. An ignored
 * Volume is hidden from the picker and never scanned; its mounts still bound other
 * Scans. The boxes wait for the Settings, so none claims a state it has not read.
 */
function VolumesToIgnore({ ignored }: { ignored: readonly string[] | null }) {
  const [detection, setDetection] = useState<Detection>({ status: 'loading' });
  const [failure, setFailure] = useState<string | null>(null);
  // One request at a time, so no response can land after a later one.
  const busy = useRef(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    listVolumes().then(
      (volumes) => {
        if (mounted.current) setDetection({ status: 'ready', volumes });
      },
      (reason: unknown) => {
        if (mounted.current) setDetection({ status: 'error', error: messageOf(reason) });
      },
    );
    return () => {
      mounted.current = false;
    };
  }, []);

  async function toggle(uuid: string, on: boolean) {
    if (busy.current) return;
    busy.current = true;
    try {
      const seq = beginSettingsWrite();
      replaceSettings(await setVolumeIgnored(uuid, on), seq);
      if (mounted.current) setFailure(null);
    } catch (reason: unknown) {
      if (mounted.current) setFailure(messageOf(reason));
    } finally {
      busy.current = false;
    }
  }

  const rows = detection.status === 'ready' ? volumeRows(detection.volumes, ignored ?? []) : [];
  const message = failure ?? (detection.status === 'error' ? detection.error : null);

  return (
    <section className="settings-panel glass-panel" aria-label="Volumes to ignore">
      <h2 className="settings-panel__title">Volumes to ignore</h2>
      <p className="settings-panel__hint">
        An ignored Volume is never scanned and is hidden from the Volume picker.
      </p>
      {detection.status === 'loading' ? (
        <p className="volume-list__status">Detecting Volumes…</p>
      ) : null}
      <ul className="volume-list">
        {rows.map((row) => (
          <li key={row.uuid} className="volume-list__item">
            <span className="volume-check">
              <input
                type="checkbox"
                className="volume-check__input"
                aria-label={row.label}
                checked={ignored?.includes(row.uuid) ?? false}
                disabled={ignored === null}
                onChange={(event) => toggle(row.uuid, event.target.checked)}
              />
              <CheckIcon size={12} className="volume-check__mark" />
            </span>
            <code className="volume-list__name">{row.name}</code>
            <span className="volume-list__detail">{row.detail}</span>
          </li>
        ))}
      </ul>
      {message ? (
        <p className="path-field__message">
          <CrossIcon size={13} className="path-field__message-icon" />
          {message}
        </p>
      ) : null}
    </section>
  );
}

/*
 * Detectors: a native switch per detector, on unless its id is disabled. A detector
 * that is off claims nothing from the next Scan. The dot is its safety colour: emerald
 * when its space regenerates, amber when it is the user's call. The switches wait for
 * the Settings, so none claims a state it has not read.
 */
function Detectors({
  detectors,
  disabled,
}: {
  detectors: readonly DetectorInfo[];
  disabled: readonly string[] | null;
}) {
  const [failure, setFailure] = useState<string | null>(null);
  // One request at a time, so no response can land after a later one.
  const busy = useRef(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  async function toggle(id: string, enabled: boolean) {
    if (busy.current) return;
    busy.current = true;
    try {
      const seq = beginSettingsWrite();
      replaceSettings(await setDetectorEnabled(id, enabled), seq);
      if (mounted.current) setFailure(null);
    } catch (reason: unknown) {
      if (mounted.current) setFailure(messageOf(reason));
    } finally {
      busy.current = false;
    }
  }

  return (
    <section className="settings-panel glass-panel" aria-label="Detectors">
      <h2 className="settings-panel__title">Detectors</h2>
      <p className="settings-panel__hint">
        A detector that is off finds nothing from the next Scan on.
      </p>
      <ul className="detector-list">
        {detectors.map((detector) => {
          const on = disabled !== null && !disabled.includes(detector.id);
          return (
            <li key={detector.id} className="detector-list__item">
              <span
                className={`detector-list__dot detector-list__dot--${detector.safety}`}
                aria-hidden="true"
              />
              <label className="detector-list__label">
                <span className="detector-list__name">{detector.label}</span>
                <span className="detector-switch">
                  <input
                    type="checkbox"
                    role="switch"
                    className="detector-switch__input"
                    checked={on}
                    aria-checked={on}
                    disabled={disabled === null}
                    onChange={(event) => toggle(detector.id, event.target.checked)}
                  />
                  <span className="detector-switch__thumb" />
                </span>
              </label>
            </li>
          );
        })}
      </ul>
      {failure ? (
        <p className="path-field__message">
          <CrossIcon size={13} className="path-field__message-icon" />
          {failure}
        </p>
      ) : null}
    </section>
  );
}

interface NumberFieldProps {
  label: string;
  hint: string;
  unit: string;
  /** The default, shown beside the unit. */
  defaultNote: string;
  max: number;
  /** The stored value, or `null` until the Settings load. */
  value: number | null;
  /** The reason `value` cannot be stored, or `null`. */
  validate: (value: number) => string | null;
  /** Stores `value`; rejects with the backend's reason. */
  save: (value: number) => Promise<void>;
}

/*
 * One whole-number setting with its unit and default. The draft is validated as the
 * user types; Enter or leaving the field saves a valid draft, and an invalid one stays
 * on screen, refused, with its reason on the message line.
 */
function NumberField({
  label,
  hint,
  unit,
  defaultNote,
  max,
  value,
  validate,
  save,
}: NumberFieldProps) {
  // What the user typed; `null` shows the stored value.
  const [draft, setDraft] = useState<string | null>(null);
  // A backend rejection of the current draft; cleared as soon as the draft changes.
  const [rejection, setRejection] = useState<string | null>(null);
  // One request at a time, so no response can land after a later one.
  const busy = useRef(false);
  // A commit refused while a request was in flight; bumping `settled` re-runs it.
  const pending = useRef(false);
  const [settled, setSettled] = useState(0);
  const mounted = useRef(true);
  const inputId = useId();
  const messageId = useId();

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const invalid = draft === null ? null : validate(Number(draft));
  const message = invalid === null ? rejection : messageOf(invalid);

  async function commit(event?: FormEvent) {
    event?.preventDefault();
    if (draft === null || invalid !== null || value === null) return;
    if (busy.current) {
      pending.current = true;
      return;
    }
    const sent = draft;
    const next = Number(sent);
    if (next === value) {
      setDraft(null);
      return;
    }
    busy.current = true;
    try {
      await save(next);
      if (!mounted.current) return;
      // Typing that went on during the request is kept.
      setDraft((current) => (current === sent ? null : current));
      setRejection(null);
    } catch (reason: unknown) {
      if (mounted.current) setRejection(messageOf(reason));
    } finally {
      busy.current = false;
      if (pending.current && mounted.current) {
        pending.current = false;
        setSettled((n) => n + 1);
      }
    }
  }

  // Commits again with the draft and stored value of the render after the request settled.
  const latestCommit = useRef(commit);
  latestCommit.current = commit;
  useEffect(() => {
    if (settled > 0) latestCommit.current();
  }, [settled]);

  return (
    <form className="number-field" noValidate onSubmit={commit}>
      <div className="number-field__row">
        <div className="number-field__text">
          <label htmlFor={inputId} className="number-field__label">
            {label}
          </label>
          <span className="number-field__hint">{hint}</span>
        </div>
        <input
          id={inputId}
          type="number"
          min="1"
          max={max}
          step="1"
          className="number-field__input"
          aria-invalid={message !== null}
          aria-describedby={messageId}
          disabled={value === null}
          value={draft ?? (value === null ? '' : String(value))}
          onChange={(event) => {
            setDraft(event.target.value);
            setRejection(null);
          }}
          onBlur={() => commit()}
        />
        <span className="number-field__unit">{unit}</span>
        <span className="number-field__default">{defaultNote}</span>
      </div>
      <span id={messageId} className="path-field__message">
        {message ? (
          <>
            <CrossIcon size={13} className="path-field__message-icon" />
            {message}
          </>
        ) : null}
      </span>
    </form>
  );
}

// Each write also re-applies the threshold to the held Scan, so it changes at once
// without rescanning; a reply superseded by a later write applies nothing.
async function saveScanStaleAfterHours(hours: number): Promise<void> {
  const seq = beginSettingsWrite();
  const settings = await setScanStaleAfterHours(hours);
  if (replaceSettings(settings, seq)) applyStaleAfterSecs(settings.scanStaleAfterHours * 3600);
}

async function saveStaleAfterDays(days: number): Promise<void> {
  const seq = beginSettingsWrite();
  const settings = await setStaleAfterDays(days);
  if (replaceSettings(settings, seq)) applyStaleAfterDays(settings.staleAfterDays);
}

/*
 * Scan: the two thresholds. Cache age only decides when a cached Scan is shown as
 * stale; it never reuses a Scan instead of walking. Both apply to the held Scan at once.
 */
function ScanThresholds({ settings }: { settings: SettingsData | null }) {
  return (
    <section className="settings-panel glass-panel" aria-label="Scan">
      <h2 className="settings-panel__title">Scan</h2>
      <p className="settings-panel__hint">
        Numbers only; out-of-range values are refused as you type.
      </p>
      <NumberField
        label="Scan cache age"
        hint="A cached Scan older than this is shown as stale."
        unit="hours"
        defaultNote="default 24 h"
        max={8760}
        value={settings?.scanStaleAfterHours ?? null}
        validate={validateScanStaleAfterHours}
        save={saveScanStaleAfterHours}
      />
      <NumberField
        label="Pre-selection staleness"
        hint="Safe Items start ticked only if orphaned, or stale for longer than this."
        unit="days"
        defaultNote="default 14 days"
        max={3650}
        value={settings?.staleAfterDays ?? null}
        validate={validateStaleAfterDays}
        save={saveStaleAfterDays}
      />
    </section>
  );
}

/*
 * Remembered choices: how many ticks and unticks of safe Items are kept across a restart,
 * and the one action that forgets them. Forgetting replaces only the remembered-choices
 * file; the selection on screen stays as it is, and the next Scan starts from the
 * pre-selection. Your call Items are never remembered (D287).
 */
function RememberedChoices() {
  const count = useRememberedCount();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [forgotten, setForgotten] = useState(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    rememberedChoicesReady();
    return () => {
      mounted.current = false;
    };
  }, []);

  async function forget() {
    if (busy) return;
    setBusy(true);
    try {
      await forgetChoices();
      if (!mounted.current) return;
      setFailure(null);
      setForgotten(true);
    } catch (reason: unknown) {
      if (mounted.current) setFailure(messageOf(reason));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  return (
    <section className="settings-panel glass-panel" aria-label="Remembered choices">
      <h2 className="settings-panel__title">Remembered choices</h2>
      <p className="settings-panel__hint">
        Safe Items you tick or untick start that way in the next Scan, even after a restart. A
        choice goes once its Item has not been seen for 90 days. Your call Items are never
        remembered.
      </p>
      <div className="remembered-choices__row">
        <span className="remembered-choices__count">
          <span className="remembered-choices__number">{count}</span>{' '}
          {count === 1 ? 'choice' : 'choices'} remembered
        </span>
        <button
          type="button"
          className="button button--secondary"
          disabled={busy || count === 0}
          onClick={forget}
        >
          Forget remembered choices
        </button>
      </div>
      {forgotten && failure === null ? (
        <p className="settings-panel__note" role="status">
          Forgotten. The next Scan starts from the pre-selection.
        </p>
      ) : null}
      {failure ? (
        <p className="path-field__message">
          <CrossIcon size={13} className="path-field__message-icon" />
          {failure}
        </p>
      ) : null}
    </section>
  );
}

/*
 * Settings: the path lists on the left; the Volumes, detectors and Scan thresholds on
 * the right. A Scan reads the Settings when it starts, so the header's cyan meta line
 * says changes apply from the next one; only the thresholds also re-apply to the held
 * Scan. The screen loads the shared Settings on mount. A write that lands first,
 * or a protected list applied elsewhere, is newer than this load, so the load does not
 * replace it (D145).
 */
export function Settings() {
  const { status, settings, detectors, error } = useSettings();

  useEffect(() => {
    const started = protectedPathsGeneration();
    refreshSettings().then(() => {
      const loaded = getSettingsState();
      if (loaded.status === 'ready' && loaded.settings && protectedPathsGeneration() === started) {
        setProtectedPaths(loaded.settings.protectedPaths);
      }
    });
  }, []);

  return (
    <div className="settings">
      <Header
        title="Settings"
        meta={<span className="page-header__hint">Applies from the next Scan</span>}
      />
      <div className="settings__grid">
        <div className="settings__column">
          <ProtectedPaths loadError={status === 'error' ? (error ?? null) : null} />
          <ExcludedPaths paths={settings?.excludedPaths ?? []} />
          <AgentCheckoutRoots roots={settings?.agentCheckoutRoots ?? []} />
        </div>
        <div className="settings__column">
          <VolumesToIgnore ignored={settings?.ignoredVolumes ?? null} />
          <Detectors detectors={detectors} disabled={settings?.disabledDetectors ?? null} />
          <ScanThresholds settings={settings} />
          <RememberedChoices />
        </div>
      </div>
    </div>
  );
}
