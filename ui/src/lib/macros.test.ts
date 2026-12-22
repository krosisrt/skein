import { describe, expect, it } from 'vitest';
import {
  aliasInput,
  awaitsEcho,
  expandAlias,
  LineTracker,
  matchKeys,
  parseKeys,
  plain,
  resolveSend,
  runMacro,
  showKeys,
  unescape,
  type Macro,
  type MacroIO,
} from './macros';

const vars = { host: 'db-1', user: 'ops', clipboard: async () => 'CLIP', ask: async (l: string) => `<${l}>` };

describe('send text', () => {
  it('reads escapes', () => {
    expect(unescape('a\\rb\\tc\\x03\\\\n')).toBe('a\rb\tc\x03\\n');
  });
  it('fills placeholders and keeps secrets apart', async () => {
    const parts = await resolveSend('{{user}}@{{host}} {{date}} {{clipboard}} {{ask:Ticket}}\\r{{secret:prod-sudo}}\\r', vars, new Date(2026, 10, 20));
    expect(parts).toEqual([{ text: 'ops@db-1 2026-11-20 CLIP <Ticket>\r' }, { secret: 'prod-sudo' }, { text: '\r' }]);
  });
  it('a cancelled question stops', async () => {
    expect(await resolveSend('{{ask:x}}', { ...vars, ask: async () => null })).toBeNull();
  });
  it('plain drops colour codes', () => {
    expect(plain('\x1b[1;32mpostgres=#\x1b[0m \x1b]0;title\x07ok\r\n')).toBe('postgres=# ok\n');
  });
});

function fakeIO(replies: Record<string, string>) {
  const sent: string[] = [];
  let listener: ((t: string) => void) | null = null;
  const io: MacroIO = {
    ...vars,
    send: async (t) => {
      sent.push(t);
      const reply = replies[t];
      if (reply) setTimeout(() => listener?.(reply), 5);
    },
    sendSecret: async (n) => {
      sent.push(`<secret ${n}>`);
    },
    onOutput: (cb) => {
      listener = cb;
      return () => (listener = null);
    },
  };
  return { io, sent };
}

describe('runMacro', () => {
  const pg: Macro = {
    name: 'pg',
    bar: true,
    steps: [{ send: 'psql\\r' }, { wait_for: 'postgres=#', timeout_s: 1 }, { send: 'select 1;\\r' }],
  };
  it('waits for the output before the next step', async () => {
    const { io, sent } = fakeIO({ 'psql\r': '\x1b[1mpostgres=#\x1b[0m ' });
    await runMacro(pg, io);
    expect(sent).toEqual(['psql\r', 'select 1;\r']);
  });
  it('times out', async () => {
    const { io, sent } = fakeIO({});
    const m: Macro = { ...pg, steps: [{ send: 'x' }, { wait_for: 'never', timeout_s: 0.05 }, { send: 'y' }] };
    await expect(runMacro(m, io)).rejects.toThrow(/did not appear within 0.05 s/);
    expect(sent).toEqual(['x']);
  });
  it('can be stopped', async () => {
    const { io } = fakeIO({});
    const ac = new AbortController();
    const m: Macro = { ...pg, steps: [{ wait_for: 'never', timeout_s: 5 }] };
    const run = runMacro(m, io, ac.signal);
    setTimeout(() => ac.abort(), 20);
    await expect(run).rejects.toThrow(/stopped/);
  });
  it('a stop ends a pause at once, and nothing more is sent', async () => {
    const { io, sent } = fakeIO({});
    const ac = new AbortController();
    const run = runMacro({ ...pg, steps: [{ sleep: 60 }, { send: 'x' }] }, io, ac.signal);
    setTimeout(() => ac.abort(), 20);
    await expect(run).rejects.toThrow(/stopped/);
    expect(sent).toEqual([]);
  });
  it('stopped while its question is open, it sends nothing', async () => {
    const { io, sent } = fakeIO({});
    const ac = new AbortController();
    const ask = async () => {
      ac.abort();
      return 'answer';
    };
    await expect(runMacro({ ...pg, steps: [{ send: '{{ask:x}}' }] }, { ...io, ask }, ac.signal)).rejects.toThrow(/stopped/);
    expect(sent).toEqual([]);
  });
  it('sends secrets through their own call', async () => {
    const { io, sent } = fakeIO({});
    await runMacro({ name: 's', bar: false, steps: [{ send: 'sudo -i\\r' }, { sleep: 0 }, { send: '{{secret:x}}\\r' }] }, io);
    expect(sent).toEqual(['sudo -i\r', '<secret x>', '\r']);
  });
});

describe('keys', () => {
  const ev = (code: string, m: Partial<Record<'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey', boolean>> = {}) => ({
    code,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    ...m,
  });
  it('parses and matches', () => {
    const k = parseKeys('Ctrl+Alt+P')!;
    expect(matchKeys(ev('KeyP', { ctrlKey: true, altKey: true }), k)).toBe(true);
    expect(matchKeys(ev('KeyP', { ctrlKey: true }), k)).toBe(false);
    expect(parseKeys('Cmd+Shift+F5')).toEqual({ ctrl: false, alt: false, shift: true, meta: true, code: 'F5' });
    expect(parseKeys('P')).toBeNull();
    expect(parseKeys('Hyper+P')).toBeNull();
  });
  it('shows per platform', () => {
    expect(showKeys('Ctrl+Alt+P', 'mac')).toBe('⌃⌥P');
    expect(showKeys('Ctrl+Alt+P', 'linux')).toBe('Ctrl+Alt+P');
  });
});

describe('aliases', () => {
  const aliases = [
    { name: 'll', expansion: 'ls -la' },
    { name: 'logs', expansion: 'journalctl -fu {{1}}' },
  ];
  it('expands the first word and fills arguments', () => {
    expect(expandAlias('ll /tmp', aliases)).toBe('ls -la /tmp');
    expect(expandAlias('logs nginx -n 50', aliases)).toBe('journalctl -fu nginx -n 50');
    expect(expandAlias('echo ll', aliases)).toBeNull();
  });

  const typeLine = (t: LineTracker, s: string) => [...s].forEach((c) => aliasInput(c, t, { aliases, fullscreen: false, screenBefore: '' }));

  it('Enter on a clean line erases it and sends the expansion', () => {
    const t = new LineTracker();
    typeLine(t, 'lx');
    aliasInput('\x7f', t, { aliases, fullscreen: false, screenBefore: '' });
    typeLine(t, 'l /tmp');
    expect(t.line).toBe('ll /tmp');
    expect(aliasInput('\r', t, { aliases, fullscreen: false, screenBefore: '$ ll /tmp' })).toBe('\x15ls -la /tmp\r');
    expect(t.line).toBe('');
  });
  it('does not expand when unsure', () => {
    const ctx = { aliases, fullscreen: false, screenBefore: '$ ll' };
    for (const spoil of ['\x1b[A', '\t', 'pasted text']) {
      const t = new LineTracker();
      typeLine(t, 'll');
      aliasInput(spoil, t, ctx);
      expect(aliasInput('\r', t, ctx)).toBeNull();
    }
    const t = new LineTracker();
    typeLine(t, 'll');
    expect(aliasInput('\r', t, { ...ctx, fullscreen: true })).toBeNull();
    typeLine(t, 'll');
    expect(aliasInput('\r', t, { ...ctx, screenBefore: 'Password: ' }), 'not echoed').toBeNull();
    typeLine(t, '\\ll');
    expect(aliasInput('\r', t, { ...ctx, screenBefore: '$ \\ll' })).toBeNull();
  });
  it('an Enter typed before the echo waits for it; one that never echoes goes as typed', () => {
    // 2026-12-17: `lls` Enter on a remote host, the `s` not on the screen yet.
    const t = new LineTracker();
    typeLine(t, 'll');
    const early = { aliases, fullscreen: false, screenBefore: '$ l' };
    expect(awaitsEcho('\r', t, early)).toBe(true);
    expect(awaitsEcho('\x00', t, early)).toBe(true);
    expect(awaitsEcho('x', t, early), 'only Enter and Ctrl+Space wait').toBe(false);
    expect(t.line, 'asking changes nothing').toBe('ll');
    const shown = { ...early, screenBefore: '$ ll' };
    expect(awaitsEcho('\r', t, shown)).toBe(false);
    expect(aliasInput('\r', t, shown)).toBe('\x15ls -la\r');
    // Not an alias, unsure, escaped, full-screen: nothing to wait for.
    typeLine(t, 'ls');
    expect(awaitsEcho('\r', t, early)).toBe(false);
    t.reset();
    typeLine(t, 'll');
    expect(awaitsEcho('\r', t, { ...early, fullscreen: true })).toBe(false);
    aliasInput('\t', t, early);
    expect(awaitsEcho('\r', t, early)).toBe(false);
    // Past the limit, a line the screen never shows (a password) is sent as typed.
    t.reset();
    typeLine(t, 'll');
    expect(aliasInput('\r', t, { ...early, screenBefore: 'Password: ' })).toBeNull();
    expect(t.line).toBe('');
  });
  it('Ctrl+U starts a clean line again; Ctrl+Space expands in place', () => {
    const t = new LineTracker();
    aliasInput('\x1b[A', t, { aliases, fullscreen: false, screenBefore: '' });
    expect(t.clean).toBe(false);
    aliasInput('\x15', t, { aliases, fullscreen: false, screenBefore: '' });
    typeLine(t, 'll');
    expect(aliasInput('\x00', t, { aliases, fullscreen: false, screenBefore: '$ ll' })).toBe('\x15ls -la');
    expect(t.line).toBe('ls -la');
    expect(aliasInput('\r', t, { aliases, fullscreen: false, screenBefore: '$ ls -la' })).toBeNull();
  });
});
