import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (cmd: string): Promise<unknown> => {
    switch (cmd) {
      case 'get_app_info':
        return { version: '0.0.0-test' };
      default:
        throw new Error(`unmocked Tauri command: ${cmd}`);
    }
  }),
}));

afterEach(() => {
  cleanup();
});
