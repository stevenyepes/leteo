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
    '--accent-emerald',
    '--accent-emerald-glow',
    '--accent-ruby',
    '--accent-ruby-glow',
    '--accent-amber',
    '--accent-amber-glow',
    '--slate-300',
    '--slate-400',
    '--slate-500',
    '--text-primary',
    '--text-secondary',
    '--text-muted',
    '--font-heading',
    '--font-sans',
    '--font-mono',
    '--transition-fast',
    '--transition-normal',
    '--rail-width',
    '--header-height',
    '--space-1',
    '--space-4',
    '--text-xs',
    '--text-base',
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
    ['--slate-500', '64748b'],
  ])('%s is #%s', (name, hex) => {
    expect(tokenValue(name)).toBe(`#${hex}`);
  });

  it('keeps the panel radius at 12px', () => {
    expect(tokenValue('--radius-panel')).toBe('12px');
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
    ['--tone-inert', '--slate-500'],
    ['--tone-primary-glow', '--accent-violet-glow'],
    ['--tone-label', '--slate-400'],
  ])('maps %s to %s', (alias, accent) => {
    expect(tokenValue(alias)).toBe(`var(${accent})`);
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

describe('base stylesheet', () => {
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

  it('draws a 2px solid primary focus ring', () => {
    expect(appCss).toMatch(
      /:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--tone-primary\);[^}]*outline-offset:\s*2px;/,
    );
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
