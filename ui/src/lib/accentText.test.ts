import { describe, expect, it } from 'vitest';
import { ACCENTS, ACCENT_LINE_RATIO, accentProperties, contrastRatio, FAMILY_SURFACES } from '@krosis/theme-kit';

// Text and icons in the accent take --accent-line, never --accent (theme-kit STYLE.md, tokens): a
// dark accent vanished on the dark window (owner, 2026-12-23, seen in Kairo).
const RAW = /(?<![-\w])(?:(?:color|fill|stroke):|color=\{?)\s*['"`]?var\(--(?:tk-)?accent\s*[,)]/;

describe('the accent as text', () => {
  it('no source uses the raw accent', () => {
    const files = import.meta.glob<string>(['../**/*.{svelte,css,ts}', '!../**/*.test.ts'], { query: '?raw', import: 'default', eager: true });
    expect(Object.keys(files).length).toBeGreaterThan(40);
    // The files are really read, stylesheets included.
    expect(files['../app.css']).toContain('--accent');
    expect(files['./FilesPanel.svelte']).toContain('--accent-line');
    const bad = Object.entries(files).flatMap(([f, text]) =>
      text.split('\n').flatMap((line, i) => (RAW.test(line) ? [`${f}:${i + 1}`] : [])),
    );
    expect(bad).toEqual([]);
  });

  it('the search finds the forms it is for, and leaves fills alone', () => {
    for (const s of ['color: var(--accent);', 'color:var(--accent, #007aff)', 'fill: var(--tk-accent)', "color: 'var(--accent)'", 'style:color="var(--accent)"', "style:color={'var(--accent)'}"]) {
      expect(RAW.test(s), s).toBe(true);
    }
    for (const s of ['background: var(--accent);', 'border-color: var(--accent);', 'accent-color: var(--accent);', 'color: var(--accent-line, var(--accent));', 'color: var(--on-accent);']) {
      expect(RAW.test(s), s).toBe(false);
    }
  });

  it('--accent-line reads on every surface, whatever the accent', () => {
    for (const accent of [...ACCENTS.map((a) => a.hex), '#000000', '#0a0a3c', '#2b2b8c', '#ffe066', '#ffffff']) {
      for (const mode of ['light', 'dark'] as const) {
        const line = accentProperties(accent, mode)['--accent-line'];
        for (const [name, surface] of Object.entries(FAMILY_SURFACES[mode])) {
          expect(contrastRatio(line, surface), `${accent} on ${mode} ${name}`).toBeGreaterThanOrEqual(ACCENT_LINE_RATIO);
        }
      }
    }
  });
});
