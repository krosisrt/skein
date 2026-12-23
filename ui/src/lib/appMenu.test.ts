import { describe, expect, it, vi } from 'vitest';
import { appMenu, type MenuState } from './appMenu';
import { matchShortcut } from './shortcuts';

const state: MenuState = {
  tab: true, hosts: true, files: false, logs: false, macroBar: false, macroList: false, broadcast: false, layout: 'cols2',
};
const LAYOUTS = [{ name: 'single' as const, label: 'Single' }, { name: 'cols2' as const, label: 'Two Columns' }];
const entries = (s: MenuState = state, run = (_: string) => {}) =>
  appMenu(s, LAYOUTS, run).flatMap((g) => g.entries).flatMap((e) => (e === 'line' ? [] : [e]));

const CODES: Record<string, string> = { ',': 'Comma', '-': 'Minus' };
/** The action each entry's shown keys stand for. */
const ACTIONS: Record<string, string> = {
  'new-window': 'newWindow', 'new-local': 'newTab', connect: 'palette', settings: 'settings', 'close-tab': 'closeTab',
  copy: 'copy', paste: 'paste', find: 'find', hosts: 'hosts', files: 'files', logs: 'logs', 'macro-list': 'macroList',
  'split-right': 'split', 'split-down': 'split',
};

describe('appMenu (SKEIN-63)', () => {
  it('shows keys that do what the entry says', () => {
    const shown = entries().filter((e) => e.keys);
    expect(shown.map((e) => e.id).sort()).toEqual(Object.keys(ACTIONS).sort());
    for (const e of shown) {
      const parts = (e.keys ?? '').split('+');
      const key = parts[parts.length - 1];
      const got = matchShortcut(
        { code: CODES[key] ?? `Key${key}`, ctrlKey: parts.includes('Ctrl'), shiftKey: parts.includes('Shift'), altKey: parts.includes('Alt'), metaKey: false },
        'linux',
      );
      expect(got?.type, e.id).toBe(ACTIONS[e.id]);
      if (got?.type === 'split') expect(got.dir).toBe(e.id === 'split-down' ? 'col' : 'row');
    }
  });

  it('checks what is on, and the panes\' layout', () => {
    expect(entries().filter((e) => e.checked).map((e) => e.id)).toEqual(['hosts', 'layout:cols2']);
  });

  it('turns off what needs a tab when there is none', () => {
    expect(entries().some((e) => e.disabled)).toBe(false);
    const off = entries({ ...state, tab: false }).filter((e) => e.disabled).map((e) => e.id);
    expect(off).toEqual(['close-tab', 'copy', 'paste', 'find', 'split-right', 'split-down', 'split-with', 'record']);
  });

  it('gives each entry its own id, and runs it', () => {
    const ids = entries().map((e) => e.id);
    expect(new Set(ids).size).toBe(ids.length);
    const run = vi.fn();
    entries(state, run).find((e) => e.id === 'layout:single')?.run();
    expect(run).toHaveBeenCalledWith('layout:single');
  });
});
