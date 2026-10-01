import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [react()],
  test: {
    environment: 'jsdom',
    // Vitest blanks every CSS module, `?raw` included, unless it matches here.
    // Only raw imports are let through: the stylesheet tests read the source
    // text, while components importing a stylesheet still get nothing.
    css: { include: [/\.css\?raw$/] },
    globals: true,
    setupFiles: ['./src/test/setup.ts'],
    // Only the release policy test from scripts/: the other scripts/*.test.mjs
    // are node:test probes that checks.sh runs with `node --test`, and Vitest
    // finds no suite in them.
    include: ['src/**/*.test.{ts,tsx}', 'scripts/release-version.test.mjs'],
  },
});
