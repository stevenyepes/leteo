import { afterEach, describe, expect, it, vi } from 'vitest';
import { copyText } from './clipboard';

// jsdom has no `navigator.clipboard`; each test defines its own and this removes it.
function stubClipboard(value: unknown): void {
  Object.defineProperty(navigator, 'clipboard', { value, configurable: true });
}

afterEach(() => {
  Reflect.deleteProperty(navigator, 'clipboard');
});

describe('copyText', () => {
  it('writes the exact text and resolves true when the clipboard accepts it', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    stubClipboard({ writeText });

    await expect(copyText('export CARGO_TARGET_DIR="$HOME/.cache/cargo-target"')).resolves.toBe(
      true,
    );
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText).toHaveBeenCalledWith('export CARGO_TARGET_DIR="$HOME/.cache/cargo-target"');
  });

  it('resolves false when there is no clipboard', async () => {
    stubClipboard(undefined);

    await expect(copyText('anything')).resolves.toBe(false);
  });

  it('resolves false when the clipboard rejects the write', async () => {
    stubClipboard({ writeText: vi.fn().mockRejectedValue(new Error('not allowed')) });

    await expect(copyText('anything')).resolves.toBe(false);
  });
});
