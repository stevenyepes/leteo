import { describe, expect, it } from 'vitest';
import { getAppInfo } from './appInfo';

describe('getAppInfo', () => {
  it('resolves the version reported by get_app_info', async () => {
    await expect(getAppInfo()).resolves.toEqual({ version: '0.0.0-test' });
  });
});
