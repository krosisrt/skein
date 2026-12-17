import { describe, expect, it } from 'vitest';
import {
  contentColors,
  describeTerminal,
  dimInactive,
  SKEIN_DIM_INACTIVE,
  terminalOptions,
  terminalSetting,
  tintedBackground,
} from './theme';

// M2's three themes as they shipped (main 8e41617, ui/src/lib/theme.ts): TK3's "done when" is
// that the terminal looks the same after moving to theme-kit.
const darkTheme = {
  background: '#0e0e0e',
  foreground: '#e8e8e8',
  cursor: '#e8e8e8',
  cursorAccent: '#0e0e0e',
  selectionBackground: '#4a4a4a',
  selectionInactiveBackground: '#333333',
  scrollbarSliderBackground: 'rgba(160,160,160,0.25)',
  scrollbarSliderHoverBackground: 'rgba(160,160,160,0.4)',
  scrollbarSliderActiveBackground: 'rgba(160,160,160,0.5)',
  black: '#1c1c1c',
  red: '#ef6b6b',
  green: '#7fcf95',
  yellow: '#e0a84e',
  blue: '#8fb8e8',
  magenta: '#c9a2ff',
  cyan: '#6cc5ff',
  white: '#d0d0d0',
  brightBlack: '#6b6b6b',
  brightRed: '#ff8f8f',
  brightGreen: '#9fe0b0',
  brightYellow: '#f0c47a',
  brightBlue: '#b0cff0',
  brightMagenta: '#dcc0ff',
  brightCyan: '#9ad8ff',
  brightWhite: '#ffffff',
};

const lightTheme = {
  background: '#fafafa',
  foreground: '#1f1f1f',
  cursor: '#1f1f1f',
  cursorAccent: '#fafafa',
  selectionBackground: '#cfcfcf',
  selectionInactiveBackground: '#e2e2e2',
  black: '#1f1f1f',
  red: '#c43c3c',
  green: '#2f8a4f',
  yellow: '#9a6a10',
  blue: '#2f62a8',
  magenta: '#8a4fc4',
  cyan: '#1f7f9f',
  white: '#d8d8d8',
  brightBlack: '#6b6b6b',
  brightRed: '#d95555',
  brightGreen: '#3fa064',
  brightYellow: '#b07e1a',
  brightBlue: '#4278c2',
  brightMagenta: '#a066d9',
  brightCyan: '#2c97b8',
  brightWhite: '#ffffff',
};

/** Night: the dark set on pure black, for OLED and dim rooms. */
const nightTheme = { ...darkTheme, background: '#000000', cursorAccent: '#000000', black: '#121212' };

/** The new theme's values for every key M2 set. */
function same(theme: Record<string, unknown>, m2: Record<string, string>) {
  for (const [k, v] of Object.entries(m2)) expect([k, String(theme[k]).toLowerCase()]).toEqual([k, v.toLowerCase()]);
}

describe('M2 themes look the same', () => {
  // As the Rust side reads `theme = "…"` (settings.rs Terminal::from_theme).
  const m2 = {
    dark: { follow: 'fixed', fixed: 'graphite-dark' },
    light: { follow: 'fixed', fixed: 'graphite-light' },
    night: { follow: 'fixed', fixed: 'graphite-dark', overrides: { fixed: { background: '#000000', ansi: { black: '#121212' } } } },
  };
  it('dark, light and night, whatever the interface', () => {
    for (const ui of ['dark', 'light'] as const) {
      same(terminalOptions(m2.dark, ui).theme, darkTheme);
      same(terminalOptions(m2.light, ui).theme, lightTheme);
      same(terminalOptions(m2.night, ui).theme, nightTheme);
    }
  });
  it('skein’s own: dark with a dark interface, light with a light one', () => {
    same(terminalOptions(undefined, 'dark').theme, darkTheme);
    same(terminalOptions(undefined, 'light').theme, lightTheme);
  });
  it('16-255 from xterm’s own table; the contrast guard at 4.5 unless a setting says otherwise', () => {
    const o = terminalOptions(undefined, 'dark', 'JetBrains Mono', 13);
    expect(o.theme.extendedAnsi).toBeUndefined();
    expect(o.minimumContrastRatio).toBe(4.5);
    expect(terminalOptions({ min_contrast: 1 }, 'dark').minimumContrastRatio).toBe(1);
    expect(o.fontFamily).toBe("'JetBrains Mono', ui-monospace, Menlo, 'DejaVu Sans Mono', monospace");
    expect(o.fontSize).toBe(13);
  });
});

describe('contentColors and terminalSetting', () => {
  it('missing or wrong values are skein’s own', () => {
    const d = contentColors({ follow: 'sometimes', dark: 5, min_contrast: 40, palette_256: 'x' });
    expect(d).toEqual(contentColors(undefined));
    expect(d.dark.scheme).toBe('graphite-dark');
    expect(terminalSetting(d)).toEqual({});
    expect(d.minContrast).toBe(4.5);
    // Off is a choice of its own, so it is written.
    expect(terminalSetting({ ...d, minContrast: 1 })).toEqual({ min_contrast: 1 });
  });
  it('writes only what differs from skein’s own, and no empty overrides', () => {
    const c = contentColors(undefined);
    c.follow = 'fixed';
    c.fixed = { scheme: 'nord', overrides: { background: '#000000', ansi: {} } };
    c.dark = { scheme: 'graphite-dark', overrides: { ansi: {} } };
    c.minContrast = 7;
    c.palette256 = 'generated';
    expect(terminalSetting(c)).toEqual({
      follow: 'fixed',
      fixed: 'nord',
      overrides: { fixed: { background: '#000000', ansi: {} } },
      min_contrast: 7,
      palette_256: 'generated',
    });
    const back = contentColors(terminalSetting(c));
    expect(back.fixed).toEqual(c.fixed);
    expect(back.dark).toEqual({ scheme: 'graphite-dark' });
  });
  it('the terminal opacity: the window’s unless a number is set', () => {
    expect(contentColors(undefined).opacity).toBe('window');
    expect(contentColors({ opacity: 'half' }).opacity).toBe('window');
    const c = contentColors({ opacity: 72 });
    expect(c.opacity).toBe(70);
    expect(terminalSetting(c)).toEqual({ opacity: 70 });
    c.opacity = 'window';
    expect(terminalSetting(c)).toEqual({});
  });
  it('below 100 % xterm’s own background is transparent, and opaque at 100 %', () => {
    const solid = terminalOptions(undefined, 'dark');
    expect(solid.allowTransparency).toBe(false);
    expect(String(solid.theme.background).toLowerCase()).toBe('#0e0e0e');
    const clear = terminalOptions(undefined, 'dark', undefined, undefined, 30);
    expect(clear.allowTransparency).toBe(true);
    expect(String(clear.theme.background).toLowerCase()).toBe('#0e0e0e00');
  });
  it('a 16-255 edit reaches xterm', () => {
    const o = terminalOptions({ overrides: { dark: { palette: { 208: '#ff8700' } } } }, 'dark');
    expect(o.theme.extendedAnsi?.[208 - 16]).toBe('#ff8700');
  });
  it('describes a setting', () => {
    expect(describeTerminal(undefined)).toBe('graphite-dark / graphite-light (follows the interface)');
    expect(describeTerminal({ follow: 'fixed', fixed: 'nord', min_contrast: 7, overrides: { fixed: { background: '#000' } } })).toBe(
      'nord, with changes, contrast 7:1',
    );
  });
});

describe('inactive splits and group tints (TK5)', () => {
  it("reads dim_inactive from 0 to 0.9, and Skein's own otherwise", () => {
    expect(dimInactive({ dim_inactive: 0 })).toBe(0);
    expect(dimInactive({ dim_inactive: 0.5 })).toBe(0.5);
    for (const bad of [undefined, {}, { dim_inactive: 2 }, { dim_inactive: -1 }, { dim_inactive: 'x' }]) {
      expect(dimInactive(bad)).toBe(SKEIN_DIM_INACTIVE);
    }
  });

  it('leans the background towards the group colour by the amount, capped at half', () => {
    expect(tintedBackground('#000000', '#ff0000', 0.08)).toBe('#140000');
    expect(tintedBackground('#000000', '#ff0000', 0.9)).toBe(tintedBackground('#000000', '#ff0000', 0.5));
  });

  it('leaves the background alone without a colour or an amount', () => {
    expect(tintedBackground('#101010', null, 0.08)).toBe('#101010');
    expect(tintedBackground('#101010', 'red', 0.08)).toBe('#101010');
    expect(tintedBackground('#101010', '#ff0000', undefined)).toBe('#101010');
    expect(tintedBackground('#101010', '#ff0000', 0)).toBe('#101010');
  });

  it('draws a tinted background through the terminal options', () => {
    expect(terminalOptions({ follow: 'fixed', fixed: 'graphite-dark' }, 'dark', undefined, undefined, 100, { background: '#140000' }).theme?.background).toBe('#140000');
  });
});
