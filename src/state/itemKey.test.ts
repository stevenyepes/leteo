import { describe, expect, it } from 'vitest';
import { itemKey, itemKeysOf, NO_KEYS, pathOfKey, qualifiedKey } from './itemKey';

function keyed(path: string, detector = 'cargo-target', label = 'Rust target') {
  return { path, detector, label };
}

describe('itemKeysOf', () => {
  it('finds a path two Items in different categories share', () => {
    const shared = '/home/u/.cache/thing';
    const keys = itemKeysOf({
      categories: [
        { items: [keyed(shared, 'cargo-target'), keyed('/w/a')] },
        { items: [keyed(shared, 'pip', 'pip cache')] },
      ],
    });
    expect([...keys.shared]).toEqual([shared]);
    expect(keys.duplicates.size).toBe(0);
  });

  it('finds nothing when every path is unique', () => {
    expect(
      itemKeysOf({ categories: [{ items: [keyed('/w/a'), keyed('/w/b')] }, { items: [] }] }),
    ).toBe(NO_KEYS);
  });

  it('finds the keys still held twice: same path, detector and label', () => {
    const twin = keyed('/var/lib/docker', 'docker', 'Volumes');
    const keys = itemKeysOf({
      categories: [{ items: [twin, keyed('/var/lib/docker', 'docker', 'Unused images'), twin] }],
    });
    expect([...keys.duplicates]).toEqual(['/var/lib/docker\0docker\0Volumes']);
  });
});

describe('itemKey', () => {
  const items = [
    keyed('/var/lib/docker', 'docker', 'Volumes'),
    keyed('/var/lib/docker', 'docker', 'Unused images'),
    keyed('/w/a'),
  ];
  const keys = itemKeysOf({ categories: [{ items }] });

  it('is the path of an Item alone at it', () => {
    expect(itemKey(keyed('/w/a'), keys)).toBe('/w/a');
    expect(itemKey(keyed('/w/a'), NO_KEYS)).toBe('/w/a');
  });

  it('qualifies a shared path with the detector and label, NUL-separated', () => {
    expect(items.map((item) => itemKey(item, keys))).toEqual([
      '/var/lib/docker\0docker\0Volumes',
      '/var/lib/docker\0docker\0Unused images',
      '/w/a',
    ]);
  });
});

describe('pathOfKey', () => {
  it('gives the path of either form', () => {
    expect(pathOfKey('/w/a')).toBe('/w/a');
    expect(pathOfKey('/var/lib/docker\0docker\0Volumes')).toBe('/var/lib/docker');
  });
});

describe('qualifiedKey', () => {
  it('qualifies every Item, shared path or not, as itemKey does a shared one', () => {
    const lone = keyed('/w/a');
    expect(qualifiedKey(lone)).toBe('/w/a\0cargo-target\0Rust target');
    expect(itemKey(lone, NO_KEYS)).toBe('/w/a');
    const shared = keyed('/var/lib/docker', 'docker', 'Volumes');
    const keys = itemKeysOf({ categories: [{ items: [shared, keyed('/var/lib/docker')] }] });
    expect(itemKey(shared, keys)).toBe(qualifiedKey(shared));
    expect(pathOfKey(qualifiedKey(lone))).toBe('/w/a');
  });
});
