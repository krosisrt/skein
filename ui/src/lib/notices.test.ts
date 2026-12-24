import { describe, expect, it } from 'vitest';
import { CommandWatch, DEFAULT_PROMPT, duration, echoTarget, noticeConfig, noticeText, showsEcho } from './notices';

const cfg = { afterMs: 15_000, quietMs: 0, prompt: null };

describe('notices: when a command ends', () => {
  it('OSC 133 gives the end and the exit code', () => {
    const w = new CommandWatch(cfg);
    w.osc133(0, 'A');
    w.osc133(1000, 'C', 'pg@db1:~$ make test');
    expect(w.isRunning).toBe(true);
    const n = w.osc133(61_000, 'D;2');
    expect(n).toEqual({ kind: 'failed', exit: 2, ranMs: 60_000, command: 'pg@db1:~$ make test' });
    expect(noticeText(n!)).toBe('failed after 1 min (exit 2)');
  });

  it('a tab that reports with 133 ignores the prompt and the Enter key', () => {
    const w = new CommandWatch(cfg);
    w.osc133(0, 'A');
    w.enter(0, '$ sleep 60', false);
    expect(w.isRunning).toBe(false);
    w.osc133(0, 'C', '$ sleep 60');
    // A line ending like a prompt while running: not the end, the shell will say.
    expect(w.tick(30_000, 'waiting $ ', false)).toBeNull();
    expect(w.osc133(60_000, 'D;0')?.kind).toBe('done');
  });

  it('without 133: Enter, output, then a prompt after it settles', () => {
    const w = new CommandWatch(cfg);
    w.enter(0, '$ apt upgrade', false);
    w.output(19_800);
    expect(w.tick(20_000, 'root@x:~# ', false)).toBeNull(); // output too recent
    const n = w.tick(20_400, 'root@x:~# ', false);
    expect(n).toEqual({ kind: 'done', exit: null, ranMs: 20_400, command: '$ apt upgrade' });
    expect(noticeText(n!)).toBe('done after 20 s');
  });

  it('a short command gives nothing; a full-screen program does not start one', () => {
    const w = new CommandWatch(cfg);
    w.enter(0, '$ ls', false);
    expect(w.tick(1000, '$ ', false)).toBeNull();
    expect(w.isRunning).toBe(false);
    w.enter(0, ':wq', true);
    expect(w.isRunning).toBe(false);
    // Running, then a full-screen program: no end while it has the screen.
    w.enter(0, '$ htop', false);
    expect(w.tick(60_000, '$ ', true)).toBeNull();
    expect(w.isRunning).toBe(true);
  });

  it('quiet: after the set silence, once, then again after new output', () => {
    const w = new CommandWatch({ ...cfg, quietMs: 60_000 });
    w.enter(0, '$ ./deploy.sh', false);
    w.output(10_000);
    expect(w.tick(69_000, 'Continue? [y/N]', false)).toBeNull();
    expect(w.tick(70_000, 'Continue? [y/N]', false)).toEqual({ kind: 'quiet', exit: null, ranMs: 70_000, command: '$ ./deploy.sh' });
    expect(w.tick(80_000, 'Continue? [y/N]', false)).toBeNull();
    w.output(90_000);
    expect(w.tick(150_000, 'still', false)?.kind).toBe('quiet');
  });

  it('a right prompt: the line up to the cursor is a prompt, the whole line is not (SKEIN-48)', () => {
    const w = new CommandWatch(cfg);
    w.enter(0, '~ ❯ pwd', false);
    w.output(10);
    // The whole line, as the pane passed it before: Powerlevel10k's right part ends it.
    expect(w.tick(1000, '~ ❯                                   Py base', false)).toBeNull();
    expect(w.isRunning).toBe(true);
    // Up to the cursor, as the pane passes it now.
    expect(w.tick(2000, '~ ❯ ', false)).toBeNull(); // short: no notice
    expect(w.isRunning).toBe(false);
  });

  it('a key typed at a prompt ends the command before it, output settled or not (SKEIN-48)', () => {
    const w = new CommandWatch(cfg);
    w.enter(0, '$ make', false);
    w.output(19_900);
    // Type-ahead while it runs: not at a prompt.
    expect(w.typing(19_950, 'Linking… ', false)).toBeNull();
    expect(w.isRunning).toBe(true);
    expect(w.typing(20_000, '~/src ❯ ', false)).toEqual({ kind: 'done', exit: null, ranMs: 20_000, command: '$ make' });
    expect(w.isRunning).toBe(false);
    // A full-screen program has the keys.
    w.enter(30_000, '$ vim notes', false);
    expect(w.typing(31_000, '$ ', true)).toBeNull();
    expect(w.isRunning).toBe(true);
    // A shell that reports with 133 says when its commands end.
    const r = new CommandWatch(cfg);
    r.osc133(0, 'C', '$ sleep 60');
    expect(r.typing(1000, '$ ', false)).toBeNull();
    expect(r.isRunning).toBe(true);
  });

  it('Dismiss forgets the command without a notice; the next Enter starts the next one (SKEIN-48)', () => {
    const w = new CommandWatch(cfg);
    w.enter(0, '~ ❯ pwd', false);
    w.forget();
    expect(w.isRunning).toBe(false);
    expect(w.current).toBeNull();
    expect(w.tick(60_000, '~ ❯ ', false)).toBeNull();
    w.enter(61_000, '~ ❯ make', false);
    expect(w.current).toEqual({ command: '~ ❯ make', since: 61_000 });
  });

  it('knows the usual prompts, at home and in a folder', () => {
    for (const p of ['user@web1:~$ ', '[root@db ~]# ', 'web1% ', '~ ❯ ', '➜ ', '~ ', 'user@web1 ~ ',
      '➜  ~ ', '➜  src ', '➜  src git:(main) ', '➜  src git:(main) ✗ ', '(venv) ➜  src ']) {
      expect(DEFAULT_PROMPT.test(p), p).toBe(true);
    }
  });

  it('takes no output, and no typed command, for a prompt', () => {
    for (const l of ['', 'saving main.c~', 'cp notes.txt notes.txt~', 'cd ~/src', '  ➜  Local:   http://localhost:5173/',
      '➜  src make', '➜  src git:(main) ✗ make test', 'user@web1 ~ make']) {
      expect(DEFAULT_PROMPT.test(l), l).toBe(false);
    }
  });

  it("a command ends at oh-my-zsh's prompt, not at its own line before the echo", () => {
    const w = new CommandWatch(cfg);
    w.output(0);
    w.enter(5_000, '➜  src make', false);
    expect(w.tick(6_000, '➜  src make', false)).toBeNull();
    expect(w.isRunning).toBe(true);
    w.output(30_000);
    expect(w.tick(31_000, '➜  src ', false)).toMatchObject({ kind: 'done', ranMs: 26_000 });
  });

  it('reads the settings safely', () => {
    expect(noticeConfig(30, 0, '❯ $')).toMatchObject({ afterMs: 30_000, quietMs: 0 });
    expect(noticeConfig(30, 0, '❯ $').prompt?.test('~/src ❯ ')).toBe(true);
    expect(noticeConfig(-1, 'x', '(')).toEqual({ afterMs: 15_000, quietMs: 0, prompt: null });
    expect(duration(252_000)).toBe('4 min 12 s');
    expect(duration(3_780_000)).toBe('1 h 3 min');
  });
});

describe('notices: an Enter that Skein sends waits for its line (SKEIN-48)', () => {
  it('knows what the screen will show, or says it cannot', () => {
    expect(echoTarget('lsof -nP -iTCP -sTCP:LISTEN')).toBe('lsof -nP -iTCP -sTCP:LISTEN');
    expect(echoTarget('ls -la  ')).toBe('ls -la');
    // `skein run`'s bracketed paste: the marks are not shown; of several lines, the last.
    expect(echoTarget('\x1b[200~echo a\recho b\x1b[201~')).toBe('echo b');
    // Nothing printable, or a key whose effect only the shell knows (completion, ^U).
    expect(echoTarget('')).toBeNull();
    expect(echoTarget('   ')).toBeNull();
    expect(echoTarget('git ch\t')).toBeNull();
    expect(echoTarget('\x15ls')).toBeNull();
  });

  it('the screen shows it left of the cursor', () => {
    expect(showsEcho('~ ❯ lsof -nP -iTCP -sTCP:LISTEN', 'lsof -nP -iTCP -sTCP:LISTEN')).toBe(true);
    expect(showsEcho('~ ❯ lsof -nP -i', 'lsof -nP -iTCP -sTCP:LISTEN')).toBe(false);
    expect(showsEcho('pg@db1:~$ ls -la   ', 'ls -la')).toBe(true);
  });
});
