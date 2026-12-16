import { invoke } from '@tauri-apps/api/core';

// The user's remembered choices about emerald Items, kept by Rust in the app data dir so
// they outlast a restart (see ../state/selection). The file holds no Safety: a choice is
// applied only to an Item that is emerald in the Scan being seeded.

/** One remembered choice, as the backend keeps it. */
export interface RememberedChoice {
  /** The Item's qualified key, `path\0detector\0label` (../state/itemKey). */
  key: string;
  /** True when the user chose to remove the Item, false when they opted out. */
  chosen: boolean;
  /** When the Item was last chosen or last seen in a Scan, in Unix seconds. */
  seenAt: number;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Whether `value` has the shape of a RememberedChoice. */
export function isRememberedChoice(value: unknown): value is RememberedChoice {
  return (
    isRecord(value) &&
    typeof value.key === 'string' &&
    typeof value.chosen === 'boolean' &&
    typeof value.seenAt === 'number' &&
    Number.isInteger(value.seenAt)
  );
}

/**
 * The remembered choices, bounded by the backend: those of Items not seen for 90 days are
 * dropped. A missing or unreadable file is an empty list. Rejects when the answer is not a
 * list of choices.
 */
export async function loadRememberedChoices(): Promise<RememberedChoice[]> {
  const value = await invoke<unknown>('load_remembered_choices');
  if (!Array.isArray(value) || !value.every(isRememberedChoice)) {
    throw new Error('load_remembered_choices returned choices of an unexpected shape');
  }
  return value;
}

/** Replaces the remembered choices with `choices`; the backend bounds them. */
export async function saveRememberedChoices(choices: readonly RememberedChoice[]): Promise<void> {
  await invoke<unknown>('save_remembered_choices', { choices });
}

/** Forgets every remembered choice; only the remembered-choices file changes. */
export async function forgetRememberedChoices(): Promise<void> {
  await invoke<unknown>('forget_remembered_choices');
}
