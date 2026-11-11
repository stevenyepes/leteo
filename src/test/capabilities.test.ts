import { describe, expect, it } from 'vitest';
import capabilityJson from '../../src-tauri/capabilities/default.json?raw';

// The capability file is the app's security boundary (AGENTS.md §6), so any widening of it fails here.
const capability: unknown = JSON.parse(capabilityJson);

function field(name: string): unknown {
  return typeof capability === 'object' && capability !== null && name in capability
    ? (capability as Record<string, unknown>)[name]
    : undefined;
}

describe('default capability', () => {
  it('applies to the main window only', () => {
    expect(field('windows')).toEqual(['main']);
  });

  it('grants Tauri core defaults and opening steam:// URLs, nothing else', () => {
    expect(field('permissions')).toEqual([
      'core:default',
      { identifier: 'opener:allow-open-url', allow: [{ url: 'steam://*' }] },
    ]);
  });
});
