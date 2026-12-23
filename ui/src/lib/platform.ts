/**
 * Which window chrome the top bar draws (DESIGN §2a):
 * - `mac`: the system draws the window buttons over the bar's left end (TitleBarStyle::Overlay),
 *   so the bar leaves room for them;
 * - `linux` (and anything else): decorations are off, so the bar draws the window's buttons at its
 *   left end, then the app's menu (theme-kit STYLE.md, "The menu on Linux").
 */
export type Platform = 'mac' | 'linux';

export function platform(userAgent: string): Platform {
  return /Mac OS X|Macintosh/.test(userAgent) ? 'mac' : 'linux';
}

/** The shortcut modifier shown in labels: ⌘ on macOS, Ctrl+Shift on Linux (DESIGN §11). */
export function modKey(p: Platform): string {
  return p === 'mac' ? '⌘' : 'Ctrl+Shift+';
}
