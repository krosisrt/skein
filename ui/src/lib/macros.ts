/**
 * Macros and aliases in the UI (DESIGN §9): running a macro's steps against a session, and the
 * alias expander, which watches keystrokes. The model and scope come from the core
 * (`host_macros`).
 */
import type { Platform } from './platform';

export type Step = { send: string } | { wait_for: string; timeout_s: number } | { sleep: number };

export interface Macro {
  name: string;
  /** One line on what it does (SKEIN-30). */
  description?: string;
  keys?: string;
  bar: boolean;
  /** A Lucide icon's name and its colour, for the bar (SKEIN-39). */
  icon?: string;
  color?: string;
  steps: Step[];
}

export interface Alias {
  name: string;
  expansion: string;
}

// ----- Text: escapes and placeholders -----

/** `\r`, `\n`, `\t`, `\e`, `\xHH` and `\\` as written in a TOML literal string. */
export function unescape(text: string): string {
  return text.replace(/\\(x[0-9a-fA-F]{2}|[rnte\\])/g, (_, e: string) => {
    switch (e[0]) {
      case 'r':
        return '\r';
      case 'n':
        return '\n';
      case 't':
        return '\t';
      case 'e':
        return '\x1b';
      case '\\':
        return '\\';
      default:
        return String.fromCharCode(parseInt(e.slice(1), 16));
    }
  });
}

export type Part = { text: string } | { secret: string };

export interface Vars {
  host: string;
  user: string;
  clipboard: () => Promise<string>;
  /** Asks for a value; null: the user cancelled. */
  ask: (label: string) => Promise<string | null>;
}

/** A `send` step's text as parts to send: plain text, with secrets kept apart (they go
 *  straight from the keychain to the session, never through the UI). */
export async function resolveSend(raw: string, vars: Vars, now = new Date()): Promise<Part[] | null> {
  const parts: Part[] = [];
  let text = '';
  const re = /\{\{([^}]*)\}\}/g;
  let at = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(raw)) !== null) {
    text += unescape(raw.slice(at, m.index));
    at = m.index + m[0].length;
    const p = m[1];
    if (p === 'host') text += vars.host;
    else if (p === 'user') text += vars.user;
    else if (p === 'date') text += isoDate(now);
    else if (p === 'clipboard') text += await vars.clipboard();
    else if (p.startsWith('ask:')) {
      const v = await vars.ask(p.slice(4));
      if (v === null) return null;
      text += v;
    } else if (p.startsWith('secret:')) {
      if (text) parts.push({ text });
      text = '';
      parts.push({ secret: p.slice(7) });
    } else text += m[0];
  }
  text += unescape(raw.slice(at));
  if (text) parts.push({ text });
  return parts;
}

function isoDate(d: Date): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** Colour and cursor codes removed, so `wait_for` sees the text as shown. */
export function plain(text: string): string {
  // eslint-disable-next-line no-control-regex
  return text.replace(/\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]|\r/g, '');
}

// ----- Running -----

export interface MacroIO extends Vars {
  send: (text: string) => Promise<void>;
  sendSecret: (name: string) => Promise<void>;
  /** Output as it arrives; returns the unsubscribe function. */
  onOutput: (cb: (text: string) => void) => () => void;
}

export class MacroError extends Error {}

/** Runs the steps in order. Rejects with a MacroError on a timeout, a cancel or a failed send. */
export async function runMacro(m: Macro, io: MacroIO, signal?: AbortSignal): Promise<void> {
  let seen = '';
  let mark = 0;
  let wake: (() => void) | null = null;
  const unsubscribe = io.onOutput((t) => {
    seen += plain(t);
    if (seen.length > 65536) {
      const cut = seen.length - 32768;
      seen = seen.slice(cut);
      mark = Math.max(0, mark - cut);
    }
    wake?.();
  });
  const stopped = () => {
    if (signal?.aborted) throw new MacroError(`${m.name}: stopped`);
  };
  try {
    for (const step of m.steps) {
      stopped();
      if ('send' in step) {
        const parts = await resolveSend(step.send, io);
        if (parts === null) throw new MacroError(`${m.name}: cancelled`);
        stopped(); // while a question was open
        mark = seen.length;
        for (const part of parts) {
          if ('secret' in part) await io.sendSecret(part.secret);
          else await io.send(part.text);
        }
      } else if ('wait_for' in step) {
        let re: RegExp;
        try {
          re = new RegExp(step.wait_for);
        } catch (e) {
          throw new MacroError(`${m.name}: wait_for ${step.wait_for}: ${e instanceof Error ? e.message : e}`);
        }
        const deadline = Date.now() + step.timeout_s * 1000;
        for (;;) {
          const hit = re.exec(seen.slice(mark));
          if (hit) {
            mark += hit.index + hit[0].length;
            break;
          }
          stopped();
          const left = deadline - Date.now();
          if (left <= 0) throw new MacroError(`${m.name}: “${step.wait_for}” did not appear within ${step.timeout_s} s`);
          await new Promise<void>((resolve) => {
            const t = setTimeout(resolve, Math.min(left, 250));
            wake = () => {
              clearTimeout(t);
              resolve();
            };
          });
          wake = null;
        }
      } else {
        // A stop (or the session's end) does not wait for the pause to pass.
        await new Promise<void>((resolve) => {
          const done = () => {
            clearTimeout(t);
            signal?.removeEventListener('abort', done);
            resolve();
          };
          const t = setTimeout(done, step.sleep * 1000);
          signal?.addEventListener('abort', done);
        });
        stopped();
      }
    }
  } finally {
    unsubscribe();
  }
}

// ----- Shortcuts -----

export interface Keys {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
  /** A KeyboardEvent.code. */
  code: string;
}

const NAMED: Record<string, string> = {
  enter: 'Enter',
  space: 'Space',
  tab: 'Tab',
  escape: 'Escape',
  esc: 'Escape',
  backspace: 'Backspace',
  up: 'ArrowUp',
  down: 'ArrowDown',
  left: 'ArrowLeft',
  right: 'ArrowRight',
};

/** `Ctrl+Alt+P` → the modifiers and the key's `code`; null if it is not a shortcut. */
export function parseKeys(spec: string): Keys | null {
  const parts = spec.split('+').map((p) => p.trim());
  const key = parts.pop();
  if (!key || parts.length === 0) return null;
  const k: Keys = { ctrl: false, alt: false, shift: false, meta: false, code: '' };
  for (const p of parts.map((x) => x.toLowerCase())) {
    if (p === 'ctrl' || p === 'control') k.ctrl = true;
    else if (p === 'alt' || p === 'option' || p === 'opt') k.alt = true;
    else if (p === 'shift') k.shift = true;
    else if (p === 'cmd' || p === 'meta' || p === 'super') k.meta = true;
    else return null;
  }
  if (/^[a-z]$/i.test(key)) k.code = `Key${key.toUpperCase()}`;
  else if (/^[0-9]$/.test(key)) k.code = `Digit${key}`;
  else if (/^f([1-9]|1[0-2])$/i.test(key)) k.code = key.toUpperCase();
  else if (NAMED[key.toLowerCase()]) k.code = NAMED[key.toLowerCase()];
  else return null;
  return k;
}

export function matchKeys(e: Pick<KeyboardEvent, 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>, k: Keys): boolean {
  return e.code === k.code && e.ctrlKey === k.ctrl && e.altKey === k.alt && e.shiftKey === k.shift && e.metaKey === k.meta;
}

/** How a shortcut is shown: ⌘⌥P on macOS, Ctrl+Alt+P on Linux. */
export function showKeys(spec: string, os: Platform): string {
  const k = parseKeys(spec);
  if (!k) return spec;
  const key = k.code.replace(/^Key|^Digit/, '').replace(/^Arrow/, '');
  if (os === 'mac') return `${k.ctrl ? '⌃' : ''}${k.alt ? '⌥' : ''}${k.shift ? '⇧' : ''}${k.meta ? '⌘' : ''}${key}`;
  return [k.ctrl && 'Ctrl', k.alt && 'Alt', k.shift && 'Shift', k.meta && 'Super', key].filter(Boolean).join('+');
}

// ----- Aliases -----

/** The line with its first word expanded, or null when the first word is not an alias. `{{1}}`,
 *  `{{2}}`… take the words after it; the words not taken follow the expansion. */
export function expandAlias(line: string, aliases: Alias[]): string | null {
  const m = /^(\s*)(\S+)(.*)$/s.exec(line);
  if (!m) return null;
  const alias = aliases.find((a) => a.name === m[2]);
  if (!alias) return null;
  const rest = m[3].trim();
  const words = rest ? rest.split(/\s+/) : [];
  const used = new Set<number>();
  const body = alias.expansion.replace(/\{\{(\d+)\}\}/g, (_, n: string) => {
    const i = Number(n) - 1;
    used.add(i);
    return words[i] ?? '';
  });
  const left = words.filter((_, i) => !used.has(i));
  return m[1] + [body, ...left].join(' ').trimEnd();
}

/**
 * What was typed since the last Enter, as far as skein can tell. The copy is "clean" only while
 * every key since the start of the line was one skein understands; cursor keys, Tab, history
 * keys, a paste or any other control key make it unsure, and then nothing is expanded.
 */
export class LineTracker {
  line = '';
  clean = true;

  reset() {
    this.line = '';
    this.clean = true;
  }

  /** Records input that went to the session as is. */
  typed(data: string) {
    if (data === '\x7f' || data === '\b') {
      this.line = [...this.line].slice(0, -1).join('');
    } else if (data === '\x15' || data === '\x03') {
      this.reset();
    } else if (data === '\x17') {
      this.line = this.line.replace(/\S+\s*$/, '');
    } else if (data === '\r' || data === '\n') {
      this.reset();
    } else if (/^[^\x00-\x1f\x7f]$/u.test(data)) {
      this.line += data;
    } else {
      // A paste, an escape sequence (arrows, history), Tab, Ctrl+R, Ctrl+A…
      this.clean = false;
    }
  }
}

export interface AliasContext {
  aliases: Alias[];
  /** A full-screen app has the screen. */
  fullscreen: boolean;
  /** The text on the screen before the cursor (its logical line). If it does not end with what
   *  skein thinks was typed, the remote did not echo it (a password) or the copy is wrong. */
  screenBefore: string;
}

/**
 * Input about to be sent: the alias expander's answer. Returns what to send instead, or null
 * to send `data` as is. Updates the tracker either way.
 *
 * - Enter on a clean line whose first word is an alias: erase the line (Ctrl+U), send the
 *   expansion and Enter.
 * - Ctrl+Space (NUL) on such a line: expand it in place, without Enter, for checking.
 */
export function aliasInput(data: string, t: LineTracker, ctx: AliasContext): string | null {
  const expanded = wouldExpand(data, t, ctx);
  if (expanded !== null && echoed(t, ctx)) {
    if (data === '\r') {
      t.reset();
      return '\x15' + expanded + '\r';
    }
    t.line = expanded;
    return '\x15' + expanded;
  }
  t.typed(data);
  return null;
}

/**
 * An Enter (or Ctrl+Space) that would expand an alias, pressed before the screen shows the line:
 * typed fast, the remote's echo of the last key is still a round trip away (2026-12-17, a remote
 * host: `lls` Enter went out as typed). The caller holds the key, and what is typed after it, until
 * the screen shows the line, up to a limit; then `aliasInput` decides. A line that never shows
 * (a password) goes as typed once the limit passes.
 */
export function awaitsEcho(data: string, t: LineTracker, ctx: AliasContext): boolean {
  return wouldExpand(data, t, ctx) !== null && !echoed(t, ctx);
}

/** The expansion `data` would send on this line, or null: only Enter or Ctrl+Space, on a clean
 *  line not escaped with `\`, outside a full-screen app, whose first word is an alias. */
function wouldExpand(data: string, t: LineTracker, ctx: AliasContext): string | null {
  if (data !== '\r' && data !== '\x00') return null;
  if (!t.clean || !t.line || t.line.startsWith('\\') || ctx.fullscreen || !ctx.aliases.length) return null;
  return expandAlias(t.line, ctx.aliases);
}

/** The screen shows what Skein thinks was typed. */
function echoed(t: LineTracker, ctx: AliasContext): boolean {
  return ctx.screenBefore.trimEnd().endsWith(t.line.trimEnd());
}
