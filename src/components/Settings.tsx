import { type FormEvent, useEffect, useId, useRef, useState } from 'react';
import {
  addProtectedPath,
  getSettings,
  removeProtectedPath,
  validateProtectedPath,
} from '../lib/settings';
import { protectedPathsGeneration, setProtectedPaths, useProtectedPaths } from '../state/selection';
import { Header } from './Header';
import { CrossIcon, LockIcon } from './icons';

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

/*
 * Protected paths: never deleted, whatever a detector finds inside. The validator
 * gives feedback as the user types; the backend re-validates, checks the path exists
 * and answers with the whole new list. The panel shows the list the selection store
 * holds, the one the selection and the Overview apply, so the two never disagree.
 */
function ProtectedPaths() {
  const paths = useProtectedPaths();
  const [draft, setDraft] = useState('');
  // A backend rejection of the current draft; cleared as soon as the draft changes.
  const [rejection, setRejection] = useState<string | null>(null);
  // A failure not tied to the draft: loading the list, or removing an entry.
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // A Scan marks Items protected when it runs, so a removed path keeps them locked
  // until the next one (D143). Shown once any remove succeeds.
  const [removed, setRemoved] = useState(false);
  const mounted = useRef(true);
  const messageId = useId();

  // An add or remove that lands first applies a newer list than this load read, so
  // the load is dropped, its failure included.
  useEffect(() => {
    mounted.current = true;
    const started = protectedPathsGeneration();
    getSettings().then(
      (settings) => {
        if (protectedPathsGeneration() === started) setProtectedPaths(settings.protectedPaths);
      },
      (reason: unknown) => {
        if (mounted.current && protectedPathsGeneration() === started) {
          setFailure(messageOf(reason));
        }
      },
    );
    return () => {
      mounted.current = false;
    };
  }, []);

  // An empty draft disables Add without calling it an error.
  const invalid = draft.trim() === '' ? null : validateProtectedPath(draft, paths);
  const inputError = invalid ?? rejection;
  const message = inputError ?? failure;
  const canAdd = draft.trim() !== '' && invalid === null && !busy;

  async function add(event: FormEvent) {
    event.preventDefault();
    if (!canAdd) return;
    setBusy(true);
    try {
      const settings = await addProtectedPath(draft.trim());
      setProtectedPaths(settings.protectedPaths);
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
      const settings = await removeProtectedPath(path);
      setProtectedPaths(settings.protectedPaths);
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
    <section className="settings-panel glass-panel" aria-label="Protected paths">
      <h2 className="settings-panel__title">Protected paths</h2>
      <p className="settings-panel__hint">Never deleted, whatever a detector finds inside.</p>
      <ul className="path-list">
        {paths.map((path) => (
          <li key={path} className="path-list__item">
            <code className="path-list__path">{path}</code>
            <LockIcon size={13} className="path-list__lock" />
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
      {removed ? (
        <p className="settings-panel__note" role="status">
          Items under a removed path stay locked until the next Scan.
        </p>
      ) : null}
      <form className="path-field" onSubmit={add}>
        <div className="path-field__row">
          <input
            type="text"
            className="path-field__input"
            spellCheck={false}
            autoComplete="off"
            aria-label="Add a protected path"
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

/* Settings: only the Protected paths panel is built; the other panels come later. */
export function Settings() {
  return (
    <div className="settings">
      <Header title="Settings" />
      <div className="settings__grid">
        <div className="settings__column">
          <ProtectedPaths />
        </div>
      </div>
    </div>
  );
}
