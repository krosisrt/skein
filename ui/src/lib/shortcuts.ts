import type { Platform } from './platform';

/**
 * App shortcuts (DESIGN §11: ⌘ on macOS, Ctrl+Shift on Linux). Matched on `code`, so Shift and
 * keyboard layout don't change the letter. On macOS, copy and paste come from the Edit menu
 * (native events xterm.js handles), so they are not matched here.
 */
export type Action =
  | { type: 'newTab' }
  | { type: 'newWindow' }
  | { type: 'closeTab' }
  | { type: 'palette' }
  | { type: 'hosts' }
  | { type: 'find' }
  | { type: 'files' }
  | { type: 'macroList' }
  | { type: 'logs' }
  | { type: 'settings' }
  | { type: 'split'; dir: 'row' | 'col' }
  | { type: 'movePane'; to: 'left' | 'right' | 'up' | 'down' }
  | { type: 'copy' }
  | { type: 'paste' }
  | { type: 'tab'; index: number }
  | { type: 'nextTab' }
  | { type: 'prevTab' };

type Keys = Pick<KeyboardEvent, 'code' | 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey'>;

export function matchShortcut(e: Keys, os: Platform): Action | null {
  if (e.ctrlKey && !e.metaKey && !e.altKey && e.code === 'Tab') {
    return { type: e.shiftKey ? 'prevTab' : 'nextTab' };
  }
  // Between split panes: ⌘⌥ arrows on macOS, Ctrl+Shift+Alt arrows on Linux.
  const arrow = /^Arrow(Left|Right|Up|Down)$/.exec(e.code);
  if (arrow && e.altKey && (os === 'mac' ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey && !e.metaKey)) {
    return { type: 'movePane', to: arrow[1].toLowerCase() as 'left' | 'right' | 'up' | 'down' };
  }
  // The Files panel (SKEIN-24): ⌘⇧F on macOS; Ctrl+Shift+Alt+F on Linux (Ctrl+Shift+F is Find).
  if (os !== 'mac' && e.ctrlKey && e.shiftKey && e.altKey && !e.metaKey && e.code === 'KeyF') return { type: 'files' };
  // The macro list (SKEIN-30), in the same place: ⌘⇧S; Ctrl+Shift+Alt+S on Linux.
  if (os !== 'mac' && e.ctrlKey && e.shiftKey && e.altKey && !e.metaKey && e.code === 'KeyS') return { type: 'macroList' };
  // Session logs (SKEIN-53), in the same place: ⌘⇧L; Ctrl+Shift+Alt+L on Linux.
  if (os !== 'mac' && e.ctrlKey && e.shiftKey && e.altKey && !e.metaKey && e.code === 'KeyL') return { type: 'logs' };
  const mod =
    os === 'mac'
      ? e.metaKey && !e.ctrlKey && !e.altKey
      : e.ctrlKey && e.shiftKey && !e.metaKey && !e.altKey;
  if (!mod) return null;

  if (os === 'mac' && e.shiftKey) {
    if (e.code === 'BracketRight') return { type: 'nextTab' };
    if (e.code === 'BracketLeft') return { type: 'prevTab' };
    // ⌘⇧D as ⌘⇧\ (SKEIN-10: 1Password takes ⌘\ for the whole Mac; iTerm's keys).
    if (e.code === 'Backslash' || e.code === 'KeyD') return { type: 'split', dir: 'col' };
    // ⌘⇧N, the family's New Window (STYLE.md, Windows); ⌘N below too, as terminals do.
    if (e.code === 'KeyN') return { type: 'newWindow' };
    if (e.code === 'KeyF') return { type: 'files' };
    if (e.code === 'KeyS') return { type: 'macroList' };
    if (e.code === 'KeyL') return { type: 'logs' };
    return null; // the other ⌘⇧ letters stay free
  }
  switch (e.code) {
    case 'KeyT':
      return { type: 'newTab' };
    // A new window (SKEIN-19): ⌘N on macOS; Ctrl+Shift+N on Linux (Ctrl+N is the shell's).
    case 'KeyN':
      return { type: 'newWindow' };
    case 'KeyW':
      return { type: 'closeTab' };
    case 'KeyK':
      return { type: 'palette' };
    case 'KeyB':
      return { type: 'hosts' };
    case 'KeyF':
      return { type: 'find' };
    case 'Comma':
      return { type: 'settings' };
    case 'Backslash':
    case 'KeyD':
      return { type: 'split', dir: 'row' };
    // Split down: ⌘⇧\ on macOS (above); Ctrl+Shift+\ is taken by split right on Linux.
    case 'Minus':
      return os === 'mac' ? null : { type: 'split', dir: 'col' };
    case 'KeyC':
      return os === 'mac' ? null : { type: 'copy' };
    case 'KeyV':
      return os === 'mac' ? null : { type: 'paste' };
  }
  const digit = /^Digit([1-9])$/.exec(e.code);
  if (digit) return { type: 'tab', index: Number(digit[1]) - 1 };
  return null;
}


/** The app's shortcuts in words, for Settings › About: what `matchShortcut` matches. */
export function shortcutList(os: Platform): { keys: string; what: string }[] {
  const mac = os === 'mac';
  const k = (letter: string) => (mac ? `⌘${letter}` : `Ctrl+Shift+${letter}`);
  return [
    { keys: k('T'), what: 'New local shell in this pane' },
    { keys: mac ? '⌘N, ⌘⇧N' : 'Ctrl+Shift+N', what: 'New window' },
    { keys: k('K'), what: 'Palette: connect, run a macro' },
    { keys: k('B'), what: 'Show or hide the host list' },
    { keys: k('W'), what: 'Close the tab' },
    { keys: k('F'), what: 'Find in the terminal' },
    { keys: mac ? '⌘⇧F' : 'Ctrl+Shift+Alt+F', what: 'Show or hide the Files panel' },
    { keys: mac ? '⌘\\, ⌘D' : 'Ctrl+Shift+\\, Ctrl+Shift+D', what: 'Move the tab to a new pane on the right' },
    { keys: mac ? '⌘⇧\\, ⌘⇧D' : 'Ctrl+Shift+-', what: 'Move the tab to a new pane below' },
    { keys: mac ? '⌘⌥ arrows' : 'Ctrl+Shift+Alt+arrows', what: 'Move between panes' },
    { keys: mac ? '⌘1 … ⌘9' : 'Ctrl+Shift+1 … 9', what: 'Go to a tab of this pane' },
    { keys: mac ? '⌃Tab, ⌘⇧]' : 'Ctrl+Tab', what: 'Next tab in this pane' },
    { keys: mac ? '⌃⇧Tab, ⌘⇧[' : 'Ctrl+Shift+Tab', what: 'Previous tab in this pane' },
    { keys: mac ? '⌘C, ⌘V' : 'Ctrl+Shift+C, Ctrl+Shift+V', what: 'Copy, paste' },
    { keys: k(','), what: 'Settings' },
  ];
}
