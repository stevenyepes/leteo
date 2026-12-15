import { describe, expect, it } from 'vitest';
import indexHtml from '../../index.html?raw';
import tauriConf from '../../src-tauri/tauri.conf.json?raw';
import ofl from '../assets/fonts/OFL.txt?raw';
import mainTsx from '../main.tsx?raw';
import appCss from './app.css?raw';
import fontsCss from './fonts.css?raw';
import tokensCss from './tokens.css?raw';

// Source text of every hand-written file under src/, keyed by path relative to the project root.
const sources = import.meta.glob<string>('/src/**/*.{css,ts,tsx,html,svg}', {
  query: '?raw',
  import: 'default',
  eager: true,
});
const fontFiles = Object.keys(import.meta.glob('/src/assets/fonts/*.woff2'));

const HEX = /#[0-9a-fA-F]{3,8}\b/;
const REMOTE_URL = /https?:\/\//;
const STYLE_PROP = /\bstyle=/;

function rootBlock(css: string): string {
  const match = css.match(/:root\s*\{([\s\S]*?)\n\}/);
  if (!match) throw new Error('tokens.css has no :root block');
  return match[1];
}

function tokenValue(name: string): string | undefined {
  const match = rootBlock(tokensCss).match(new RegExp(`(?:^|\\s)${name}:\\s*([^;]+);`));
  return match?.[1].trim();
}

describe('tokens.css', () => {
  it.each([
    '--bg-app',
    '--bg-sidebar',
    '--bg-well',
    '--bg-panel',
    '--bg-panel-hover',
    '--bg-input',
    '--border-glass',
    '--border-glass-focus',
    '--radius-panel',
    '--accent-violet',
    '--accent-violet-glow',
    '--accent-cyan',
    '--accent-cyan-glow',
    '--accent-cyan-tint',
    '--accent-cyan-edge',
    '--accent-emerald',
    '--accent-emerald-glow',
    '--accent-emerald-400',
    '--accent-emerald-tint',
    '--accent-emerald-wash',
    '--accent-emerald-legend',
    '--accent-emerald-edge',
    '--accent-ruby',
    '--accent-ruby-glow',
    '--accent-ruby-tint',
    '--accent-ruby-wash',
    '--accent-sheet-backdrop',
    '--accent-amber',
    '--accent-amber-glow',
    '--accent-amber-400',
    '--accent-amber-200',
    '--accent-amber-wash',
    '--accent-amber-edge',
    '--accent-gray-700',
    '--accent-gray-600',
    '--accent-violet-200',
    '--accent-violet-300',
    '--accent-violet-600',
    '--accent-violet-tint',
    '--accent-violet-halo',
    '--accent-violet-ring',
    '--accent-violet-faint',
    '--slate-300',
    '--slate-400',
    '--text-primary',
    '--text-secondary',
    '--text-muted',
    '--text-control',
    '--text-on-primary',
    '--border-hairline',
    '--border-control',
    '--tone-selected',
    '--tone-selected-text',
    '--tone-primary-fill',
    '--tone-primary-halo',
    '--tone-focus',
    '--tone-decision-text',
    '--tone-brand',
    '--tone-brand-fill',
    '--tone-brand-edge',
    '--tone-safe-halo',
    '--tone-kept',
    '--tone-safe-bright',
    '--tone-safe-fill',
    '--tone-safe-edge',
    '--tone-free-fill',
    '--tone-free-legend',
    '--tone-decision-fill',
    '--tone-note-fill',
    '--tone-note-edge',
    '--tone-note-title',
    '--tone-hint-fill',
    '--tone-hint-edge',
    '--tone-error-fill',
    '--tone-error-icon-fill',
    '--tone-sheet-backdrop',
    '--tone-card-selected',
    '--tone-toggle-edge',
    '--tone-tag-fill',
    '--tone-tag-text',
    '--tone-surface',
    '--tone-surface-edge',
    '--tone-surface-hover',
    '--tone-text',
    '--tone-subtle',
    '--tone-muted',
    '--tone-control',
    '--tone-on-primary',
    '--accent-violet-wash',
    '--accent-emerald-halo',
    '--brand-tile-size',
    '--font-heading',
    '--font-sans',
    '--font-mono',
    '--transition-fast',
    '--transition-normal',
    '--rail-width',
    '--header-height',
    '--control-height',
    '--rail-item-pad-y',
    '--space-1',
    '--space-4',
    '--text-2xs',
    '--text-xs',
    '--text-base',
    '--text-3xl',
    '--tracking-wordmark',
    '--radius-item',
    '--radius-control',
    '--radius-field',
  ])('defines %s under :root', (name) => {
    expect(tokenValue(name)).toBeTruthy();
  });

  it.each([
    ['--bg-app', '08090c'],
    ['--bg-sidebar', '0d0f14'],
    ['--bg-well', '050608'],
    ['--accent-violet', '8b5cf6'],
    ['--accent-cyan', '06b6d4'],
    ['--accent-emerald', '10b981'],
    ['--accent-ruby', 'ef4444'],
    ['--accent-amber', 'f59e0b'],
    ['--slate-300', 'cbd5e1'],
    ['--slate-400', '94a3b8'],
    ['--accent-violet-200', 'ddd6fe'],
    ['--accent-violet-300', 'c4b5fd'],
    ['--accent-violet-600', '7c3aed'],
    ['--accent-amber-400', 'fbbf24'],
    ['--accent-amber-200', 'fde68a'],
    ['--accent-emerald-400', '34d399'],
    ['--accent-ruby-300', 'fca5a5'],
    ['--accent-gray-700', '374151'],
    ['--accent-gray-600', '4b5563'],
    ['--text-control', 'd1d5db'],
    ['--text-on-primary', 'ffffff'],
  ])('%s is #%s', (name, hex) => {
    expect(tokenValue(name)).toBe(`#${hex}`);
  });

  it('keeps the panel radius at 12px', () => {
    expect(tokenValue('--radius-panel')).toBe('12px');
  });

  // Layout, measured from docs/design/overview.dc.html (header height derived from the
  // heading stack at line-height 1.5: 22 + 36 + 4 + 18 + 22).
  it.each([
    ['--rail-width', '232px'],
    ['--header-height', '102px'],
    ['--control-height', '40px'],
    ['--rail-item-pad-y', '9px'],
    ['--space-1', '4px'],
    ['--space-1-5', '6px'],
    ['--space-2', '8px'],
    ['--space-2-5', '10px'],
    ['--space-3', '12px'],
    ['--space-3-5', '14px'],
    ['--space-4', '16px'],
    ['--space-5', '20px'],
    ['--space-5-5', '22px'],
    ['--space-6', '24px'],
    ['--space-8', '32px'],
    ['--text-2xs', '11px'],
    ['--text-xs', '12px'],
    ['--text-sm', '12px'],
    ['--text-md', '13px'],
    ['--text-base', '14px'],
    ['--text-lg', '16px'],
    ['--text-xl', '18px'],
    ['--text-2xl', '24px'],
    ['--text-3xl', '32px'],
    ['--tracking-label', '0.14em'],
    ['--tracking-wordmark', '0.01em'],
    ['--radius-item', '8px'],
    ['--radius-control', '9px'],
    ['--radius-field', '10px'],
    ['--radius-panel', '12px'],
  ])('layout token %s is %s', (name, value) => {
    expect(tokenValue(name)).toBe(value);
  });

  // Translucent colours, measured from the canvas artboards (hex ones are above).
  it.each([
    ['--accent-violet-tint', 'rgba(139, 92, 246, 0.1)'],
    ['--accent-violet-halo', 'rgba(139, 92, 246, 0.35)'],
    ['--accent-violet-ring', 'rgba(139, 92, 246, 0.7)'],
    ['--accent-amber-glow', 'rgba(245, 158, 11, 0.1)'],
    ['--accent-violet-wash', 'rgba(139, 92, 246, 0.15)'],
    ['--accent-emerald-halo', 'rgba(16, 185, 129, 0.6)'],
    ['--accent-emerald-tint', 'rgba(16, 185, 129, 0.1)'],
    ['--accent-emerald-edge', 'rgba(16, 185, 129, 0.3)'],
    ['--accent-emerald-wash', 'rgba(16, 185, 129, 0.18)'],
    ['--accent-emerald-legend', 'rgba(16, 185, 129, 0.45)'],
    ['--accent-amber-wash', 'rgba(245, 158, 11, 0.08)'],
    ['--accent-amber-edge', 'rgba(245, 158, 11, 0.25)'],
    ['--accent-violet-faint', 'rgba(139, 92, 246, 0.06)'],
    ['--accent-cyan-tint', 'rgba(6, 182, 212, 0.1)'],
    ['--accent-cyan-edge', 'rgba(6, 182, 212, 0.3)'],
    ['--accent-ruby-tint', 'rgba(239, 68, 68, 0.1)'],
    ['--accent-ruby-wash', 'rgba(239, 68, 68, 0.12)'],
    ['--accent-sheet-backdrop', 'rgba(0, 0, 0, 0.6)'],
    ['--border-glass-focus', 'rgba(139, 92, 246, 0.4)'],
    ['--border-hairline', 'rgba(255, 255, 255, 0.06)'],
    ['--border-control', 'rgba(255, 255, 255, 0.1)'],
  ])('colour token %s is %s', (name, value) => {
    expect(tokenValue(name)).toBe(value);
  });

  it('no longer defines --slate-500, which the canvas never draws', () => {
    expect(tokenValue('--slate-500')).toBeUndefined();
  });

  it.each([
    ['--font-heading', 'Outfit'],
    ['--font-sans', 'Inter'],
    ['--font-mono', 'Fira Code'],
  ])('%s leads with %s and has a fallback', (name, family) => {
    const stack = tokenValue(name) ?? '';
    expect(stack.startsWith(`"${family}"`)).toBe(true);
    expect(stack.split(',').length).toBeGreaterThan(1);
  });

  it.each([
    ['--tone-safe', '--accent-emerald'],
    ['--tone-decision', '--accent-amber'],
    ['--tone-primary', '--accent-violet'],
    ['--tone-hint', '--accent-cyan'],
    ['--tone-error', '--accent-ruby'],
    ['--tone-inert', '--text-muted'],
    ['--tone-primary-glow', '--accent-violet-glow'],
    ['--tone-label', '--slate-400'],
    ['--tone-selected', '--accent-violet-tint'],
    ['--tone-selected-text', '--accent-violet-200'],
    ['--tone-primary-fill', '--accent-violet-600'],
    ['--tone-primary-halo', '--accent-violet-halo'],
    ['--tone-focus', '--accent-violet-ring'],
    ['--tone-decision-text', '--accent-amber-400'],
    ['--tone-brand', '--accent-violet-300'],
    ['--tone-brand-fill', '--accent-violet-wash'],
    ['--tone-brand-edge', '--border-glass-focus'],
    ['--tone-safe-halo', '--accent-emerald-halo'],
    ['--tone-kept', '--accent-gray-700'],
    ['--tone-safe-bright', '--accent-emerald-400'],
    ['--tone-safe-fill', '--accent-emerald-tint'],
    ['--tone-safe-edge', '--accent-emerald-edge'],
    ['--tone-free-fill', '--accent-emerald-wash'],
    ['--tone-free-legend', '--accent-emerald-legend'],
    ['--tone-decision-fill', '--accent-amber-glow'],
    ['--tone-note-fill', '--accent-amber-wash'],
    ['--tone-note-edge', '--accent-amber-edge'],
    ['--tone-note-title', '--accent-amber-200'],
    ['--tone-hint-fill', '--accent-cyan-tint'],
    ['--tone-hint-edge', '--accent-cyan-edge'],
    ['--tone-error-fill', '--accent-ruby-tint'],
    ['--tone-error-icon-fill', '--accent-ruby-wash'],
    ['--tone-error-text', '--accent-ruby-300'],
    ['--tone-error-edge', '--accent-ruby-line'],
    ['--tone-sheet-backdrop', '--accent-sheet-backdrop'],
    ['--tone-card-selected', '--accent-violet-faint'],
    ['--tone-toggle-edge', '--accent-gray-600'],
    ['--tone-tag-fill', '--border-glass'],
    ['--tone-tag-text', '--slate-300'],
    ['--tone-surface', '--bg-panel'],
    ['--tone-surface-edge', '--border-glass'],
    ['--tone-surface-hover', '--bg-panel-hover'],
    ['--tone-text', '--text-primary'],
    ['--tone-subtle', '--text-secondary'],
    ['--tone-muted', '--text-muted'],
    ['--tone-control', '--text-control'],
    ['--tone-on-primary', '--text-on-primary'],
  ])('maps %s to %s', (alias, accent) => {
    expect(tokenValue(alias)).toBe(`var(${accent})`);
  });
});

// WCAG 2.x relative luminance and contrast ratio, for the colours tokens.css defines.
type Rgb = readonly [number, number, number];

function hexOf(name: string): Rgb {
  const value = tokenValue(name) ?? '';
  const match = value.match(/^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i);
  if (!match) throw new Error(`${name} is not a six-digit hex colour: ${value}`);
  return [parseInt(match[1], 16), parseInt(match[2], 16), parseInt(match[3], 16)];
}

function rgbaOf(name: string): { rgb: Rgb; alpha: number } {
  const value = tokenValue(name) ?? '';
  const match = value.match(/^rgba\((\d+), (\d+), (\d+), ([\d.]+)\)$/);
  if (!match) throw new Error(`${name} is not an rgba() colour: ${value}`);
  return { rgb: [Number(match[1]), Number(match[2]), Number(match[3])], alpha: Number(match[4]) };
}

/** A translucent token laid over an opaque ground. */
function over(name: string, ground: Rgb): Rgb {
  const { rgb, alpha } = rgbaOf(name);
  const mix = (i: 0 | 1 | 2) => rgb[i] * alpha + ground[i] * (1 - alpha);
  return [mix(0), mix(1), mix(2)];
}

function luminance(rgb: Rgb): number {
  const [r, g, b] = rgb.map((channel) => {
    const c = channel / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe('text contrast', () => {
  const app = hexOf('--bg-app');
  const panel = over('--bg-panel', app);
  const grounds: [string, Rgb][] = [
    ['--bg-app', app],
    ['--bg-sidebar', hexOf('--bg-sidebar')],
    ['--bg-well', hexOf('--bg-well')],
    ['--bg-panel over --bg-app', panel],
    ['--bg-panel-hover over --bg-panel', over('--bg-panel-hover', panel)],
  ];

  it.each(grounds)('gives muted text at least WCAG AA 4.5:1 on %s', (_, ground) => {
    expect(contrast(hexOf('--text-muted'), ground)).toBeGreaterThanOrEqual(4.5);
  });

  it('keeps muted text dimmer than secondary text, so the hierarchy holds', () => {
    expect(luminance(hexOf('--text-muted'))).toBeLessThan(luminance(hexOf('--text-secondary')));
  });

  it('matches the ratios tokens.css quotes', () => {
    expect(contrast(hexOf('--text-muted'), app).toFixed(2)).toBe('6.43');
    expect(contrast(hexOf('--text-muted'), panel).toFixed(2)).toBe('5.91');
  });
});

describe('type sizes', () => {
  // Every rule of app.css as [selector, declarations].
  const rules = [...appCss.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(
    (match) => [match[1].trim().split('\n').pop() ?? '', match[2]] as const,
  );

  it('sets no content text under 12px: --text-xs is 12px', () => {
    expect(Number.parseInt(tokenValue('--text-xs') ?? '', 10)).toBeGreaterThanOrEqual(12);
  });

  // An 11px uppercase mono label has ~7.6px capitals, taller than a 12px Inter x-height.
  it('keeps --text-2xs for uppercase labels and badges only', () => {
    const small = rules.filter(([, body]) => body.includes('var(--text-2xs)'));
    expect(small.length).toBeGreaterThan(0);
    const offenders = small
      .filter(
        ([selector, body]) =>
          !/text-transform:\s*uppercase/.test(body) && selector !== '.trend__tick-label',
      )
      .map(([selector]) => selector);
    expect(offenders).toEqual([]);
  });
});

describe('hex colour literals', () => {
  it('appear only in tokens.css', () => {
    const offenders = Object.entries(sources)
      .filter(([path]) => path !== '/src/styles/tokens.css')
      .filter(([, text]) => HEX.test(text))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });

  it('are what tokens.css is made of', () => {
    expect(HEX.test(tokensCss)).toBe(true);
  });
});

describe('style= props', () => {
  it('appear in no component under src/', () => {
    const offenders = Object.entries(sources)
      .filter(([path]) => path.endsWith('.tsx') && !path.endsWith('.test.tsx'))
      .filter(([, text]) => STYLE_PROP.test(text))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });
});

describe('fonts', () => {
  const families = ['Outfit', 'Inter', 'Fira Code'];
  const faces = fontsCss.match(/@font-face\s*\{[^}]*\}/g) ?? [];

  it.each(families)('declares @font-face for %s', (family) => {
    expect(faces.some((face) => face.includes(`font-family: "${family}"`))).toBe(true);
  });

  it('points every face at a bundled woff2 with font-display: swap', () => {
    expect(faces).toHaveLength(10);
    for (const face of faces) {
      expect(face).toMatch(/font-display:\s*swap;/);
      const url = face.match(/url\("\.\.\/assets\/fonts\/([\w-]+\.woff2)"\) format\("woff2"\)/);
      expect(url, face).not.toBeNull();
      expect(fontFiles).toContain(`/src/assets/fonts/${url?.[1]}`);
    }
  });

  it('bundles exactly the ten latin woff2 files', () => {
    expect(fontFiles.map((path) => path.split('/').pop()).sort()).toEqual(
      [
        'fira-code-latin-400-normal.woff2',
        'fira-code-latin-500-normal.woff2',
        ...[400, 500, 600, 700].map((w) => `inter-latin-${w}-normal.woff2`),
        ...[400, 500, 600, 700].map((w) => `outfit-latin-${w}-normal.woff2`),
      ].sort(),
    );
  });

  it('ships the SIL OFL 1.1 with each family copyright', () => {
    expect(ofl).toContain('SIL OPEN FONT LICENSE Version 1.1');
    for (const owner of ['Inter Project', 'Outfit Project', 'Fira Code Project']) {
      expect(ofl).toContain(`The ${owner} Authors`);
    }
  });
});

describe('no remote styles or fonts', () => {
  it('index.html references no http(s) URL', () => {
    expect(REMOTE_URL.test(indexHtml)).toBe(false);
  });

  it('no CSS or source file under src/ references an http(s) URL', () => {
    const offenders = Object.entries(sources)
      .filter(([, text]) => REMOTE_URL.test(text))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });
});

function stylesheetRules(cssSource: string) {
  const css = cssSource.replace(/\/\*[\s\S]*?\*\//g, '');
  const frames: { selector: string; bodyStart: number; mediaQuery: string | null }[] = [];
  const rules: { selector: string; body: string; mediaQuery: string | null }[] = [];
  let boundary = 0;

  for (let index = 0; index < css.length; index += 1) {
    if (css[index] === '{') {
      const selector = css.slice(boundary, index).trim();
      frames.push({
        selector,
        bodyStart: index + 1,
        mediaQuery: selector.startsWith('@media')
          ? selector
          : (frames[frames.length - 1]?.mediaQuery ?? null),
      });
      boundary = index + 1;
    } else if (css[index] === '}') {
      const frame = frames.pop();
      if (frame) {
        rules.push({
          selector: frame.selector,
          body: css.slice(frame.bodyStart, index),
          mediaQuery: frame.mediaQuery,
        });
      }
      boundary = index + 1;
    }
  }

  return rules;
}

describe('base stylesheet', () => {
  it('lets preflight result tones override a gated Step icon', () => {
    const rules = stylesheetRules(appCss);
    const gatedIndex = rules.findIndex(
      (rule) =>
        rule.selector.includes('.review-sheet__step-icon') &&
        rule.selector.includes('.review-sheet__step--gated'),
    );
    expect(gatedIndex).toBeGreaterThanOrEqual(0);
    const classSpecificity = (selector: string) =>
      (selector.replace(/:where\([^)]*\)/g, '').match(/\.[\w-]+/g) ?? []).length;
    const gatedSpecificity = classSpecificity(rules[gatedIndex].selector);
    for (const tone of ['safe', 'inert', 'decision', 'error']) {
      const toneIndex = rules.findIndex(
        (rule) => rule.selector === `.review-sheet__step-icon--${tone}`,
      );
      expect(toneIndex).toBeGreaterThan(gatedIndex);
      expect(classSpecificity(rules[toneIndex].selector)).toBeGreaterThanOrEqual(gatedSpecificity);
      expect(rules[toneIndex].body).toMatch(/color:\s*var\(--tone-/);
      expect(rules[toneIndex].body).toMatch(/background:\s*var\(--tone-/);
    }
  });

  it('stretches the review sheet to full height and wraps its Plan error', () => {
    const rules = stylesheetRules(appCss);
    const body = (selector: string) =>
      rules.find((rule) => rule.selector === selector && rule.mediaQuery === null)?.body ?? '';
    const sheet = body('.review-sheet');
    expect(sheet).toMatch(/top:\s*0;/);
    expect(sheet).toMatch(/bottom:\s*0;/);
    expect(sheet).toMatch(/(?:^|\s)height:\s*auto;/);
    expect(sheet).toMatch(/width:\s*min\(max\(760px,/);
    expect(body('.review-sheet__error')).toMatch(/overflow-wrap:\s*anywhere;/);
  });

  it('fits the capacity gaps inside the bar width', () => {
    const rules = stylesheetRules(appCss);
    const barRule = rules.find(
      (rule) => rule.selector === '.capacity__bar' && rule.mediaQuery === null,
    );
    const segmentRule = rules.find(
      (rule) => rule.selector === '.capacity__segment' && rule.mediaQuery === null,
    );
    expect(barRule?.body).toMatch(/--capacity-gap:\s*calc\(var\(--space-1\)\s*\/\s*2\)\s*;/);
    const gapVariable = /(?:^|;)\s*gap:\s*var\((--[\w-]+)\)\s*;/.exec(barRule?.body ?? '')?.[1];
    expect(gapVariable).toBe('--capacity-gap');
    expect(segmentRule?.body).toContain(
      `width: calc(var(--share, 0) * (100% - 2 * var(${gapVariable})));`,
    );
  });

  it('animates capacity shares except when reduced motion is requested', () => {
    const rules = stylesheetRules(appCss);
    expect(
      rules.some(
        (rule) =>
          rule.selector === '.capacity__segment' &&
          rule.mediaQuery === null &&
          /(?:^|;)\s*transition:\s*width var\(--transition-smooth\)\s*;/.test(rule.body),
      ),
    ).toBe(true);
    expect(
      rules.some(
        (rule) =>
          rule.selector === '.capacity__segment' &&
          rule.mediaQuery === '@media (prefers-reduced-motion: reduce)' &&
          /(?:^|;)\s*transition:\s*none\s*;/.test(rule.body),
      ),
    ).toBe(true);
  });

  describe('Run screen motion', () => {
    const REDUCED_MOTION = '@media (prefers-reduced-motion: reduce)';
    const RUN_SCREEN = /\.(run-[\w-]*|button--danger)\b/;
    const MOTION = /(?:^|;)\s*((?:animation|transition)(?:-[\w-]+)?)\s*:\s*([^;]+)/g;
    // The only motion the Run screen is allowed: the running ring, the Reconciliation bar and
    // the settle wait's progress fill.
    const ALLOWED = [
      { selector: '.run-step__disc--ring-spin', property: 'animation' },
      { selector: '.run-reconciliation__segment', property: 'transition' },
      { selector: '.run-reconciliation__progress-fill', property: 'transition' },
    ];

    function motionDeclarations() {
      return stylesheetRules(appCss)
        .filter((rule) => !rule.selector.startsWith('@') && RUN_SCREEN.test(rule.selector))
        .flatMap((rule) =>
          [...rule.body.matchAll(MOTION)].map(([, property, value]) => ({
            selector: rule.selector,
            mediaQuery: rule.mediaQuery,
            property,
            value: value.trim(),
          })),
        );
    }

    it('spins the running ring and grows the Reconciliation and settle bars, all off under reduced motion', () => {
      const declarations = motionDeclarations();
      expect(declarations).toContainEqual({
        selector: '.run-step__disc--ring-spin',
        mediaQuery: null,
        property: 'animation',
        value: 'run-step-spin 1s linear infinite',
      });
      expect(declarations).toContainEqual({
        selector: '.run-reconciliation__segment',
        mediaQuery: null,
        property: 'transition',
        value: 'width var(--transition-smooth)',
      });
      expect(declarations).toContainEqual({
        selector: '.run-reconciliation__progress-fill',
        mediaQuery: null,
        property: 'transition',
        value: 'width var(--transition-smooth)',
      });
      for (const { selector, property } of ALLOWED) {
        expect(declarations).toContainEqual({
          selector,
          mediaQuery: REDUCED_MOTION,
          property,
          value: 'none',
        });
      }
    });

    it('moves nothing else on the Run screen', () => {
      const stray = motionDeclarations().filter(
        ({ selector, property, value }) =>
          value !== 'none' &&
          !ALLOWED.some(
            (allowed) => allowed.selector === selector && allowed.property === property,
          ),
      );
      expect(stray).toEqual([]);
    });
  });

  it('moves nothing in the trend chart or the Privileged actions list', () => {
    const moving = stylesheetRules(appCss)
      .filter((rule) => /\.(trend|audit)(__[\w-]+)?\b/.test(rule.selector))
      .filter((rule) => /(?:^|;)\s*(animation|transition)(-[\w-]+)?\s*:/.test(rule.body))
      .map((rule) => rule.selector);
    expect(moving).toEqual([]);
  });

  it('reads every value through a token', () => {
    expect(appCss).toMatch(/background(-color)?:\s*var\(--bg-app\)/);
    expect(appCss).toMatch(/font-family:\s*var\(--font-sans\)/);
    expect(appCss).toMatch(/color-scheme:\s*dark/);
    expect(appCss).toMatch(/\.glass-panel\s*\{[^}]*backdrop-filter:\s*blur\(12px\)/);
    expect(appCss).toMatch(/\.mono\s*\{[^}]*font-family:\s*var\(--font-mono\)/);
  });

  it('colours through tone aliases, never a raw accent or slate token', () => {
    expect(appCss).not.toMatch(/var\(--(accent|slate)-/);
  });

  it('draws a 2px solid focus ring in the violet ring tone', () => {
    expect(appCss).toMatch(
      /:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--tone-focus\);[^}]*outline-offset:\s*2px;/,
    );
    expect(tokenValue('--tone-focus')).toBe('var(--accent-violet-ring)');
    expect(tokenValue('--accent-violet-ring')).toBe('rgba(139, 92, 246, 0.7)');
  });

  // Canvas details measured from docs/design/overview.dc.html.
  it('draws the brand tile as a 30px violet-tinted, bordered square at the control radius', () => {
    expect(tokenValue('--brand-tile-size')).toBe('30px');
    const rule = appCss.match(/\.rail__brand-tile\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(rule).toMatch(/width:\s*var\(--brand-tile-size\);/);
    expect(rule).toMatch(/height:\s*var\(--brand-tile-size\);/);
    expect(rule).toMatch(/border-radius:\s*var\(--radius-control\);/);
    expect(rule).toMatch(/background-color:\s*var\(--tone-brand-fill\);/);
    expect(rule).toMatch(/border:\s*1px solid var\(--tone-brand-edge\);/);
    expect(rule).toMatch(/justify-content:\s*center;/);
  });

  it('sets no weight on .label, as the canvas section labels set none', () => {
    const rule = appCss.match(/\.label\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(rule).not.toMatch(/font-weight/);
  });

  it('gives the Volume dot the emerald glow', () => {
    const rule = appCss.match(/\.volume-picker__dot\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(rule).toMatch(/box-shadow:\s*0 0 var\(--space-2\) var\(--tone-safe-halo\);/);
  });

  it('never uses a spacing token as a border radius', () => {
    expect(appCss).not.toMatch(/border-radius:[^;]*var\(--space-/);
  });

  it('is imported by main.tsx after fonts.css and tokens.css', () => {
    const order = ['./styles/fonts.css', './styles/tokens.css', './styles/app.css'].map((path) =>
      mainTsx.indexOf(`import '${path}'`),
    );
    expect(order.every((index) => index >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
  });
});

describe('content security policy', () => {
  const { security } = JSON.parse(tauriConf).app;
  const styleSrc = (csp: string) => csp.match(/style-src([^;]*)/)?.[1].trim();

  it('keeps inline styles out of the production bundle', () => {
    expect(styleSrc(security.csp)).toBe("'self'");
  });

  it('allows inline styles only in dev, for Vite HMR, and otherwise matches production', () => {
    expect(styleSrc(security.devCsp)).toBe("'self' 'unsafe-inline'");
    expect(security.devCsp.replace(" 'unsafe-inline'", '')).toBe(security.csp);
  });
});
