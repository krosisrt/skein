/**
 * The menu behind the header's button on Linux (theme-kit STYLE.md, "The menu on Linux";
 * SKEIN-63), as Kairo's. macOS keeps its menu bar (src-tauri/src/menu.rs). Its keys are the app's
 * own (shortcuts.ts), so an entry here only shows them.
 */
import type { LayoutName, MenuEntry, MenuGroup, MenuLine } from '@krosis/theme-kit';

/** What the menu shows of the window now. */
export interface MenuState {
  /** A tab is in front (a terminal or another kind). */
  tab: boolean;
  hosts: boolean;
  files: boolean;
  logs: boolean;
  macroBar: boolean;
  macroList: boolean;
  broadcast: boolean;
  layout: LayoutName | null;
}

type Item = [id: string, label: string, keys?: string, more?: Pick<MenuEntry, 'checked' | 'disabled'>];

export function appMenu(s: MenuState, layouts: readonly { name: LayoutName; label: string }[], run: (id: string) => void): MenuGroup[] {
  const needsTab = { disabled: !s.tab };
  const groups: [string, (Item | MenuLine)[]][] = [
    ['File', [
      ['new-window', 'New Window', 'Ctrl+Shift+N'],
      ['new-local', 'New Local Tab', 'Ctrl+Shift+T'],
      ['connect', 'Connect…', 'Ctrl+Shift+K'],
      ['tunnel-new', 'New Tunnel…'],
      'line',
      ['settings', 'Settings…', 'Ctrl+Shift+,'],
      'line',
      ['close-tab', 'Close Tab', 'Ctrl+Shift+W', needsTab],
      ['close-window', 'Close Window'],
      'line',
      ['quit', 'Quit'],
    ]],
    ['Edit', [
      ['copy', 'Copy', 'Ctrl+Shift+C', needsTab],
      ['paste', 'Paste', 'Ctrl+Shift+V', needsTab],
      'line',
      ['find', 'Find…', 'Ctrl+Shift+F', needsTab],
    ]],
    ['View', [
      ['hosts', 'Host List', 'Ctrl+Shift+B', { checked: s.hosts }],
      ['files', 'Files', 'Ctrl+Shift+Alt+F', { checked: s.files }],
      ['logs', 'Session Logs', 'Ctrl+Shift+Alt+L', { checked: s.logs }],
      ['macro-bar', 'Macro Bar', undefined, { checked: s.macroBar }],
      ['macro-list', 'Macro List', 'Ctrl+Shift+Alt+S', { checked: s.macroList }],
      'line',
      ['fullscreen', 'Full Screen'],
    ]],
    ['Panes', [
      ['split-right', 'New Pane on the Right', 'Ctrl+Shift+D', needsTab],
      ['split-down', 'New Pane Below', 'Ctrl+Shift+-', needsTab],
      ['split-with', 'Split With…', undefined, needsTab],
      'line',
      ...layouts.map((l): Item => [`layout:${l.name}`, l.label, undefined, { checked: l.name === s.layout }]),
      'line',
      ['even', 'Even Sizes'],
    ]],
    ['Session', [
      ['broadcast', 'Broadcast Input', undefined, { checked: s.broadcast }],
      ['record', 'Record Macro', undefined, needsTab],
      'line',
      ['debug', 'Connect With Debug…'],
    ]],
    ['Window', [['minimise', 'Minimise'], ['maximise', 'Maximise']]],
    ['Help', [['about', 'About Skein']]],
  ];
  return groups.map(([label, items]) => ({
    id: label.toLowerCase(),
    label,
    entries: items.map((i) => (i === 'line' ? i : { id: i[0], label: i[1], keys: i[2], ...i[3], run: () => run(i[0]) })),
  }));
}
