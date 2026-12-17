import { describe, expect, it } from 'vitest';
import { matchShortcut } from './shortcuts';

const key = (code: string, mods: Partial<Record<'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey', boolean>> = {}) => ({
  code,
  metaKey: false,
  ctrlKey: false,
  shiftKey: false,
  altKey: false,
  ...mods,
});

describe('matchShortcut', () => {
  it('uses ⌘ on macOS', () => {
    expect(matchShortcut(key('KeyT', { metaKey: true }), 'mac')).toEqual({ type: 'newTab' });
    expect(matchShortcut(key('Digit3', { metaKey: true }), 'mac')).toEqual({ type: 'tab', index: 2 });
    expect(matchShortcut(key('KeyB', { metaKey: true }), 'mac')).toEqual({ type: 'hosts' });
    expect(matchShortcut(key('Comma', { metaKey: true }), 'mac')).toEqual({ type: 'settings' });
    expect(matchShortcut(key('Backslash', { metaKey: true }), 'mac')).toEqual({ type: 'split', dir: 'row' });
    expect(matchShortcut(key('Backslash', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'split', dir: 'col' });
    expect(matchShortcut(key('Minus', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'split', dir: 'col' });
    expect(matchShortcut(key('Minus', { metaKey: true }), 'mac')).toBeNull();
    expect(matchShortcut(key('ArrowLeft', { metaKey: true, altKey: true }), 'mac')).toEqual({ type: 'movePane', to: 'left' });
    expect(matchShortcut(key('ArrowDown', { ctrlKey: true, shiftKey: true, altKey: true }), 'linux')).toEqual({ type: 'movePane', to: 'down' });
    expect(matchShortcut(key('ArrowLeft', { metaKey: true }), 'mac')).toBeNull();
    expect(matchShortcut(key('Comma', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'settings' });
    expect(matchShortcut(key('KeyT', { ctrlKey: true, shiftKey: true }), 'mac')).toBeNull();
  });

  it('splits with ⌘D and ⌘⇧D too, as iTerm (SKEIN-10: 1Password takes ⌘\\)', () => {
    expect(matchShortcut(key('KeyD', { metaKey: true }), 'mac')).toEqual({ type: 'split', dir: 'row' });
    expect(matchShortcut(key('KeyD', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'split', dir: 'col' });
    expect(matchShortcut(key('KeyD', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'split', dir: 'row' });
    expect(matchShortcut(key('KeyD', { ctrlKey: true }), 'linux')).toBeNull(); // Ctrl+D: end of input
  });

  it('shows the Files panel: ⌘⇧F on macOS, Ctrl+Shift+Alt+F on Linux (SKEIN-24)', () => {
    expect(matchShortcut(key('KeyF', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'files' });
    expect(matchShortcut(key('KeyF', { metaKey: true }), 'mac')).toEqual({ type: 'find' });
    expect(matchShortcut(key('KeyF', { ctrlKey: true, shiftKey: true, altKey: true }), 'linux')).toEqual({ type: 'files' });
    expect(matchShortcut(key('KeyS', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'macroList' });
    expect(matchShortcut(key('KeyS', { ctrlKey: true, shiftKey: true, altKey: true }), 'linux')).toEqual({ type: 'macroList' });
    expect(matchShortcut(key('KeyL', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'logs' });
    expect(matchShortcut(key('KeyL', { ctrlKey: true, shiftKey: true, altKey: true }), 'linux')).toEqual({ type: 'logs' });
    expect(matchShortcut(key('KeyL', { ctrlKey: true }), 'linux')).toBeNull(); // Ctrl+L: clear the screen
    expect(matchShortcut(key('KeyF', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'find' });
  });

  it('opens a new window: ⌘N and ⌘⇧N on macOS, Ctrl+Shift+N on Linux (SKEIN-19)', () => {
    expect(matchShortcut(key('KeyN', { metaKey: true }), 'mac')).toEqual({ type: 'newWindow' });
    expect(matchShortcut(key('KeyN', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'newWindow' });
    expect(matchShortcut(key('KeyN', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'newWindow' });
    expect(matchShortcut(key('KeyN', { ctrlKey: true }), 'linux')).toBeNull(); // Ctrl+N: next history line
  });

  it('uses Ctrl+Shift on Linux, so Ctrl+letters still reach the shell', () => {
    expect(matchShortcut(key('KeyW', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'closeTab' });
    expect(matchShortcut(key('KeyW', { ctrlKey: true }), 'linux')).toBeNull(); // Ctrl+W: delete word
    expect(matchShortcut(key('KeyC', { ctrlKey: true }), 'linux')).toBeNull(); // Ctrl+C: interrupt
  });

  it('copy and paste: menu on macOS, keys on Linux', () => {
    expect(matchShortcut(key('KeyC', { metaKey: true }), 'mac')).toBeNull();
    expect(matchShortcut(key('KeyV', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'paste' });
  });

  it('switches tabs with Ctrl+Tab on both', () => {
    expect(matchShortcut(key('Tab', { ctrlKey: true }), 'mac')).toEqual({ type: 'nextTab' });
    expect(matchShortcut(key('Tab', { ctrlKey: true, shiftKey: true }), 'linux')).toEqual({ type: 'prevTab' });
    expect(matchShortcut(key('BracketRight', { metaKey: true, shiftKey: true }), 'mac')).toEqual({ type: 'nextTab' });
  });

  it('ignores plain typing', () => {
    expect(matchShortcut(key('KeyT'), 'mac')).toBeNull();
    expect(matchShortcut(key('KeyT', { shiftKey: true }), 'linux')).toBeNull();
  });
});
