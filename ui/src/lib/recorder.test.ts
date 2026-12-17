import { describe, expect, it } from 'vitest';
import { ASK_STEP, escapeRegex, recordedName, Recorder, type KeyContext } from './recorder';

/** A fake screen: the prompt, then what the shell echoed. */
function session(prompt: string) {
  const r = new Recorder();
  let screen = prompt;
  let typed = '';
  const ctx = (over: Partial<KeyContext> = {}): KeyContext => ({ screenBefore: screen, fullscreen: false, loginPrompt: false, sent: '', typed, ...over });
  return {
    r,
    /** Types `keys` one by one; `echo`: what the screen shows for them (default: the keys). */
    type(keys: string, echo: string | null = keys, over: Partial<KeyContext> = {}) {
      for (const k of keys) {
        r.key(k, ctx({ ...over, sent: k }));
        typed += k;
      }
      screen += echo ?? '';
    },
    /** What the screen shows now, as after Tab completion or history. */
    show(line: string) {
      screen = prompt + line;
      typed = '';
    },
    enter(over: Partial<KeyContext> = {}, next = prompt) {
      r.key('\r', ctx({ sent: '\r', ...over }));
      screen = next;
      prompt = next;
      typed = '';
    },
    unsure() {
      typed = '';
    },
    set prompt(p: string) {
      prompt = p;
      screen = p;
    },
  };
}

describe('recorder', () => {
  it('turns lines into sends, with a wait for the prompt before each but the first', () => {
    const s = session('me@box:~$ ');
    s.type('cd /tmp');
    s.enter({}, 'me@box:/tmp$ ');
    s.type('ls');
    s.enter();
    expect(s.r.steps).toEqual([{ send: 'cd /tmp\r' }, { wait_for: 'me@box:/tmp\\$', timeout_s: 10 }, { send: 'ls\r' }]);
    expect(s.r.lines).toBe(2);
    expect(s.r.leftOut).toBe(0);
  });

  it('keeps the line as the screen shows it at Enter (Tab completion, history)', () => {
    const s = session('$ ');
    s.type('git st\t', 'git st');
    s.show('git status');
    s.enter();
    expect(s.r.steps).toEqual([{ send: 'git status\r' }]);
  });

  it('leaves out a line typed with echo off and asks for it instead', () => {
    const s = session('$ ');
    s.type('sudo -k; sudo true');
    s.enter({}, '[sudo] password for me: ');
    s.type('hunter2', null, { loginPrompt: true });
    s.enter({ loginPrompt: true }, '$ ');
    expect(s.r.steps).toEqual([
      { send: 'sudo -k; sudo true\r' },
      { wait_for: '\\[sudo\\] password for me:', timeout_s: 10 },
      { send: ASK_STEP },
    ]);
    expect(s.r.leftOut).toBe(1);
    expect(JSON.stringify(s.r.steps)).not.toContain('hunter2');
  });

  it('leaves out a line after a login question even when it was echoed', () => {
    const s = session('Password: ');
    s.type('visible', 'visible', { loginPrompt: true });
    s.enter({ loginPrompt: true });
    expect(s.r.steps).toEqual([{ send: ASK_STEP }]);
    expect(JSON.stringify(s.r.steps)).not.toContain('visible');
  });

  it('leaves out a line whose echo is not what was typed (a * per key)', () => {
    const s = session('secret> ');
    s.type('abc', '***');
    s.enter();
    expect(s.r.steps).toEqual([{ send: ASK_STEP }]);
    expect(s.r.leftOut).toBe(1);
  });

  it('keeps an alias as its expansion', () => {
    const s = session('$ ');
    s.type('ll');
    s.enter({ sent: '\x15ls -la\r' });
    expect(s.r.steps).toEqual([{ send: 'ls -la\r' }]);
  });

  it('records Ctrl+C, Ctrl+D and Esc on an empty line; Ctrl+C drops a line typed so far', () => {
    const s = session('$ ');
    s.r.key('\x03', { screenBefore: '', fullscreen: false, loginPrompt: false, sent: '\x03', typed: '' });
    s.type('oops');
    s.r.key('\x03', { screenBefore: '$ oops', fullscreen: false, loginPrompt: false, sent: '\x03', typed: 'oops' });
    s.show('');
    s.r.key('\x04', { screenBefore: '$ ', fullscreen: false, loginPrompt: false, sent: '\x04', typed: '' });
    expect(s.r.steps.filter((x) => 'send' in x)).toEqual([{ send: '\x03' }, { send: '\x04' }]);
  });

  it('takes the whole lines of a paste, the first after what was typed', () => {
    const s = session('$ ');
    s.type('echo ');
    s.r.key('\x1b[200~one\rtwo\rhalf\x1b[201~', { screenBefore: '$ echo ', fullscreen: false, loginPrompt: false, sent: 'x', typed: null });
    expect(s.r.steps).toEqual([{ send: 'echo one\r' }, { send: 'two\r' }]);
    // At a login question, the pasted answer is left out.
    const p = session('Password: ');
    p.r.key('pw\r', { screenBefore: 'Password: ', fullscreen: false, loginPrompt: true, sent: 'pw\r', typed: '' });
    expect(p.r.steps).toEqual([{ send: ASK_STEP }]);
  });

  it('pauses in a full-screen program', () => {
    const s = session('$ ');
    s.type(':wq', ':wq', { fullscreen: true });
    s.enter({ fullscreen: true });
    expect(s.r.steps).toEqual([]);
    expect(s.r.paused).toBe(true);
    s.type('ls');
    expect(s.r.paused).toBe(false);
  });

  it('escapes a prompt for wait_for, and names the macro by the time', () => {
    expect(escapeRegex('postgres=# ')).toBe('postgres=# ');
    expect(new RegExp(escapeRegex('a.b$ (x)')).test('a.b$ (x)')).toBe(true);
    expect(recordedName(new Date(2026, 11, 15, 9, 5))).toBe('recorded 09:05');
  });
});
