/**
 * The terminal's colours, from theme-kit (TK3, DESIGN §6): `terminal` in hosts.toml (the Rust
 * side merges it by layer, `src/settings.rs`) becomes theme-kit's `ContentColors`, resolved for
 * the interface shown, then xterm.js options. M2's three themes are theme-kit's Graphite schemes.
 */
import {
  type Appearance,
  clampOpacity,
  type ContentColors,
  groupTint,
  type Overrides,
  resolve,
  type ResolvedScheme,
  type Scheme,
  SKEIN_CONTENT_DEFAULTS,
  type SchemeSlot,
  toXterm,
  xtermOptions,
  type XtermOptions,
} from '@krosis/theme-kit';
import type { ITheme } from '@xterm/xterm';

/**
 * skein's own terminal settings: theme-kit's, with the contrast guard on at 4.5:1 (owner,
 * 2026-12-12). Without it, default text on a coloured background can be unreadable (dark text
 * on red in a light scheme); 1 in Settings › Appearance › Colours turns it off.
 */
export const SKEIN_DEFAULTS: ContentColors = Object.freeze({ ...SKEIN_CONTENT_DEFAULTS, minContrast: 4.5 });

export type SlotName = 'light' | 'dark' | 'fixed';
export const SLOT_NAMES: readonly SlotName[] = ['light', 'dark', 'fixed'];

/** `terminal` as hosts.toml and the Rust side spell it. */
export interface TerminalSetting {
  follow?: string;
  light?: string;
  dark?: string;
  fixed?: string;
  min_contrast?: number;
  palette_256?: string;
  /** 0-100; missing: the same as the window. */
  opacity?: number;
  /** How far a split pane without the focus fades, 0 (off) to 0.9 (TK5). */
  dim_inactive?: number;
  overrides?: Partial<Record<SlotName, Overrides>>;
}

/** Skein's own fade for an inactive split (theme-kit TK5; the Rust side's default too). */
export const SKEIN_DIM_INACTIVE = 0.3;

/** `dim_inactive` of a `terminal` setting, 0 to 0.9; missing or wrong: Skein's own. */
export function dimInactive(value: unknown): number {
  const d = isObject(value) ? Number((value as TerminalSetting).dim_inactive) : NaN;
  return Number.isFinite(d) && d >= 0 && d <= 0.9 ? d : SKEIN_DIM_INACTIVE;
}

/**
 * A group's tint (theme-kit TK5, `terminal_tint`): the background leaned towards the group's
 * colour by `amount` (0-0.5); the background unchanged without a colour or an amount.
 */
export function tintedBackground(background: string, colour: string | null | undefined, amount: unknown): string {
  const a = Number(amount);
  if (!colour || !/^#[0-9a-f]{6}$/i.test(colour) || !Number.isFinite(a) || a <= 0) return background;
  return groupTint(background, colour, Math.min(a, 0.5));
}

/** The tints Folder Settings and Host settings offer (`terminal_tint`, as a menu's values). */
export const TINTS = [
  { value: '', label: 'Off' },
  { value: '0.04', label: 'Light (4 %)' },
  { value: '0.08', label: 'Medium (8 %)' },
  { value: '0.14', label: 'Strong (14 %)' },
];

/** A plain copy (also of a Svelte `$state` proxy, which structuredClone refuses). */
function clone<T>(v: T): T {
  return JSON.parse(JSON.stringify(v)) as T;
}

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

/** hosts.toml's `terminal` as theme-kit settings; anything missing or wrong is skein's own. */
export function contentColors(value: unknown): ContentColors {
  const t = isObject(value) ? (value as TerminalSetting) : {};
  const d = SKEIN_DEFAULTS;
  const slot = (name: SlotName): SchemeSlot => {
    const scheme = typeof t[name] === 'string' && t[name] ? (t[name] as string) : d[name].scheme;
    const o = isObject(t.overrides) ? t.overrides[name] : undefined;
    return isObject(o) && Object.keys(o).length ? { scheme, overrides: clone(o) } : { scheme };
  };
  const min = Number(t.min_contrast);
  return {
    follow: t.follow === 'fixed' ? 'fixed' : 'interface',
    light: slot('light'),
    dark: slot('dark'),
    fixed: slot('fixed'),
    minContrast: min >= 1 && min <= 21 ? min : d.minContrast,
    palette256: t.palette_256 === 'generated' ? 'generated' : 'standard',
    opacity: typeof t.opacity === 'number' && Number.isFinite(t.opacity) ? clampOpacity(t.opacity) : 'window',
  };
}

function emptyOverrides(o: Overrides | undefined): boolean {
  if (!o) return true;
  return Object.entries(o).every(([, v]) => v === undefined || (isObject(v) && Object.keys(v).length === 0));
}

/**
 * theme-kit settings as `[defaults.terminal]`: only what differs from skein's own, so a later
 * skein default still reaches what the user never changed. Empty: nothing to write.
 */
export function terminalSetting(c: ContentColors): TerminalSetting {
  const d = SKEIN_DEFAULTS;
  const out: TerminalSetting = {};
  if (c.follow !== d.follow) out.follow = c.follow;
  for (const name of SLOT_NAMES) {
    if (c[name].scheme !== d[name].scheme) out[name] = c[name].scheme;
    const o = c[name].overrides;
    if (!emptyOverrides(o)) (out.overrides ??= {})[name] = clone(o);
  }
  if (c.minContrast !== d.minContrast) out.min_contrast = c.minContrast;
  if ((c.palette256 ?? 'standard') !== d.palette256) out.palette_256 = c.palette256;
  if (typeof c.opacity === 'number') out.opacity = clampOpacity(c.opacity);
  return out;
}

/** The user's own schemes by id (lib/customSchemes, TK5); none on the first frame. */
export type CustomSchemes = Readonly<Record<string, Scheme>>;

/**
 * The colours to draw for a `terminal` setting and the interface shown. A scheme that is not
 * found (a custom file since deleted) falls back to Graphite, marked `missing`.
 */
export function resolveTerminal(value: unknown, appearance: Appearance, custom?: CustomSchemes): ResolvedScheme {
  return resolve(contentColors(value), appearance, { custom });
}

/**
 * xterm.js options for a host: colours, minimum contrast, font and size. `opacity` (0-100) is
 * the terminal opacity painted (theme-kit `contentOpacity`): below 100 xterm's own background
 * is fully transparent and the pane paints the scheme colour (DESIGN §4b of theme-kit).
 */
export function terminalOptions(
  value: unknown,
  appearance: Appearance,
  font?: string,
  fontSize?: number,
  opacity = 100,
  more: { custom?: CustomSchemes; background?: string } = {},
): XtermOptions {
  return xtermOptions(resolveTerminal(value, appearance, more.custom), {
    font,
    fontSize,
    opacity: opacity / 100,
    background: more.background,
  });
}

/** skein's dark terminal (Graphite Dark): the first frame, and the rule editor's preview. */
export const darkTheme: ITheme = toXterm(resolve(SKEIN_CONTENT_DEFAULTS, 'dark'));

/** Search highlights: amber, kept for meaning (a match). */
export const searchDecorations = {
  matchBackground: '#5a4a1a',
  activeMatchBackground: '#9a7420',
  matchOverviewRuler: '#9a7420',
  activeMatchColorOverviewRuler: '#e0a84e',
};

/** A `terminal` setting in a few words, for the host settings table. */
export function describeTerminal(value: unknown): string {
  const c = contentColors(value);
  const changed = SLOT_NAMES.some((n) => !emptyOverrides(c[n].overrides)) ? ', with changes' : '';
  // Only when it is not skein's own (4.5).
  const min = c.minContrast === SKEIN_DEFAULTS.minContrast ? '' : c.minContrast > 1 ? `, contrast ${c.minContrast}:1` : ', contrast off';
  const which = c.follow === 'fixed' ? c.fixed.scheme : `${c.dark.scheme} / ${c.light.scheme} (follows the interface)`;
  return `${which}${changed}${min}`;
}
