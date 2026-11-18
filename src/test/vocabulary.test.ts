import { describe, expect, it } from 'vitest';

// Source text of every hand-written file under src/, keyed by path relative to the project root.
const sources = import.meta.glob<string>('/src/**/*.{ts,tsx,css}', {
  query: '?raw',
  import: 'default',
  eager: true,
});

// Built at runtime so this file does not match itself (D22).
const MOCKUP_TERM = ['Demeteo', 'cache'].join(' ');

describe('vocabulary', () => {
  it('sweeps the Category screens among the sources', () => {
    const paths = Object.keys(sources);
    expect(paths.length).toBeGreaterThan(20);
    expect(paths).toEqual(
      expect.arrayContaining([
        '/src/components/BuildArtifacts.tsx',
        '/src/components/CategoryScreen.tsx',
        '/src/components/CategoryTable.tsx',
        '/src/components/Containers.tsx',
        '/src/components/LargeFiles.tsx',
        '/src/components/PackageCaches.tsx',
        '/src/components/SystemApps.tsx',
      ]),
    );
  });

  it("calls the mockup's term an Agent checkout everywhere (D22)", () => {
    const offenders = Object.entries(sources)
      .filter(([, text]) => text.includes(MOCKUP_TERM))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });
});
