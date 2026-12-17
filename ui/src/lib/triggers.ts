/**
 * Triggers (docs/next/triggers.md): a highlight rule that also acts when its pattern shows up in
 * a terminal: an OS notification, a sound, or one of the user's macros run in that tab.
 *
 * Two parts, as highlight.ts and highlighter.ts:
 * - `TriggerMatcher` decides, with no terminal: which rules match a line, one action per rule
 *   per `every_s` (the matches in between are counted), and a rule that matches more than
 *   FLOOD times in a minute is switched off.
 * - `TriggerWatcher` reads a terminal's buffer. The highlighter matches only the rows in view,
 *   on animation frames; a trigger must see every line, in hidden tabs too, and lines that
 *   scroll past fast. So it matches each logical line (wrapped rows joined) once it is
 *   finished, that is once the cursor has moved below it, and the cursor's own line after
 *   QUIET_MS without output (a prompt such as `[sudo] password for me:` has no newline),
 *   once per change. Never while a full-screen app (`vim`, `less`, `htop`) has the screen:
 *   every redraw would fire. Nothing about a trigger is logged.
 */
import { compilePattern, type Rule } from './highlight';
import { SOUNDS } from './sound';

export interface Trigger {
  notify?: boolean;
  /** One of SOUNDS. */
  sound?: string;
  /** A macro's name, run in the tab where the line showed. */
  macro?: string;
  /** The least time between two actions of the rule in one tab; unset: EVERY_S. */
  every_s?: number;
}

export const EVERY_S = 30;
/** Matches in a minute, for one rule in one tab, beyond which it is switched off there. */
export const FLOOD = 100;
/** The cursor's line is matched after this long without output. */
export const QUIET_MS = 300;
/** A notification shows this much of the line. */
export const LINE_CHARS = 120;

/** Whether a trigger does anything. */
export function hasAction(t: Trigger | undefined): t is Trigger {
  return !!t && (t.notify === true || !!t.sound || !!t.macro);
}

/** Why a trigger is not valid (the Rust side checks the same: `rules::check_trigger`); null: it is. */
export function triggerError(t: Trigger | undefined): string | null {
  if (!t) return null;
  if (!hasAction(t)) return 'the trigger does nothing: notify, a sound or a macro';
  if (t.sound && !(SOUNDS as readonly string[]).includes(t.sound)) return `sound “${t.sound}” is not one of ${SOUNDS.join(', ')}`;
  if (t.macro !== undefined && !t.macro.trim()) return 'the trigger’s macro has no name';
  if (t.every_s !== undefined && !(Number.isInteger(t.every_s) && t.every_s >= 1 && t.every_s <= 3600)) return 'every: from 1 to 3600 seconds';
  return null;
}

/** What a trigger's actions are, for the editor's view row: "notifies", "plays chime", "runs x". */
export function triggerTags(t: Trigger | undefined): string[] {
  if (!hasAction(t)) return [];
  const out: string[] = [];
  if (t.notify) out.push('notifies');
  if (t.sound) out.push(`plays ${t.sound}`);
  if (t.macro) out.push(`runs ${t.macro}`);
  return out;
}

/** A rule acted: its line, and how many matches the rate limit held back since its last action. */
export interface Fire {
  rule: Rule & { trigger: Trigger };
  line: string;
  more: number;
}

/** The notification's text: "host · rule", the line cut to LINE_CHARS, and the held-back count. */
export function fireText(host: string, f: Fire): { title: string; body: string } {
  const line = f.line.trim();
  const cut = line.length > LINE_CHARS ? `${line.slice(0, LINE_CHARS - 1)}…` : line;
  return { title: `${host} · ${f.rule.name}`, body: f.more > 0 ? `${cut} (and ${f.more} more)` : cut };
}

export class TriggerMatcher {
  private rules: { rule: Rule & { trigger: Trigger }; re: RegExp }[] = [];
  private last = new Map<number, number>();
  private held = new Map<number, number>();
  private recent = new Map<number, number[]>();
  private off = new Set<number>();

  /** `onFlood(name)`: a rule was switched off in this tab for matching too often. */
  constructor(private onFlood: (name: string) => void = () => {}) {}

  /** The rules that act (enabled, with a trigger); returns those whose pattern does not compile. */
  setRules(rules: Rule[]): { name: string; error: string }[] {
    const errors: { name: string; error: string }[] = [];
    this.rules = [];
    for (const rule of rules) {
      if (rule.enabled === false || !hasAction(rule.trigger)) continue;
      const { re, error } = compilePattern(rule.pattern);
      if (re) this.rules.push({ rule: rule as Rule & { trigger: Trigger }, re });
      else errors.push({ name: rule.name, error: error ?? 'does not compile' });
    }
    this.last.clear();
    this.held.clear();
    this.recent.clear();
    this.off.clear();
    return errors;
  }

  /** Whether any rule acts: without one, the watcher reads nothing. */
  get active(): boolean {
    return this.rules.length > 0;
  }

  /** The rules that act on this line at `now` (ms). */
  match(line: string, now: number): Fire[] {
    const out: Fire[] = [];
    this.rules.forEach(({ rule, re }, i) => {
      if (this.off.has(i)) return;
      re.lastIndex = 0;
      if (!re.test(line)) return;
      const times = (this.recent.get(i) ?? []).filter((t) => now - t < 60_000);
      times.push(now);
      this.recent.set(i, times);
      if (times.length > FLOOD) {
        this.off.add(i);
        this.onFlood(rule.name);
        return;
      }
      const every = (rule.trigger.every_s ?? EVERY_S) * 1000;
      const last = this.last.get(i);
      if (last !== undefined && now - last < every) {
        this.held.set(i, (this.held.get(i) ?? 0) + 1);
        return;
      }
      out.push({ rule, line, more: this.held.get(i) ?? 0 });
      this.held.set(i, 0);
      this.last.set(i, now);
    });
    return out;
  }
}

// ----- The terminal side: what it needs of xterm.js (a fake in the tests) -----

export interface LineLike {
  isWrapped: boolean;
  translateToString(trimRight?: boolean): string;
}
export interface BufferLike {
  type: 'normal' | 'alternate';
  baseY: number;
  cursorY: number;
  getLine(y: number): LineLike | undefined;
}
export interface MarkerLike {
  readonly line: number;
  readonly isDisposed: boolean;
  dispose(): void;
}
export interface TermLike {
  buffer: { active: BufferLike };
  registerMarker(cursorYOffset?: number): MarkerLike | undefined;
  onWriteParsed(cb: () => void): { dispose(): void };
}

export class TriggerWatcher {
  /** The first row not matched yet; a marker follows it as the buffer scrolls and trims. */
  private next: MarkerLike | undefined;
  private quietTimer: ReturnType<typeof setTimeout> | undefined;
  /** The cursor's line matched after quiet: not matched again unchanged, or once finished. */
  private cursorDone: { marker: MarkerLike; text: string } | undefined;
  /** Rules changed while a full-screen app had the screen: start at the cursor once it is back. */
  private fromNow = false;
  private sub: { dispose(): void };

  constructor(
    private term: TermLike,
    private matcher: TriggerMatcher,
    private onfire: (f: Fire) => void,
    private now: () => number = () => Date.now(),
  ) {
    this.sub = term.onWriteParsed(() => this.written());
  }

  dispose() {
    clearTimeout(this.quietTimer);
    this.sub.dispose();
    this.next?.dispose();
    this.cursorDone?.marker.dispose();
  }

  /** New rules: from here on. Lines already shown never fire (a rule just added). */
  resync() {
    this.next?.dispose();
    this.next = undefined;
    this.cursorDone?.marker.dispose();
    this.cursorDone = undefined;
    const buf = this.term.buffer.active;
    this.fromNow = buf.type !== 'normal';
    if (!this.fromNow) {
      const { start, cursor } = this.cursorLine(buf);
      this.next = this.term.registerMarker(start - cursor);
    }
  }

  private written() {
    if (!this.matcher.active) return;
    this.finished();
    clearTimeout(this.quietTimer);
    this.quietTimer = setTimeout(() => this.quiet(), QUIET_MS);
  }

  /** The start of the cursor's logical line, and the cursor's row (buffer rows). */
  private cursorLine(buf: BufferLike): { start: number; cursor: number } {
    const cursor = buf.baseY + buf.cursorY;
    let start = cursor;
    while (start > 0 && buf.getLine(start)?.isWrapped) start--;
    return { start, cursor };
  }

  /** The logical line starting at `y`: its text and the row after it. `end`: rows stop there. */
  private logical(buf: BufferLike, y: number, end: number): { text: string; next: number } {
    const rows: number[] = [y];
    let r = y + 1;
    while (r < end && buf.getLine(r)?.isWrapped) rows.push(r++);
    // A wrapped row keeps its trailing spaces (they are part of the line); the last is trimmed.
    const text = rows.map((row, i) => buf.getLine(row)?.translateToString(i === rows.length - 1) ?? '').join('');
    return { text, next: r };
  }

  /** Matches the logical lines wholly above the cursor's that were not matched yet. */
  finished() {
    const buf = this.term.buffer.active;
    if (buf.type !== 'normal') return;
    const { start, cursor } = this.cursorLine(buf);
    if (this.fromNow) {
      this.fromNow = false;
      this.next = this.term.registerMarker(start - cursor);
      return;
    }
    // No marker yet, or one trimmed off the scrollback: the lines it held are gone, the rest are
    // new.
    let y = !this.next || this.next.isDisposed || this.next.line < 0 ? 0 : this.next.line;
    while (y < start) {
      const { text, next } = this.logical(buf, y, start);
      const done = this.cursorDone;
      const seen = done && !done.marker.isDisposed && done.marker.line === y && done.text === text;
      if (!seen) this.fire(text);
      y = next;
    }
    if (!this.next || this.next.isDisposed || this.next.line !== start) {
      this.next?.dispose();
      this.next = this.term.registerMarker(start - cursor);
    }
  }

  /** Output stopped: the cursor's line, once per change. */
  quiet() {
    const buf = this.term.buffer.active;
    if (buf.type !== 'normal' || !this.matcher.active) return;
    const { start, cursor } = this.cursorLine(buf);
    let end = cursor + 1;
    while (buf.getLine(end)?.isWrapped) end++;
    const { text } = this.logical(buf, start, end);
    if (!text.trim()) return;
    const done = this.cursorDone;
    if (done && !done.marker.isDisposed && done.marker.line === start && done.text === text) return;
    done?.marker.dispose();
    const marker = this.term.registerMarker(start - cursor);
    this.cursorDone = marker ? { marker, text } : undefined;
    this.fire(text);
  }

  private fire(line: string) {
    for (const f of this.matcher.match(line, this.now())) this.onfire(f);
  }
}
