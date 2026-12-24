import { describe, expect, it } from 'vitest';
import { isMenuPress, opensMenu, placeMenu } from './paneMenu';

describe('the right-click menu', () => {
  it('opens on the right button, and on Ctrl+click on macOS only', () => {
    const press = (button: number, ctrlKey = false) => ({ button, ctrlKey, shiftKey: false });
    expect(isMenuPress(press(2), 'linux')).toBe(true);
    expect(isMenuPress(press(0, true), 'mac')).toBe(true);
    expect(isMenuPress(press(0, true), 'linux')).toBe(false);
    expect(isMenuPress(press(0), 'mac')).toBe(false);
  });
  it('leaves the right-click to a program that reads the mouse, unless Shift is held', () => {
    expect(opensMenu('none', false)).toBe(true);
    expect(opensMenu('vt200', false)).toBe(false);
    expect(opensMenu('any', true)).toBe(true);
  });
  it('stays inside the window', () => {
    const menu = { w: 200, h: 160 };
    const win = { w: 800, h: 600 };
    expect(placeMenu({ x: 100, y: 100 }, menu, win)).toEqual({ x: 100, y: 100 });
    expect(placeMenu({ x: 790, y: 590 }, menu, win)).toEqual({ x: 596, y: 436 });
    expect(placeMenu({ x: 0, y: 0 }, menu, { w: 100, h: 100 })).toEqual({ x: 4, y: 4 });
  });
  it('opens above the point from the status bar', () => {
    const menu = { w: 200, h: 160 };
    const win = { w: 800, h: 600 };
    expect(placeMenu({ x: 100, y: 570, up: true }, menu, win)).toEqual({ x: 100, y: 410 });
    expect(placeMenu({ x: 100, y: 120, up: true }, menu, win)).toEqual({ x: 100, y: 4 });
  });
});
