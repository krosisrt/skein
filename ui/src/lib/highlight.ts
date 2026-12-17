/**
 * Text highlighting (DESIGN §7), the part without a terminal: compiling rules, matching a
 * line, and mapping matches back to cells. The xterm.js side is in highlighter.ts.
 *
 * Patterns are JavaScript regexes. A leading `(?i)`, `(?m)` or `(?s)` (as written in the
 * design's examples) becomes the regex flag. Two layers: rules with `scope = "line"` colour the
 * whole line (the first that matches wins); rules with `scope = "match"` colour their matches
 * over it, and the first rule wins where matches overlap.
 */

import type { Trigger } from './triggers';

export interface Style {
  fg?: string;
  bg?: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  dim?: boolean;
}

export interface Rule {
  name: string;
  pattern: string;
  style?: Style;
  scope?: 'match' | 'line';
  enabled?: boolean;
  /** false: not applied while a full-screen app has the screen. */
  fullscreen?: boolean;
  /** What it does when it matches: notify, a sound, a macro (triggers.ts). */
  trigger?: Trigger;
}

export interface RuleSet {
  name: string;
  origin: 'builtin' | 'changed' | 'user';
  rules: Rule[];
}

export interface Compiled {
  rule: Rule;
  re: RegExp;
}

/** A match: [start, end) in the line's text, and the index of the rule in the compiled list. */
export interface Span {
  start: number;
  end: number;
  rule: number;
  line: boolean;
}

/** Most matches kept per rule per line: a guard against `.` style patterns on long lines. */
const MAX_MATCHES = 200;

/** Compiles one pattern; `error` says why it does not. */
export function compilePattern(pattern: string): { re?: RegExp; error?: string } {
  if (!pattern) return { error: 'no pattern' };
  let flags = 'g';
  let source = pattern;
  const lead = /^\(\?([a-z]+)\)/.exec(pattern);
  if (lead) {
    for (const f of lead[1]) {
      if (!'ims'.includes(f)) return { error: `(?${f}) is not supported; use (?i), (?m) or (?s)` };
      if (!flags.includes(f)) flags += f;
    }
    source = pattern.slice(lead[0].length);
  }
  try {
    const re = new RegExp(source, flags);
    if (re.test('')) return { error: 'the pattern matches empty text' };
    return { re };
  } catch (e) {
    return { error: e instanceof Error ? e.message.replace(/^Invalid regular expression: /, '') : String(e) };
  }
}

/** The enabled rules that compile, in order, and the errors of those that do not. */
export function compileRules(rules: Rule[]): { compiled: Compiled[]; errors: { name: string; error: string }[] } {
  const compiled: Compiled[] = [];
  const errors: { name: string; error: string }[] = [];
  for (const rule of rules) {
    if (rule.enabled === false) continue;
    const { re, error } = compilePattern(rule.pattern);
    if (re) compiled.push({ rule, re });
    else errors.push({ name: rule.name, error: error ?? 'invalid' });
  }
  return { compiled, errors };
}

/**
 * The spans for one line. `fullscreen`: a full-screen app has the screen (rules with
 * `fullscreen: false` sit out). `timings`, when given, gets each rule's milliseconds added.
 */
export function matchLine(text: string, compiled: Compiled[], fullscreen = false, timings?: number[]): Span[] {
  const lineSpans: Span[] = [];
  const spans: Span[] = [];
  let lineTaken = false;
  for (let i = 0; i < compiled.length; i++) {
    const { rule, re } = compiled[i];
    if (fullscreen && rule.fullscreen === false) continue;
    const isLine = rule.scope === 'line';
    if (isLine && lineTaken) continue;
    const t0 = timings ? performance.now() : 0;
    re.lastIndex = 0;
    let n = 0;
    let m: RegExpExecArray | null;
    while ((m = re.exec(text)) !== null && n < MAX_MATCHES) {
      if (m[0].length === 0) {
        re.lastIndex++;
        continue;
      }
      n++;
      if (isLine) {
        lineSpans.push({ start: 0, end: text.length, rule: i, line: true });
        lineTaken = true;
        break;
      }
      const start = m.index;
      const end = start + m[0].length;
      if (!spans.some((s) => s.start < end && start < s.end)) spans.push({ start, end, rule: i, line: false });
    }
    if (timings) timings[i] = (timings[i] ?? 0) + performance.now() - t0;
  }
  spans.sort((a, b) => a.start - b.start);
  return [...lineSpans, ...spans];
}

// ----- Cells -----

/** One cell as xterm.js reports it: its characters ('' for an empty cell) and width (0 for the
 *  right half of a wide character). */
export interface Cell {
  chars: string;
  width: number;
}

/** A logical line: the text of its rows joined (soft wraps), and for each UTF-16 unit of the
 *  text, the row (0-based within the line) and column it is drawn at. */
export interface Logical {
  text: string;
  row: number[];
  col: number[];
  width: number[];
}

/** Joins the rows of one logical line. Trailing blanks are dropped. */
export function joinRows(rows: Cell[][]): Logical {
  let text = '';
  const row: number[] = [];
  const col: number[] = [];
  const width: number[] = [];
  rows.forEach((cells, r) => {
    cells.forEach((cell, c) => {
      if (cell.width === 0) return;
      const chars = cell.chars || ' ';
      for (let k = 0; k < chars.length; k++) {
        text += chars[k];
        row.push(r);
        col.push(c);
        width.push(cell.width);
      }
    });
  });
  let end = text.length;
  while (end > 0 && text[end - 1] === ' ') end--;
  return { text: text.slice(0, end), row: row.slice(0, end), col: col.slice(0, end), width: width.slice(0, end) };
}

/** A span drawn on one row: columns [x, x + width). */
export interface Segment {
  row: number;
  x: number;
  width: number;
}

/** Where a span is drawn: one segment per row it covers. `line` spans fill whole rows. */
export function segments(span: Span, logical: Logical, rowCount: number, cols: number): Segment[] {
  if (span.line) return Array.from({ length: rowCount }, (_, row) => ({ row, x: 0, width: cols }));
  if (span.end <= span.start || span.start >= logical.text.length) return [];
  const last = Math.min(span.end, logical.text.length) - 1;
  const r1 = logical.row[span.start];
  const c1 = logical.col[span.start];
  const r2 = logical.row[last];
  const c2 = logical.col[last] + logical.width[last];
  const out: Segment[] = [];
  for (let r = r1; r <= r2; r++) {
    const x = r === r1 ? c1 : 0;
    const end = r === r2 ? c2 : cols;
    if (end > x) out.push({ row: r, x, width: end - x });
  }
  return out;
}

/** Palette slot names a rule colour may use (as in rules.rs's SLOTS): `bright_red` → the
 *  theme's `brightRed`. */
export function slotKey(name: string): string | undefined {
  const slots = ['foreground', 'background', 'black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'];
  const m = /^(bright_)?([a-z]+)$/.exec(name);
  if (!m || !slots.includes(m[2]) || (m[1] && slots.indexOf(m[2]) < 2)) return undefined;
  return m[1] ? 'bright' + m[2][0].toUpperCase() + m[2].slice(1) : m[2];
}

/** A rule colour as `#rrggbb`: a hex colour, or a palette slot looked up in `theme`. */
export function resolveColour(c: string | undefined, theme: Record<string, unknown>): string | undefined {
  if (!c) return undefined;
  const key = slotKey(c);
  if (key) return hex6(typeof theme[key] === 'string' ? (theme[key] as string) : undefined);
  return hex6(c);
}

/** Whether a rule colour is valid: `#rgb`, `#rrggbb` or a slot name. */
export function isColour(c: string): boolean {
  return !!slotKey(c) || !!hex6(c);
}

/** `#rgb` → `#rrggbb` (xterm.js wants six digits); anything else → undefined. */
export function hex6(c: string | undefined): string | undefined {
  if (!c) return undefined;
  if (/^#[0-9a-fA-F]{6}$/.test(c)) return c.toLowerCase();
  if (/^#[0-9a-fA-F]{3}$/.test(c)) return ('#' + [...c.slice(1)].map((d) => d + d).join('')).toLowerCase();
  return undefined;
}

/** `a` moved toward `b` by `t` (0..1), both `#rrggbb`: how `dim` is drawn. */
export function mix(a: string, b: string, t: number): string {
  const p = (s: string, i: number) => parseInt(s.slice(1 + 2 * i, 3 + 2 * i), 16);
  const ch = (i: number) => Math.round(p(a, i) + (p(b, i) - p(a, i)) * t).toString(16).padStart(2, '0');
  return `#${ch(0)}${ch(1)}${ch(2)}`;
}

/** The rules a host uses: the sets named in its `highlight_sets` setting, in that order. */
export function rulesFor(sets: RuleSet[], names: unknown): Rule[] {
  if (!Array.isArray(names)) return [];
  return names.flatMap((n) => sets.find((s) => s.name === n)?.rules ?? []);
}
