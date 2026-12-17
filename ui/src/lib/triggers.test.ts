import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Rule } from './highlight';
import {
  EVERY_S,
  FLOOD,
  QUIET_MS,
  TriggerMatcher,
  TriggerWatcher,
  fireText,
  triggerError,
  triggerTags,
  type Fire,
  type MarkerLike,
  type TermLike,
} from './triggers';

const rule = (name: string, pattern: string, trigger: Rule['trigger'] = { notify: true }, extra: Partial<Rule> = {}): Rule => ({
  name,
  pattern,
  trigger,
  ...extra,
});

describe('triggers: the matcher', () => {
  it('acts once per every_s per rule, and counts the matches in between', () => {
    const m = new TriggerMatcher();
    m.setRules([rule('done', 'BUILD SUCCESSFUL', { notify: true, every_s: 10 })]);
    expect(m.match('BUILD SUCCESSFUL', 0)).toHaveLength(1);
    expect(m.match('BUILD SUCCESSFUL', 1_000)).toHaveLength(0);
    expect(m.match('BUILD SUCCESSFUL', 9_999)).toHaveLength(0);
    const later = m.match('BUILD SUCCESSFUL', 10_000);
    expect(later).toHaveLength(1);
    expect(later[0].more).toBe(2);
    expect(m.match('BUILD SUCCESSFUL', 20_000)[0].more).toBe(0);
    expect(m.match('nothing here', 40_000)).toHaveLength(0);
  });

  it('defaults to one action every 30 s', () => {
    const m = new TriggerMatcher();
    m.setRules([rule('x', 'x')]);
    expect(m.match('x', 0)).toHaveLength(1);
    expect(m.match('x', EVERY_S * 1000 - 1)).toHaveLength(0);
    expect(m.match('x', EVERY_S * 1000)).toHaveLength(1);
  });

  it('only enabled rules with an action, and reports patterns that do not compile', () => {
    const m = new TriggerMatcher();
    const errors = m.setRules([
      { name: 'colour only', pattern: 'a', style: { fg: 'red' } },
      rule('off', 'a', { notify: true }, { enabled: false }),
      rule('empty', 'a', {}),
      rule('broken', '(', { sound: 'ping' }),
      rule('acts', 'a', { sound: 'ping' }),
    ]);
    expect(errors.map((e) => e.name)).toEqual(['broken']);
    expect(m.match('a', 0).map((f) => f.rule.name)).toEqual(['acts']);
  });

  it('switches off a rule that matches more than FLOOD times in a minute, and says so once', () => {
    const flooded: string[] = [];
    const m = new TriggerMatcher((name) => flooded.push(name));
    m.setRules([rule('noisy', 'tick', { notify: true, every_s: 1 }), rule('calm', 'tock')]);
    for (let i = 0; i <= FLOOD; i++) m.match('tick', i * 100);
    expect(flooded).toEqual(['noisy']);
    expect(m.match('tick', 120_000)).toHaveLength(0);
    expect(m.match('tock', 120_000)).toHaveLength(1);
    // New rules (a settings change) switch it on again.
    m.setRules([rule('noisy', 'tick', { notify: true, every_s: 1 })]);
    expect(m.match('tick', 200_000)).toHaveLength(1);
  });

  it('a (?i) pattern and a g-flag regex match every line, not every other one', () => {
    const m = new TriggerMatcher();
    m.setRules([rule('err', '(?i)error', { notify: true, every_s: 1 })]);
    expect(m.match('ERROR one', 0)).toHaveLength(1);
    expect(m.match('error two', 1_000)).toHaveLength(1);
    expect(m.match('Error three', 2_000)).toHaveLength(1);
  });
});

describe('triggers: what they say', () => {
  it('checks a trigger as the Rust side does', () => {
    expect(triggerError(undefined)).toBeNull();
    expect(triggerError({ notify: true })).toBeNull();
    expect(triggerError({})).toMatch(/does nothing/);
    expect(triggerError({ sound: 'klaxon' })).toMatch(/not one of chime/);
    expect(triggerError({ macro: ' ', notify: true })).toMatch(/no name/);
    expect(triggerError({ notify: true, every_s: 0 })).toMatch(/1 to 3600/);
    expect(triggerError({ notify: true, every_s: 3601 })).toMatch(/1 to 3600/);
    expect(triggerError({ notify: true, every_s: 1.5 })).toMatch(/1 to 3600/);
  });

  it('tags the editor shows', () => {
    expect(triggerTags({ notify: true, sound: 'chime', macro: 'sudo-pass' })).toEqual(['notifies', 'plays chime', 'runs sudo-pass']);
    expect(triggerTags({})).toEqual([]);
  });

  it('the notification: host · rule, the line cut, the held-back count', () => {
    const f: Fire = { rule: { name: 'deploy done', pattern: 'x', trigger: { notify: true } }, line: `  ${'x'.repeat(200)}  `, more: 0 };
    const t = fireText('prod-db-1', f);
    expect(t.title).toBe('prod-db-1 · deploy done');
    expect(t.body).toHaveLength(120);
    expect(t.body.endsWith('…')).toBe(true);
    expect(fireText('h', { ...f, line: 'short', more: 12 }).body).toBe('short (and 12 more)');
  });
});

/** A terminal buffer as the watcher sees it: rows (absolute), the cursor's row, markers. */
class FakeTerm implements TermLike {
  rows: { text: string; wrapped: boolean }[] = [{ text: '', wrapped: false }];
  cursor = 0;
  type: 'normal' | 'alternate' = 'normal';
  private markers: { line: number; isDisposed: boolean; dispose(): void }[] = [];
  private cb: () => void = () => {};

  get buffer() {
    const self = this;
    return {
      active: {
        get type() {
          return self.type;
        },
        baseY: 0,
        get cursorY() {
          return self.cursor;
        },
        getLine(y: number) {
          const r = self.rows[y];
          return r && { isWrapped: r.wrapped, translateToString: (trim?: boolean) => (trim ? r.text.trimEnd() : r.text) };
        },
      },
    };
  }

  registerMarker(offset = 0): MarkerLike {
    const m = {
      line: this.cursor + offset,
      isDisposed: false,
      dispose() {
        m.isDisposed = true;
      },
    };
    this.markers.push(m);
    return m;
  }

  onWriteParsed(cb: () => void) {
    this.cb = cb;
    return { dispose: () => (this.cb = () => {}) };
  }

  /** Output, then xterm's "parsed" event. */
  write(text: string) {
    this.add(text);
    this.cb();
  }

  /** Output without the event yet: the cursor's row gets `text`; each \n starts a row below. A
   *  row may start with `\x00` to say it soft-wraps from the one above. */
  add(text: string) {
    const parts = text.split('\n');
    parts.forEach((p, i) => {
      if (i > 0) {
        this.cursor++;
        this.rows[this.cursor] = { text: '', wrapped: false };
      }
      const wrapped = p.startsWith('\x00');
      const row = this.rows[this.cursor];
      row.text += wrapped ? p.slice(1) : p;
      if (wrapped) row.wrapped = true;
    });
  }

  parsed() {
    this.cb();
  }

  /** The scrollback lost its first `n` rows. */
  trim(n: number) {
    this.rows.splice(0, n);
    this.cursor -= n;
    for (const m of this.markers) {
      m.line -= n;
      if (m.line < 0) m.isDisposed = true;
    }
  }
}

describe('triggers: the watcher', () => {
  let term: FakeTerm;
  let fired: string[];
  let watcher: TriggerWatcher;
  let now = 0;

  function start(rules: Rule[]) {
    term = new FakeTerm();
    fired = [];
    const m = new TriggerMatcher();
    m.setRules(rules);
    watcher = new TriggerWatcher(term, m, (f) => fired.push(`${f.rule.name}: ${f.line}`), () => (now += 60_000));
    watcher.resync();
  }

  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    watcher?.dispose();
    vi.useRealTimers();
  });

  it('matches a line once it is finished, and only once', () => {
    start([rule('done', 'BUILD SUCCESSFUL')]);
    term.write('$ make\nBUILD SUC');
    expect(fired).toEqual([]);
    term.write('CESSFUL\n$ ');
    expect(fired).toEqual(['done: BUILD SUCCESSFUL']);
    term.write('ls\nfile\n$ ');
    expect(fired).toEqual(['done: BUILD SUCCESSFUL']);
  });

  it('joins soft-wrapped rows into one line', () => {
    start([rule('deploy', 'deployment "web" successfully rolled out')]);
    term.write('deployment "web" succ\n\x00essfully rolled out\n$ ');
    expect(fired).toEqual(['deploy: deployment "web" successfully rolled out']);
  });

  it('sees every line of fast output, and none twice when the scrollback trims', () => {
    start([rule('n', '^line \\d+$', { notify: true, every_s: 1 })]);
    term.write(Array.from({ length: 50 }, (_, i) => `line ${i}`).join('\n') + '\n');
    expect(fired).toHaveLength(50);
    // More output arrives and the scrollback trims past the watcher's mark before it looks: the
    // trimmed line is gone, the rest are new, each matched once.
    term.add('line 50\nline 51\nline 52\n');
    term.trim(51);
    term.parsed();
    expect(fired).toHaveLength(52);
    expect(fired.slice(-2)).toEqual(['n: line 51', 'n: line 52']);
  });

  it("matches the cursor's line after quiet, once, and not again when it is finished", () => {
    start([rule('sudo', '^\\[sudo\\] password for \\S+:\\s*$', { macro: 'sudo-pass' })]);
    term.write('$ sudo -v\n[sudo] password for me: ');
    expect(fired).toEqual([]);
    vi.advanceTimersByTime(QUIET_MS);
    expect(fired).toEqual(['sudo: [sudo] password for me:']);
    vi.advanceTimersByTime(QUIET_MS * 3);
    expect(fired).toHaveLength(1);
    // The password is typed (no echo) and Enter pressed: the line is finished, already seen.
    term.write('\n$ ');
    vi.advanceTimersByTime(QUIET_MS);
    expect(fired).toHaveLength(1);
  });

  it('never acts while a full-screen app has the screen', () => {
    start([rule('err', 'error')]);
    term.type = 'alternate';
    term.write('error error\nerror\n');
    vi.advanceTimersByTime(QUIET_MS);
    expect(fired).toEqual([]);
  });

  it('lines shown before the rules were set never fire', () => {
    term = new FakeTerm();
    term.write('error before\n$ ');
    fired = [];
    const m = new TriggerMatcher();
    watcher = new TriggerWatcher(term, m, (f) => fired.push(f.line), () => (now += 60_000));
    m.setRules([rule('err', 'error')]);
    watcher.resync();
    term.write('true\nerror after\n$ ');
    expect(fired).toEqual(['error after']);
  });
});
