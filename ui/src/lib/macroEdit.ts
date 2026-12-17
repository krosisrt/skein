/**
 * Settings › Macros (SKEIN-13): a macro as the editor holds it, and back. The files and their
 * checks are the core's (`src/macros.rs`); these are the editor's own conversions, and quick
 * hints shown before Save (the core's check on Save is the one that counts).
 */
import { parseKeys, type Step } from './macros';

/** Where a macro runs (SKEIN-35): ssh sessions only, or local shells only; unset: every terminal. */
export type Place = 'remote' | 'local';

/** A macro as kept (the core's `Macro`). */
export interface MacroData {
  name: string;
  /** One line on what it does (SKEIN-30). */
  description?: string;
  keys?: string;
  bar: boolean;
  /** A Lucide icon's name (SKEIN-39). */
  icon?: string;
  /** `#rrggbb`: the icon's colour, and the label's without an icon. */
  color?: string;
  steps: Step[];
  hosts?: string[];
  groups?: string[];
  where?: Place;
}

export interface AliasData {
  name: string;
  expansion: string;
  hosts?: string[];
  groups?: string[];
}

/** One file of `macros/`: its macro, or why it was not read. */
export interface MacroFile {
  file: string;
  macro: MacroData | null;
  problem: string | null;
}

export type StepKind = 'send' | 'wait' | 'sleep';

/** A step as edited: every field kept, so switching its kind back loses nothing. */
export interface EditStep {
  kind: StepKind;
  text: string;
  pattern: string;
  timeout: number;
  seconds: number;
}

export interface Draft {
  name: string;
  description: string;
  keys: string;
  bar: boolean;
  /** '': none. */
  icon: string;
  /** '': none (the bar's own text colour). */
  color: string;
  /** Comma-separated, as typed. */
  groups: string;
  hosts: string;
  /** '': every terminal. */
  place: Place | '';
  steps: EditStep[];
}

const CONTROL: Record<string, string> = { '\r': '\\r', '\n': '\\n', '\t': '\\t', '\x1b': '\\e' };

/** Text to send, as an input shows it: control characters as the escapes the runner reads
 *  (`\r`, `\n`, `\t`, `\e`, `\xHH`). What was typed is kept as typed: the runner reads both
 *  the same way. */
export function forEdit(text: string): string {
  return text.replace(/[\x00-\x1f\x7f]/g, (c) => CONTROL[c] ?? `\\x${c.charCodeAt(0).toString(16).padStart(2, '0')}`);
}

export function splitList(text: string): string[] {
  return text
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

export function newStep(kind: StepKind = 'send'): EditStep {
  return { kind, text: '', pattern: '', timeout: 10, seconds: 1 };
}

export function toDraft(m: MacroData): Draft {
  return {
    name: m.name,
    description: m.description ?? '',
    keys: m.keys ?? '',
    bar: m.bar,
    icon: m.icon ?? '',
    color: m.color ?? '',
    groups: (m.groups ?? []).join(', '),
    hosts: (m.hosts ?? []).join(', '),
    place: m.where ?? '',
    steps: m.steps.map((s) => {
      if ('send' in s) return { ...newStep('send'), text: forEdit(s.send) };
      if ('wait_for' in s) return { ...newStep('wait'), pattern: s.wait_for, timeout: s.timeout_s };
      return { ...newStep('sleep'), seconds: s.sleep };
    }),
  };
}

export function fromDraft(d: Draft): MacroData {
  const m: MacroData = {
    name: d.name.trim(),
    bar: d.bar,
    steps: d.steps.map((s): Step => {
      if (s.kind === 'send') return { send: s.text };
      if (s.kind === 'wait') return { wait_for: s.pattern, timeout_s: Number(s.timeout) };
      return { sleep: Number(s.seconds) };
    }),
  };
  if (d.keys.trim()) m.keys = d.keys.trim();
  if (d.description.trim()) m.description = d.description.trim();
  if (d.icon) m.icon = d.icon;
  if (d.color) m.color = d.color;
  const groups = splitList(d.groups);
  const hosts = splitList(d.hosts);
  if (groups.length) m.groups = groups;
  if (hosts.length) m.hosts = hosts;
  if (d.place) m.where = d.place;
  return m;
}

export function blankDraft(): Draft {
  return { name: '', description: '', keys: '', bar: true, icon: '', color: '', groups: '', hosts: '', place: '', steps: [newStep('send')] };
}

/** Where a macro runs, in words, for the editor and the list. */
export const PLACE_TEXT: Record<Place | '', string> = {
  '': 'every terminal',
  remote: 'ssh sessions only',
  local: 'local shells only',
};

/** Where a macro or alias applies, in words. */
export function whereText(groups: string[] = [], hosts: string[] = [], place: Place | '' = ''): string {
  const parts = [
    groups.length ? `${groups.length === 1 ? 'group' : 'groups'} ${groups.join(', ')}` : '',
    hosts.length ? hosts.join(', ') : '',
    place ? PLACE_TEXT[place] : '',
  ];
  return parts.filter(Boolean).join(' · ') || 'everywhere';
}

/** What is wrong with an alias as typed, or undefined: the rules of Settings › Macros › Aliases
 *  and of the Snippets panel's Add (SKEIN-49). */
export function aliasProblem(name: string, expansion: string): string | undefined {
  if (!name || /\s/.test(name) || name.startsWith('\\')) return 'One word, not starting with \\.';
  if (!expansion.trim()) return 'What does it expand to?';
  if (/[\r\n]/.test(expansion)) return 'One line.';
  return undefined;
}

/**
 * Starter macros (SKEIN-35): which are ticked. The first time (none added yet) every one is, so
 * one click adds the set; later none is, so a macro the user deleted is not offered back by
 * default. `prev`: the ticks as they were (after an Add), kept, so an unticked one stays so.
 */
export function starterPicks(items: readonly { name: string; present: boolean }[], prev?: Readonly<Record<string, boolean>>): Record<string, boolean> {
  const first = !items.some((x) => x.present);
  return Object.fromEntries(items.map((x) => [x.name, !x.present && (prev ? !!prev[x.name] : first)]));
}

const PLACEHOLDER = /\{\{([^}]*)\}\}/g;
const SECRET_NAME = /^[A-Za-z0-9._@-]{1,128}$/;

/** What is wrong with a draft, by field; empty when it may be saved. */
export function draftProblems(d: Draft): { name?: string; keys?: string; steps: (string | undefined)[]; none?: string } {
  const out: { name?: string; keys?: string; steps: (string | undefined)[]; none?: string } = { steps: [] };
  if (!d.name.trim()) out.name = 'A macro needs a name.';
  if (d.keys.trim() && !parseKeys(d.keys.trim())) out.keys = 'Not a shortcut Skein can use.';
  if (d.steps.length === 0) out.none = 'A macro needs at least one step.';
  out.steps = d.steps.map((s) => {
    if (s.kind === 'send') {
      for (const m of s.text.matchAll(PLACEHOLDER)) {
        const p = m[1] ?? '';
        const ok =
          ['host', 'user', 'date', 'clipboard'].includes(p) ||
          (p.startsWith('secret:') && SECRET_NAME.test(p.slice(7))) ||
          (p.startsWith('ask:') && p.slice(4).trim() !== '');
        if (!ok) return `Unknown placeholder {{${p}}}.`;
      }
      return undefined;
    }
    if (s.kind === 'wait') {
      if (!s.pattern) return 'Wait for what? Give a pattern.';
      try {
        new RegExp(s.pattern);
      } catch {
        return 'That pattern is not a valid regular expression.';
      }
      if (!(s.timeout > 0 && s.timeout <= 600)) return 'The timeout is 1 to 600 seconds.';
      return undefined;
    }
    if (!(s.seconds >= 0 && s.seconds <= 60)) return 'A pause is 0 to 60 seconds.';
    return undefined;
  });
  return out;
}

export function hasProblems(p: ReturnType<typeof draftProblems>): boolean {
  return Boolean(p.name || p.keys || p.none || p.steps.some(Boolean));
}

const NAMED_CODES: Record<string, string> = {
  Enter: 'Enter',
  Space: 'Space',
  Tab: 'Tab',
  Escape: 'Escape',
  Backspace: 'Backspace',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
};

/** The key recorder: a pressed combination as a macro's `keys` ("Ctrl+Alt+P", "Cmd+Shift+1"),
 *  from the key's position (`code`), so Option's characters on a Mac do not matter. Null while
 *  only modifiers are down, or for a key Skein cannot match. */
export function keysFromEvent(e: Pick<KeyboardEvent, 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>): string | null {
  let key: string | undefined;
  if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else if (/^Digit[0-9]$/.test(e.code)) key = e.code.slice(5);
  else if (/^F([1-9]|1[0-2])$/.test(e.code)) key = e.code;
  else key = NAMED_CODES[e.code];
  if (!key) return null;
  const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Cmd'].filter(Boolean);
  if (mods.length === 0) return null;
  return [...mods, key].join('+');
}
