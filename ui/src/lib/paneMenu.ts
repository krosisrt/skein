// The terminal's right-click menu (SKEIN-5, DESIGN §11): the pure parts, tested in paneMenu.test.ts.
import type { Platform } from './platform';

type Press = Pick<MouseEvent, 'button' | 'ctrlKey' | 'shiftKey'>;

/** A press that asks for a menu: the right button, or Ctrl+click on macOS. */
export function isMenuPress(e: Press, os: Platform): boolean {
  return e.button === 2 || (os === 'mac' && e.button === 0 && e.ctrlKey);
}

/** Whether Skein's menu opens. A program that reads the mouse (vim, tmux, htop) keeps its
 *  right-click; Shift gives the menu anyway. */
export function opensMenu(mouseTracking: string, shiftKey: boolean): boolean {
  return mouseTracking === 'none' || shiftKey;
}

/** The menu's corner: at the pointer (`up`: its lower corner there), moved to stay inside the window. */
export function placeMenu(at: { x: number; y: number; up?: boolean }, menu: { w: number; h: number }, win: { w: number; h: number }) {
  const fit = (p: number, size: number, max: number) => Math.max(4, Math.min(p, max - size - 4));
  return { x: fit(at.x, menu.w, win.w), y: fit(at.up ? at.y - menu.h : at.y, menu.h, win.h) };
}
