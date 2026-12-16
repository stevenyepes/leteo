import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  forgetRememberedChoices,
  isRememberedChoice,
  loadRememberedChoices,
  type RememberedChoice,
  saveRememberedChoices,
} from './remembered';

const choice: RememberedChoice = {
  key: '/home/u/.npm/_cacache\0npm-cache\0npm cache',
  chosen: false,
  seenAt: 1_800_000_000,
};

describe('isRememberedChoice', () => {
  it('accepts a choice', () => {
    expect(isRememberedChoice(choice)).toBe(true);
  });

  it.each([
    null,
    [],
    { ...choice, key: 1 },
    { ...choice, chosen: 'yes' },
    { ...choice, seenAt: 1.5 },
    { key: choice.key, chosen: true },
  ])('refuses %j', (value) => {
    expect(isRememberedChoice(value)).toBe(false);
  });
});

describe('loadRememberedChoices', () => {
  it('calls load_remembered_choices and returns the choices', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([choice]);
    await expect(loadRememberedChoices()).resolves.toEqual([choice]);
    expect(invoke).toHaveBeenLastCalledWith('load_remembered_choices');
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([{ key: 'x' }]);
    await expect(loadRememberedChoices()).rejects.toThrow();
    vi.mocked(invoke).mockResolvedValueOnce({ choices: [] });
    await expect(loadRememberedChoices()).rejects.toThrow();
  });

  it('is an empty list by default', async () => {
    await expect(loadRememberedChoices()).resolves.toEqual([]);
  });
});

describe('saveRememberedChoices', () => {
  it('calls save_remembered_choices with the choices', async () => {
    await saveRememberedChoices([choice]);
    expect(invoke).toHaveBeenLastCalledWith('save_remembered_choices', { choices: [choice] });
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('disk full');
    await expect(saveRememberedChoices([])).rejects.toBe('disk full');
  });
});

describe('forgetRememberedChoices', () => {
  it('calls forget_remembered_choices', async () => {
    await forgetRememberedChoices();
    expect(invoke).toHaveBeenLastCalledWith('forget_remembered_choices');
  });
});
