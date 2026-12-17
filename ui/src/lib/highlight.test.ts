import { describe, expect, it } from 'vitest';
import { compilePattern, compileRules, hex6, isColour, resolveColour, joinRows, matchLine, mix, rulesFor, segments, type Cell, type Rule } from './highlight';

const r = (name: string, pattern: string, extra: Partial<Rule> = {}): Rule => ({ name, pattern, ...extra });
const cells = (s: string): Cell[] => [...s].map((ch) => ({ chars: ch, width: 1 }));

describe('compilePattern', () => {
  it('turns a leading (?i) into the flag', () => {
    const { re } = compilePattern('(?i)\\berror\\b');
    expect(re?.flags).toBe('gi');
    expect(re?.test('An ERROR here')).toBe(true);
  });
  it('reports syntax errors and unsupported flags', () => {
    expect(compilePattern('(unclosed').error).toBeTruthy();
    expect(compilePattern('(?x)a').error).toMatch(/not supported/);
    expect(compilePattern('').error).toBe('no pattern');
    expect(compilePattern('a*').error).toMatch(/empty/);
  });
  it('compiles the enabled rules and lists the broken ones', () => {
    const { compiled, errors } = compileRules([r('a', 'a'), r('off', 'b', { enabled: false }), r('bad', '(')]);
    expect(compiled.map((c) => c.rule.name)).toEqual(['a']);
    expect(errors.map((e) => e.name)).toEqual(['bad']);
  });
});

describe('matchLine', () => {
  it('first rule wins where matches overlap', () => {
    const { compiled } = compileRules([r('url', 'https?://\\S+'), r('path', '/[\\w/.]+'), r('word', 'b')]);
    const spans = matchLine('see https://x/y/z and /etc/hosts b', compiled);
    expect(spans.map((s) => [compiled[s.rule].rule.name, s.start, s.end])).toEqual([
      ['url', 4, 17],
      ['path', 22, 32],
      ['word', 33, 34],
    ]);
  });
  it('line rules are a layer under the matches; the first line rule wins', () => {
    const { compiled } = compileRules([
      r('err-line', 'ERROR', { scope: 'line' }),
      r('other-line', 'disk', { scope: 'line' }),
      r('num', '\\d+'),
    ]);
    const spans = matchLine('ERROR disk 42 full', compiled);
    expect(spans).toEqual([
      { start: 0, end: 18, rule: 0, line: true },
      { start: 11, end: 13, rule: 2, line: false },
    ]);
  });
  it('rules marked not for full-screen apps sit out', () => {
    const { compiled } = compileRules([r('a', 'a', { fullscreen: false }), r('b', 'b')]);
    expect(matchLine('ab', compiled, true).map((s) => s.rule)).toEqual([1]);
    expect(matchLine('ab', compiled, false).map((s) => s.rule)).toEqual([0, 1]);
  });
  it('the built-in kind of patterns behave', () => {
    const { compiled } = compileRules([
      r('ipv4', '\\b(?:(?:25[0-5]|2[0-4]\\d|1?\\d?\\d)\\.){3}(?:25[0-5]|2[0-4]\\d|1?\\d?\\d)(?:/\\d{1,2})?\\b'),
      r('5xx', '(?<=HTTP/[\\d.]+"? )5\\d\\d\\b'),
    ]);
    const text = '10.0.0.1 - "GET / HTTP/1.1" 502 12 999.1.1.1';
    const got = matchLine(text, compiled).map((s) => text.slice(s.start, s.end));
    expect(got).toEqual(['10.0.0.1', '502']);
  });
  it('adds up time per rule', () => {
    const { compiled } = compileRules([r('a', 'a'), r('b', 'b')]);
    const t: number[] = [];
    matchLine('ab', compiled, false, t);
    matchLine('ab', compiled, false, t);
    expect(t.length).toBe(2);
    expect(t.every((x) => x >= 0)).toBe(true);
  });
});

describe('cells', () => {
  it('joins wrapped rows, so a match across the wrap is found', () => {
    const logical = joinRows([cells('abc 10.0.'), cells('0.1 end  ')]);
    expect(logical.text).toBe('abc 10.0.0.1 end');
    const span = { start: 4, end: 12, rule: 0, line: false };
    expect(segments(span, logical, 2, 9)).toEqual([
      { row: 0, x: 4, width: 5 },
      { row: 1, x: 0, width: 3 },
    ]);
  });
  it('maps wide characters to their two cells', () => {
    // "界" takes two cells: the second reports width 0.
    const row: Cell[] = [
      { chars: 'a', width: 1 },
      { chars: '界', width: 2 },
      { chars: '', width: 0 },
      { chars: 'b', width: 1 },
    ];
    const logical = joinRows([row]);
    expect(logical.text).toBe('a界b');
    expect(segments({ start: 1, end: 3, rule: 0, line: false }, logical, 1, 4)).toEqual([{ row: 0, x: 1, width: 3 }]);
  });
  it('line spans fill every row', () => {
    const logical = joinRows([cells('ab'), cells('c')]);
    expect(segments({ start: 0, end: 3, rule: 0, line: true }, logical, 2, 80)).toEqual([
      { row: 0, x: 0, width: 80 },
      { row: 1, x: 0, width: 80 },
    ]);
  });
});

describe('helpers', () => {
  it('colours', () => {
    expect(hex6('#AbC')).toBe('#aabbcc');
    expect(hex6('#123456')).toBe('#123456');
    expect(hex6('red')).toBeUndefined();
    expect(mix('#000000', '#ffffff', 0.5)).toBe('#808080');
  });
  it('palette names follow the theme', () => {
    const theme = { red: '#ef6b6b', brightBlack: '#6b6b6b', foreground: '#e8e8e8' };
    expect(resolveColour('red', theme)).toBe('#ef6b6b');
    expect(resolveColour('bright_black', theme)).toBe('#6b6b6b');
    expect(resolveColour('#abc', theme)).toBe('#aabbcc');
    expect(isColour('bright_foreground')).toBe(false);
    expect(isColour('purple')).toBe(false);
    expect(isColour('cyan')).toBe(true);
  });
  it('rulesFor keeps the order of the setting', () => {
    const sets = [
      { name: 'base', origin: 'builtin' as const, rules: [r('b', 'b')] },
      { name: 'pg', origin: 'user' as const, rules: [r('p', 'p')] },
    ];
    expect(rulesFor(sets, ['pg', 'missing', 'base']).map((x) => x.name)).toEqual(['p', 'b']);
    expect(rulesFor(sets, 'base')).toEqual([]);
  });
});
